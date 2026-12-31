use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::TempDir;

fn fixture() -> TempDir {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join(".agents/policies")).unwrap();
    fs::create_dir_all(root.join(".agents/profiles")).unwrap();
    fs::write(
        root.join("agentsync.toml"),
        r#"
[profiles]
active = ["dev"]
[agents.codex]
enabled = true
[mcp]
enabled = true
"#,
    )
    .unwrap();
    fs::write(
        root.join(".agents/profiles/dev.toml"),
        r#"
schema_version = 1
[mcp_servers.extra]
url = "https://example.invalid/path?token=POLICY_SECRET_CANARY"
"#,
    )
    .unwrap();
    dir
}

fn policy(dir: &TempDir, name: &str, body: &str) {
    fs::write(
        dir.path().join(format!(".agents/policies/{name}.toml")),
        body,
    )
    .unwrap();
}

fn run(dir: &TempDir, args: &[&str]) -> Output {
    let cwd = TempDir::new().unwrap();
    Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(cwd.path())
        .arg("policy")
        .args(args)
        .arg("--project-root")
        .arg(dir.path())
        .output()
        .unwrap()
}

fn json(out: &Output) -> Value {
    for stream in [&out.stdout, &out.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains("POLICY_SECRET_CANARY"));
    }
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{out:?}"))
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn visit(root: &Path, directory: &Path, entries: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(root).unwrap().to_owned();
            let metadata = fs::symlink_metadata(&path).unwrap();
            if metadata.is_symlink() {
                entries.insert(
                    relative,
                    fs::read_link(&path)
                        .unwrap()
                        .to_string_lossy()
                        .as_bytes()
                        .to_vec(),
                );
            } else if metadata.is_dir() {
                entries.insert(relative, b"directory".to_vec());
                visit(root, &path, entries);
            } else {
                entries.insert(relative, fs::read(&path).unwrap());
            }
        }
    }

    let mut entries = BTreeMap::new();
    visit(root, root, &mut entries);
    entries
}

#[test]
fn policy_cli_resolves_root_and_profile_without_relaxing_another_pack() {
    let dir = fixture();
    policy(&dir, "team", "denied_mcp_servers = ['extra']");
    policy(&dir, "local", "allowed_mcp_servers = ['extra']");
    let list = run(&dir, &["list", "--json"]);
    assert!(list.status.success());
    assert_eq!(
        json(&list)["policies"],
        serde_json::json!(["local", "team"])
    );
    let out = run(&dir, &["check", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    let result = json(&out);
    assert_eq!(result["passed"], false);
    assert_eq!(result["reports"][1]["policy_name"], "team");
    let diag = &result["reports"][1]["diagnostics"][0];
    assert_eq!(diag["rule_id"], "denied-mcp-servers");
    assert_eq!(diag["source_path"], ".agents/profiles/dev.toml");
    assert_eq!(diag["target"], "mcp_servers.extra");
    assert_eq!(out.stdout, run(&dir, &["--json", "check"]).stdout);
    let bare = run(&dir, &[]);
    assert_eq!(bare.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bare.stdout).contains(".agents/profiles/dev.toml"));
    assert!(!dir.path().join(".codex").exists());
}

#[test]
fn policy_invalid_rules_and_versions_do_not_pass_silently() {
    let dir = fixture();
    policy(
        &dir,
        "bad",
        "schema_version=2\ndenied_skilss=['POLICY_SECRET_CANARY']",
    );
    policy(&dir, "future", "schema_version=99");
    policy(&dir, "off", "schema_version=2\nenabled=false");
    policy(
        &dir,
        "escape",
        "schema_version=2\nrequired_instructions=['../outside']",
    );
    let out = run(&dir, &["check", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    let report = json(&out);
    let reports = report["reports"].as_array().unwrap();
    assert_eq!(reports.len(), 4);
    for pack in reports {
        assert_eq!(pack["total"], 1);
    }
    assert_eq!(reports[3]["diagnostics"][0]["rule_id"], "policy-disabled");
}

#[cfg(unix)]
#[test]
fn policy_refuses_linked_packs_and_directories() {
    use std::os::unix::fs::symlink;
    let dir = fixture();
    let outside = TempDir::new().unwrap();
    let pack = outside.path().join("outside.toml");
    fs::write(&pack, "description='POLICY_SECRET_CANARY'").unwrap();
    let policies = dir.path().join(".agents/policies");
    symlink(&pack, policies.join("team.toml")).unwrap();
    assert!(!run(&dir, &["check"]).status.success());
    fs::rename(&policies, dir.path().join("saved")).unwrap();
    symlink(outside.path(), &policies).unwrap();
    for action in ["check", "list"] {
        assert!(!run(&dir, &[action]).status.success());
    }
}

#[test]
fn policy_v2_enforces_restrictions_and_preserves_legacy_severity() {
    let dir = fixture();
    policy(
        &dir,
        "legacy",
        "max_mcp_servers=0\nallowed_mcp_servers=['base']",
    );
    let legacy = run(&dir, &["check", "--json"]);
    assert!(legacy.status.success());
    assert_eq!(json(&legacy)["reports"][0]["counts"]["warning"], 2);
    fs::create_dir_all(dir.path().join(".agents/skills/deny.me")).unwrap();
    fs::write(dir.path().join(".agents/skills/registry.json"), "{}").unwrap();
    policy(
        &dir,
        "strict",
        r#"
schema_version=2
max_mcp_servers=0
allowed_mcp_servers=["base"]
allowed_source_hosts=["trusted.invalid"]
denied_skills=["deny.me"]
required_skills=["review"]
required_instructions=[".agents/AGENTS.md"]
required_targets=["instructions"]
"#,
    );
    let out = run(&dir, &["check", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    let report = json(&out);
    let findings = report["reports"][1]["diagnostics"].as_array().unwrap();
    let rules: Vec<_> = findings
        .iter()
        .map(|d| d["rule_id"].as_str().unwrap())
        .collect();
    assert_eq!(
        rules,
        [
            "allowed-mcp-servers",
            "allowed-source-hosts",
            "denied-skills",
            "max-mcp-servers",
            "required-instructions",
            "required-skills",
            "required-targets"
        ]
    );
    assert!(findings.iter().all(|d| d["severity"] == "error"));
    assert_eq!(findings[1]["source_path"], ".agents/profiles/dev.toml");
    assert_eq!(findings[2]["source_path"], ".agents/skills/deny.me");
}

#[test]
fn policy_guidance_is_advisory_and_does_not_read_external_sources() {
    let dir = fixture();
    fs::create_dir_all(dir.path().join(".agents/skills/review")).unwrap();
    fs::write(
        dir.path().join(".agents/skills/review/SKILL.md"),
        "# Review",
    )
    .unwrap();
    fs::write(dir.path().join(".agents/AGENTS.md"), "guidance").unwrap();
    policy(
        &dir,
        "style",
        r#"
schema_version=2
allowed_source_hosts=["EXAMPLE.INVALID"]
required_skills=["review"]
required_instructions=[".agents/AGENTS.md"]
guidance="ASD-STE100"
"#,
    );
    let out = run(&dir, &["check", "--json"]);
    assert!(out.status.success(), "{out:?}");
    let report = json(&out);
    assert_eq!(report["passed"], true);
    assert_eq!(report["reports"][0]["total"], 1);
    let diag = &report["reports"][0]["diagnostics"][0];
    assert_eq!(diag["severity"], "warning");
    assert_eq!(diag["rule_id"], "advisory-guidance");
    assert_eq!(diag["source_path"], ".agents/policies/style.toml");
}

#[test]
fn policy_missing_config_and_conflicting_profiles_have_safe_json_errors() {
    let dir = fixture();
    policy(&dir, "team", "schema_version=2");
    let path = dir.path().join("agentsync.toml");
    fs::remove_file(&path).unwrap();
    let out = run(&dir, &["check", "--json"]);
    assert!(!out.status.success());
    assert_eq!(json(&out)["passed"], false);
    fs::write(&path, "[profiles]\nactive=['dev','other']").unwrap();
    fs::write(
        dir.path().join(".agents/profiles/other.toml"),
        "schema_version=1\n[mcp_servers.extra]\nurl='https://other.invalid'",
    )
    .unwrap();
    let out = run(&dir, &["check", "--json"]);
    assert!(!out.status.success());
    assert_eq!(json(&out)["passed"], false);
}

#[test]
fn policy_expected_destination_uses_profile_origin_even_before_apply() {
    let dir = fixture();
    let path = dir.path().join(".agents/profiles/dev.toml");
    fs::write(
        &path,
        r#"schema_version = 1
[agents.codex.targets.instructions]
source = "../AGENTS.md"
destination = "../../OTHER.md"
type = "symlink"
"#,
    )
    .unwrap();
    fs::write(dir.path().join(".agents/AGENTS.md"), "instructions").unwrap();
    policy(
        &dir,
        "team",
        "schema_version=2\n[expected_destinations.codex]\ninstructions='AGENTS.md'",
    );
    let out = run(&dir, &["check", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    let report = json(&out);
    let d = &report["reports"][0]["diagnostics"][0];
    assert_eq!(d["rule_id"], "expected-destinations");
    assert_eq!(d["source_path"], ".agents/profiles/dev.toml");
    assert_eq!(d["target"], "agents.codex.targets.instructions");
    let corrected = fs::read_to_string(&path)
        .unwrap()
        .replace("OTHER.md", "AGENTS.md");
    fs::write(path, corrected).unwrap();
    assert!(run(&dir, &["check", "--json"]).status.success());
    assert!(!dir.path().join("AGENTS.md").exists());
}

#[test]
fn policy_normalizes_current_directory_components_in_destinations() {
    let dir = fixture();
    fs::write(
        dir.path().join("agentsync.toml"),
        r#"
[profiles]
active = ["dev"]
[agents.codex]
enabled = true
[agents.codex.targets.instructions]
source = "AGENTS.md"
destination = "./AGENTS.md"
type = "symlink"
[mcp]
enabled = true
"#,
    )
    .unwrap();
    policy(
        &dir,
        "team",
        "schema_version=2\n[expected_destinations.codex]\ninstructions='AGENTS.md'",
    );

    let out = run(&dir, &["check", "--json"]);

    assert!(out.status.success(), "{out:?}");
    assert!(
        json(&out)["reports"][0]["diagnostics"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn policy_attributes_removed_targets_to_the_profile() {
    let dir = fixture();
    fs::write(
        dir.path().join("agentsync.toml"),
        r#"
[profiles]
active = ["dev"]
[agents.codex]
enabled = true
[agents.codex.targets.instructions]
source = "AGENTS.md"
destination = "AGENTS.md"
type = "symlink"
[mcp]
enabled = true
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join(".agents/profiles/dev.toml"),
        "schema_version=1\n[remove_targets]\ncodex=['instructions']",
    )
    .unwrap();
    policy(
        &dir,
        "team",
        "schema_version=2\nrequired_targets=['instructions']\n[expected_destinations.codex]\ninstructions='AGENTS.md'",
    );

    let out = run(&dir, &["check", "--json"]);

    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let report = json(&out);
    let diagnostics = report["reports"][0]["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 2, "{report}");
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| { diagnostic["source_path"] == ".agents/profiles/dev.toml" })
    );
    assert!(diagnostics.iter().any(|diagnostic| {
        diagnostic["rule_id"] == "required-targets"
            && diagnostic["target"] == "agents.codex.targets.instructions"
    }));
    assert!(diagnostics.iter().any(|diagnostic| {
        diagnostic["rule_id"] == "expected-destinations"
            && diagnostic["target"] == "agents.codex.targets.instructions"
    }));
}

#[test]
fn policy_attributes_removed_agents_to_the_profile() {
    let dir = fixture();
    fs::write(
        dir.path().join("agentsync.toml"),
        r#"
[profiles]
active = ["dev"]
[agents.codex]
enabled = true
[agents.codex.targets.instructions]
source = "AGENTS.md"
destination = "AGENTS.md"
type = "symlink"
[mcp]
enabled = true
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join(".agents/profiles/dev.toml"),
        "schema_version=1\nremove_agents=['codex']",
    )
    .unwrap();
    policy(
        &dir,
        "team",
        "schema_version=2\n[expected_destinations.codex]\ninstructions='AGENTS.md'",
    );

    let out = run(&dir, &["check", "--json"]);

    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let report = json(&out);
    let diagnostics = &report["reports"][0]["diagnostics"];
    assert_eq!(diagnostics.as_array().unwrap().len(), 1);
    assert_eq!(diagnostics[0]["rule_id"], "expected-destinations");
    assert_eq!(diagnostics[0]["source_path"], ".agents/profiles/dev.toml");
}

#[test]
fn policy_uses_agent_origin_when_target_origin_is_missing() {
    let dir = fixture();
    fs::write(
        dir.path().join("agentsync.toml"),
        r#"
[profiles]
active = ["dev"]
[agents.codex]
enabled = true
[mcp]
enabled = true
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join(".agents/profiles/dev.toml"),
        "schema_version=1\n[agents.codex]\nenabled=true",
    )
    .unwrap();
    policy(
        &dir,
        "team",
        "schema_version=2\n[expected_destinations.codex]\ninstructions='AGENTS.md'",
    );

    let out = run(&dir, &["check", "--json"]);

    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let report = json(&out);
    let diagnostics = report["reports"][0]["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1, "{report}");
    assert_eq!(diagnostics[0]["rule_id"], "expected-destinations");
    assert_eq!(diagnostics[0]["source_path"], ".agents/profiles/dev.toml");
}

#[test]
fn policy_rejects_windows_equivalent_parent_components() {
    let dir = fixture();
    policy(
        &dir,
        "escape",
        "schema_version=2\nrequired_instructions=['.. /outside']",
    );

    let out = run(&dir, &["check", "--json"]);

    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let report = json(&out);
    assert_eq!(report["passed"], false);
    let diagnostics = report["reports"][0]["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1, "{report}");
    assert_eq!(diagnostics[0]["rule_id"], "policy-parse");
    assert_eq!(
        diagnostics[0]["message"],
        "Invalid project-relative policy path"
    );
}

#[test]
fn policy_does_not_follow_instruction_links() {
    let dir = fixture();
    policy(
        &dir,
        "team",
        "schema_version=2\nrequired_instructions=['.agents/guide/AGENTS.md']",
    );
    let outside = TempDir::new().unwrap();
    fs::write(outside.path().join("AGENTS.md"), "POLICY_SECRET_CANARY").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path(), dir.path().join(".agents/guide")).unwrap();
    let out = run(&dir, &["check", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        json(&out)["reports"][0]["diagnostics"][0]["rule_id"],
        "required-instructions"
    );
}

#[test]
fn policy_cli_does_not_connect_to_declared_mcp_urls_or_change_project_files() {
    let dir = fixture();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    fs::write(
        dir.path().join(".agents/profiles/dev.toml"),
        format!("schema_version=1\n[mcp_servers.extra]\nurl='http://{address}/health'"),
    )
    .unwrap();
    policy(
        &dir,
        "offline",
        &format!(
            "schema_version=2\nallowed_source_hosts=['{}']",
            address.ip()
        ),
    );
    let before = snapshot(dir.path());

    let out = run(&dir, &["check", "--json"]);

    assert!(out.status.success(), "{out:?}");
    assert_eq!(snapshot(dir.path()), before);
    assert!(matches!(
        listener.accept(),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock
    ));
}

#[test]
fn policy_checks_marketplace_hosts_without_selected_plugins() {
    let dir = fixture();
    fs::write(
        dir.path().join("agentsync.toml"),
        r#"
[profiles]
active = ["dev"]
[agents.codex]
enabled = true
[mcp]
enabled = true
[plugins]
enabled = false
[plugins.marketplaces.untrusted]
source = "https://untrusted.invalid/marketplace.git"
"#,
    )
    .unwrap();
    policy(
        &dir,
        "team",
        "schema_version=2\nallowed_source_hosts=['example.invalid']",
    );

    let out = run(&dir, &["check", "--json"]);

    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let report = json(&out);
    let diagnostics = report["reports"][0]["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1, "{report}");
    assert_eq!(diagnostics[0]["rule_id"], "allowed-source-hosts");
    assert_eq!(diagnostics[0]["source_path"], "agentsync.toml");
    assert_eq!(diagnostics[0]["target"], "plugins.marketplaces.untrusted");
}

#[test]
fn policy_rejects_source_host_allowlists_in_schema_one() {
    let dir = fixture();
    policy(
        &dir,
        "team",
        "schema_version=1\nallowed_source_hosts=['example.invalid']",
    );

    let out = run(&dir, &["check", "--json"]);

    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let report = json(&out);
    let diagnostics = report["reports"][0]["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1, "{report}");
    assert_eq!(diagnostics[0]["rule_id"], "policy-parse");
    assert_eq!(
        diagnostics[0]["message"],
        "allowed_source_hosts requires policy schema version 2 or later"
    );
}

#[test]
fn policy_cli_reports_effective_policy_provenance() {
    use sha2::{Digest, Sha256};

    let dir = fixture();
    let parent = "schema_version = 3\npack_version = '2.0.0'\nguidance = 'GUIDANCE_SECRET_CANARY'\nrequired_skills = ['org-baseline', 'token=RULE_SECRET_CANARY']\n";
    let digest = Sha256::digest(parent.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let child = format!(
        "schema_version = 3\npack_version = '1.0.0'\nextends = [{{ name = 'org-base', version = '2.0.0', sha256 = '{digest}' }}]\n"
    );
    policy(&dir, "org-base", parent);
    policy(&dir, "project", &child);
    let before = snapshot(dir.path());

    let out = run(&dir, &["check", "--json"]);

    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        !String::from_utf8_lossy(&out.stdout).contains("GUIDANCE_SECRET_CANARY")
            && !String::from_utf8_lossy(&out.stderr).contains("GUIDANCE_SECRET_CANARY"),
        "policy guidance leaked through JSON: {out:?}"
    );
    assert!(
        !String::from_utf8_lossy(&out.stdout).contains("RULE_SECRET_CANARY")
            && !String::from_utf8_lossy(&out.stderr).contains("RULE_SECRET_CANARY"),
        "policy rule value leaked through JSON: {out:?}"
    );
    let report = json(&out);
    assert_eq!(report["schema_version"], 2);
    let effective_rules = report["reports"][1]["effective_rules"].as_array().unwrap();
    let required_skills = effective_rules
        .iter()
        .find(|rule| rule["rule_id"] == "required_skills")
        .unwrap();
    assert_eq!(
        required_skills["effective_value"]["values"],
        serde_json::json!(["org-baseline", "token=<redacted>"])
    );
    assert_eq!(required_skills["sources"][0]["policy_name"], "org-base");
    assert_eq!(snapshot(dir.path()), before);
}
