use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn fixture_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/plugin-marketplace")
}

fn copy_tree(source: &Path, target: &Path) {
    fs::create_dir_all(target).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let source_path = entry.path();
        let target_path = target.join(entry.file_name());
        if source_path.is_dir() {
            copy_tree(&source_path, &target_path);
        } else {
            fs::create_dir_all(target_path.parent().unwrap()).unwrap();
            fs::copy(source_path, target_path).unwrap();
        }
    }
}

fn setup_project() -> TempDir {
    let project = TempDir::new().unwrap();
    copy_tree(&fixture_root(), &project.path().join("marketplace"));
    let agents = project.path().join(".agents");
    fs::create_dir_all(&agents).unwrap();
    fs::write(
        agents.join("agentsync.toml"),
        r#"
[plugins]
enabled = true
lockfile = "plugins.lock.toml"
allowed_mcp = ["plugin/internal/engineering/safe-fixture"]

[plugins.marketplaces.internal]
source = "../marketplace"
reference = "main"

[[plugins.selections]]
marketplace = "internal"
plugin = "engineering"
"#,
    )
    .unwrap();
    project
}

fn run_plugin(project: &TempDir, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .args(["plugin", "--project-root", project.path().to_str().unwrap()])
        .args(args)
        .output()
        .unwrap()
}

fn subset_project(ids: &str) -> TempDir {
    let project = setup_project();
    let skills = project
        .path()
        .join("marketplace/plugins/engineering/skills");
    fs::create_dir(skills.join("second")).unwrap();
    let source = fs::read_to_string(skills.join("review/SKILL.md")).unwrap();
    fs::write(
        skills.join("second/SKILL.md"),
        source.replace("name: review", "name: second"),
    )
    .unwrap();
    let path = project.path().join(".agents/agentsync.toml");
    let config = fs::read_to_string(&path).unwrap().replace(
        r#"allowed_mcp = ["plugin/internal/engineering/safe-fixture"]"#,
        &format!(r#"skill_subsets."internal/engineering" = [{ids}]"#),
    );
    fs::write(path, config).unwrap();
    project
}

#[test]
fn subset_only_installs_selected_skills_and_preserves_unmanaged_files() {
    let project = subset_project(r#""review""#);
    let skills = project.path().join(".agents/skills");
    for _ in 0..2 {
        let out = run_plugin(&project, &["add", "internal/engineering"]);
        assert!(out.status.success(), "{out:?}");
        assert!(!skills.join("second").exists());
        assert!(skills.join("review/SKILL.md").is_file());
    }
    let out = run_plugin(&project, &["status", "--json"]);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["skills"], 1);
    assert_eq!(report["servers"], serde_json::json!([]));
    fs::create_dir(skills.join("second")).unwrap();
    fs::write(skills.join("second/local"), "mine").unwrap();
    assert!(
        run_plugin(&project, &["remove", "internal/engineering"])
            .status
            .success()
    );
    assert!(!skills.join("review").exists());
    assert_eq!(
        fs::read_to_string(skills.join("second/local")).unwrap(),
        "mine"
    );
    assert!(
        !fs::read_to_string(project.path().join(".agents/agentsync.toml"))
            .unwrap()
            .contains("internal/engineering")
    );
}

#[test]
fn subset_rejects_missing_duplicate_empty_and_occupied_names() {
    for ids in [r#""missing""#, r#""review","review""#, "", r#""review""#] {
        let project = subset_project(ids);
        let agents = project.path().join(".agents");
        if ids == r#""review""# {
            fs::create_dir_all(agents.join("skills/review")).unwrap();
            fs::write(agents.join("skills/review/SKILL.md"), "mine").unwrap();
        }
        assert!(
            !run_plugin(&project, &["add", "internal/engineering"])
                .status
                .success(),
            "{ids}"
        );
        assert!(!agents.join("plugins.lock.toml").exists());
        assert!(!agents.join("skills/registry.json").exists());
    }
}

#[test]
fn plugin_cli_add_status_list_and_remove_are_deterministic() {
    let project = setup_project();

    let add = run_plugin(&project, &["add", "internal/engineering"]);
    assert!(add.status.success(), "add failed: {:?}", add);
    assert!(String::from_utf8_lossy(&add.stdout).contains("added internal/engineering"));

    let list = run_plugin(&project, &["list", "--json"]);
    assert!(list.status.success(), "list failed: {:?}", list);
    let list_json: serde_json::Value = serde_json::from_slice(&list.stdout).unwrap();
    assert!(list_json["plugins"]["internal/engineering"].is_object());

    let status = run_plugin(&project, &["status", "--json"]);
    assert!(status.status.success(), "status failed: {:?}", status);
    let status_json: serde_json::Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status_json["status"], "ok");
    assert_eq!(status_json["servers"][0]["approval"], "allowed");
    assert_eq!(
        status_json["servers"][0]["name"],
        "plugin/internal/engineering/safe-fixture"
    );

    let remove = run_plugin(&project, &["remove", "internal/engineering"]);
    assert!(remove.status.success(), "remove failed: {:?}", remove);
    assert!(String::from_utf8_lossy(&remove.stdout).contains("removed internal/engineering"));
    assert!(!project.path().join(".agents/skills/review").exists());

    let config = fs::read_to_string(project.path().join(".agents/agentsync.toml")).unwrap();
    assert!(!config.contains("marketplace = \"internal\""));
    assert!(!config.contains("plugin = \"engineering\""));
    assert!(!config.contains("allowed_mcp"));
    let lock = fs::read_to_string(project.path().join(".agents/plugins.lock.toml")).unwrap();
    assert!(!lock.contains("engineering"));
}

#[test]
fn plugin_cli_covers_human_json_update_and_invalid_selection_paths() {
    let project = setup_project();

    let empty_list = run_plugin(&project, &["list"]);
    assert!(empty_list.status.success());
    assert!(String::from_utf8_lossy(&empty_list.stdout).contains("No repository-owned plugins"));

    let invalid = run_plugin(&project, &["add", "invalid"]);
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("marketplace/plugin"));

    let add = run_plugin(&project, &["add", "internal/engineering", "--json"]);
    assert!(add.status.success(), "add failed: {:?}", add);
    let add_json: serde_json::Value = serde_json::from_slice(&add.stdout).unwrap();
    assert_eq!(add_json["status"], "added");

    let list = run_plugin(&project, &["list"]);
    assert!(list.status.success());
    assert!(String::from_utf8_lossy(&list.stdout).contains("internal/engineering"));

    let update = run_plugin(&project, &["update", "internal/engineering", "--json"]);
    assert!(update.status.success(), "update failed: {:?}", update);
    let update_json: serde_json::Value = serde_json::from_slice(&update.stdout).unwrap();
    assert_eq!(update_json["status"], "updated");

    let status = run_plugin(&project, &["status"]);
    assert!(status.status.success(), "status failed: {:?}", status);
    let status_text = String::from_utf8_lossy(&status.stdout);
    assert!(status_text.contains("Plugin sources are locked"));
    assert!(status_text.contains("ALLOWED"));
    assert!(status_text.contains("command: /bin/false"));

    let remove = run_plugin(&project, &["remove", "internal/engineering", "--json"]);
    assert!(remove.status.success(), "remove failed: {:?}", remove);
    let remove_json: serde_json::Value = serde_json::from_slice(&remove.stdout).unwrap();
    assert_eq!(remove_json["status"], "removed");

    let vendor_spelling = run_plugin(&project, &["add", "engineering@internal", "--json"]);
    assert!(
        vendor_spelling.status.success(),
        "vendor-style selection failed: {:?}",
        vendor_spelling
    );
    let vendor_json: serde_json::Value = serde_json::from_slice(&vendor_spelling.stdout).unwrap();
    assert_eq!(vendor_json["plugin"], "internal/engineering");
}

#[test]
fn plugin_cli_status_redacts_sensitive_mcp_fields_in_human_and_json_output() {
    let project = setup_project();
    let path = project
        .path()
        .join("marketplace/plugins/engineering/.mcp.json");
    let mut declaration: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    declaration["mcpServers"]["remote"] = serde_json::json!({
        "command": "fixture-mcp",
        "args": ["--api-key", "${PLUGIN_STATUS_ARGUMENT_REFERENCE}"],
        "url": "https://${PLUGIN_STATUS_HOST_REFERENCE}/mcp?auth=${PLUGIN_STATUS_URL_REFERENCE}",
        "env": {"PLUGIN_STATUS_SECRET_KEY": "${PLUGIN_STATUS_ENV_REFERENCE}"},
        "headers": {"Authorization": "Bearer ${PLUGIN_STATUS_HEADER_REFERENCE}"}
    });
    fs::write(&path, serde_json::to_vec_pretty(&declaration).unwrap()).unwrap();

    let add = run_plugin(&project, &["add", "internal/engineering"]);
    assert!(add.status.success(), "add failed: {:?}", add);
    let status = run_plugin(&project, &["status"]);
    assert!(status.status.success(), "status failed: {:?}", status);
    let output = String::from_utf8_lossy(&status.stdout);
    assert!(output.contains("PENDING plugin/internal/engineering/remote"));
    assert!(output.contains("url: https://<redacted>/<redacted>?auth=<redacted>"));
    assert!(output.contains("plugin/internal/engineering/remote"));
    for canary in [
        "PLUGIN_STATUS_ARGUMENT_REFERENCE",
        "PLUGIN_STATUS_HOST_REFERENCE",
        "PLUGIN_STATUS_URL_REFERENCE",
        "PLUGIN_STATUS_ENV_REFERENCE",
        "PLUGIN_STATUS_HEADER_REFERENCE",
        "PLUGIN_STATUS_SECRET_KEY",
    ] {
        assert!(!output.contains(canary), "human status leaked {canary}");
        assert!(
            !String::from_utf8_lossy(&status.stderr).contains(canary),
            "human status stderr leaked {canary}"
        );
    }

    let json_status = run_plugin(&project, &["status", "--json"]);
    assert!(
        json_status.status.success(),
        "JSON status failed: {:?}",
        json_status
    );
    let json_text = String::from_utf8_lossy(&json_status.stdout);
    let json: serde_json::Value = serde_json::from_slice(&json_status.stdout).unwrap();
    let remote = json["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|server| server["name"] == "plugin/internal/engineering/remote")
        .unwrap();
    assert_eq!(
        remote["url"],
        "https://<redacted>/<redacted>?auth=<redacted>"
    );
    assert_eq!(remote["args"][1], "<redacted>");
    assert_eq!(remote["env"]["entry_1"], "environment-reference");
    assert_eq!(remote["headers"]["entry_1"], "redacted-literal");
    for canary in [
        "PLUGIN_STATUS_ARGUMENT_REFERENCE",
        "PLUGIN_STATUS_HOST_REFERENCE",
        "PLUGIN_STATUS_URL_REFERENCE",
        "PLUGIN_STATUS_ENV_REFERENCE",
        "PLUGIN_STATUS_HEADER_REFERENCE",
        "PLUGIN_STATUS_SECRET_KEY",
    ] {
        assert!(!json_text.contains(canary), "JSON status leaked {canary}");
        assert!(
            !String::from_utf8_lossy(&json_status.stderr).contains(canary),
            "JSON status stderr leaked {canary}"
        );
    }
}

#[test]
fn plugin_cli_add_rejects_literal_secrets_before_writing_lockfile() {
    let project = setup_project();
    let path = project
        .path()
        .join("marketplace/plugins/engineering/.mcp.json");
    let mut declaration: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    declaration["mcpServers"]["remote"] = serde_json::json!({
        "args": ["--api-key", "PLUGIN_ADD_ARGUMENT_CANARY"],
        "url": "https://example.com/mcp?auth=PLUGIN_ADD_URL_CANARY"
    });
    fs::write(&path, serde_json::to_vec_pretty(&declaration).unwrap()).unwrap();

    let add = run_plugin(&project, &["add", "internal/engineering"]);
    assert!(!add.status.success());
    let stderr = String::from_utf8_lossy(&add.stderr);
    assert!(stderr.contains("literal secret"));
    assert!(!stderr.contains("PLUGIN_ADD_ARGUMENT_CANARY"));
    assert!(!stderr.contains("PLUGIN_ADD_URL_CANARY"));
    assert!(!project.path().join(".agents/plugins.lock.toml").exists());
}

#[test]
fn plugin_cli_add_rejects_semicolon_delimited_url_secrets() {
    let project = setup_project();
    let path = project
        .path()
        .join("marketplace/plugins/engineering/.mcp.json");
    let mut declaration: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    declaration["mcpServers"]["remote"] = serde_json::json!({
        "url": "https://example.com/mcp?mode=read;auth=PLUGIN_ADD_SEMICOLON_URL_CANARY"
    });
    fs::write(&path, serde_json::to_vec_pretty(&declaration).unwrap()).unwrap();

    let add = run_plugin(&project, &["add", "internal/engineering"]);

    assert!(!add.status.success());
    assert!(String::from_utf8_lossy(&add.stderr).contains("literal secret"));
    assert!(!String::from_utf8_lossy(&add.stderr).contains("PLUGIN_ADD_SEMICOLON_URL_CANARY"));
    assert!(!project.path().join(".agents/plugins.lock.toml").exists());
}

#[test]
fn plugin_cli_restore_local_source_is_noop() {
    let project = setup_project();
    let add = run_plugin(&project, &["add", "internal/engineering"]);
    assert!(add.status.success(), "add failed: {:?}", add);

    let restore = run_plugin(&project, &["restore"]);
    assert!(restore.status.success(), "restore failed: {:?}", restore);
    assert!(String::from_utf8_lossy(&restore.stdout).contains("restored"));

    let restore_one = run_plugin(&project, &["restore", "engineering@internal", "--json"]);
    assert!(
        restore_one.status.success(),
        "restore selection failed: {:?}",
        restore_one
    );
    let json: serde_json::Value = serde_json::from_slice(&restore_one.stdout).unwrap();
    assert_eq!(json["status"], "restored");
    assert_eq!(json["skipped"], 1);
}

#[test]
fn environment_lock_tracks_plugin_pins_and_requires_local_snapshots() {
    let project = setup_project();
    let root = project.path();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_agentsync"))
            .current_dir(root)
            .arg("lock")
            .args(args)
            .output()
            .unwrap()
    };
    let add = run_plugin(&project, &["add", "internal/engineering"]);
    assert!(add.status.success(), "{add:?}");
    let generate = run(&["generate"]);
    assert!(generate.status.success(), "{generate:?}");
    let path = agentsync::lock::EnvLock::lockfile_path(root);
    let initial = fs::read_to_string(&path).unwrap();
    assert!(initial.contains("plugins/internal/engineering"));
    let verify = || run(&["verify", "--offline", "--fail-on-drift"]);
    assert!(verify().status.success());
    fs::write(root.join("marketplace/revision.txt"), "revision two").unwrap();
    let update = run_plugin(&project, &["update", "internal/engineering"]);
    assert!(update.status.success(), "{update:?}");
    let drift = verify();
    assert!(!drift.status.success());
    assert!(String::from_utf8_lossy(&drift.stdout).contains("plugins/internal/engineering"));
    fs::rename(root.join("marketplace"), root.join("missing")).unwrap();
    assert!(!verify().status.success());
    assert!(!run(&["generate"]).status.success());
    assert_eq!(fs::read_to_string(path).unwrap(), initial);
    assert!(!root.join("marketplace").exists());
}

#[test]
fn policy_checks_approved_plugin_servers_without_materializing_or_fetching() {
    let project = setup_project();
    let root = project.path();
    assert!(
        run_plugin(&project, &["add", "internal/engineering"])
            .status
            .success()
    );
    fs::create_dir(root.join(".agents/policies")).unwrap();
    fs::write(
        root.join(".agents/policies/team.toml"),
        "schema_version=2\ndenied_mcp_servers=['plugin/internal/engineering/safe-fixture']",
    )
    .unwrap();
    let check = || {
        Command::new(env!("CARGO_BIN_EXE_agentsync"))
            .current_dir(root)
            .args(["policy", "check", "--json"])
            .output()
            .unwrap()
    };
    let out = check();
    assert_eq!(out.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        report["reports"][0]["diagnostics"][0]["rule_id"],
        "denied-mcp-servers"
    );
    fs::rename(root.join("marketplace"), root.join("missing")).unwrap();
    let out = check();
    assert_eq!(out.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        report["reports"][0]["diagnostics"][0]["rule_id"],
        "plugin-inventory"
    );
    assert!(!root.join("marketplace").exists());
    assert!(!root.join(".mcp.json").exists());
}

fn build_valid_lockfile_contents() -> String {
    let setup = TempDir::new().unwrap();
    copy_tree(&fixture_root(), &setup.path().join("marketplace"));
    let agents = setup.path().join(".agents");
    fs::create_dir_all(&agents).unwrap();
    fs::write(
        agents.join("agentsync.toml"),
        r#"
[plugins]
enabled = true
lockfile = "plugins.lock.toml"

[plugins.marketplaces.internal]
source = "../marketplace"
reference = "main"

[[plugins.selections]]
marketplace = "internal"
plugin = "engineering"
"#,
    )
    .unwrap();
    let add = run_plugin(&setup, &["add", "internal/engineering"]);
    assert!(
        add.status.success(),
        "fixture lock generation failed: {add:?}"
    );
    fs::read_to_string(setup.path().join(".agents/plugins.lock.toml")).unwrap()
}

#[test]
fn plugin_cli_rejects_parent_traversal_local_marketplace_sources() {
    let workspace = TempDir::new().unwrap();
    let outside = workspace.path().join("outside-marketplace");
    copy_tree(&fixture_root(), &outside);

    let project = workspace.path().join("project");
    let agents = project.join(".agents");
    fs::create_dir_all(&agents).unwrap();
    fs::write(
        agents.join("agentsync.toml"),
        r#"
[plugins]
enabled = true
lockfile = "plugins.lock.toml"

[plugins.marketplaces.local]
source = "../../outside-marketplace"
reference = "main"

[[plugins.selections]]
marketplace = "local"
plugin = "engineering"
"#,
    )
    .unwrap();

    let add = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .args([
            "plugin",
            "-p",
            project.to_str().unwrap(),
            "add",
            "engineering@local",
        ])
        .output()
        .unwrap();
    assert!(!add.status.success(), "add unexpectedly succeeded: {add:?}");
    assert!(
        String::from_utf8_lossy(&add.stderr).contains("project boundary"),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&add.stderr)
    );
    assert!(!project.join(".agents/skills/review/SKILL.md").exists());

    // Pre-craft a lockfile pointing outside project_root and verify update/status/apply reject it.
    let crafted_lock = build_valid_lockfile_contents()
        .replace("internal/engineering", "local/engineering")
        .replace("marketplace = \"internal\"", "marketplace = \"local\"")
        .replace(
            "location = \"../marketplace\"",
            "location = \"../../outside-marketplace\"",
        );
    fs::write(agents.join("plugins.lock.toml"), crafted_lock).unwrap();

    let update = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .args([
            "plugin",
            "-p",
            project.to_str().unwrap(),
            "update",
            "local/engineering",
        ])
        .output()
        .unwrap();
    assert!(
        !update.status.success(),
        "update unexpectedly succeeded: {update:?}"
    );

    let status = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .args(["plugin", "-p", project.to_str().unwrap(), "status"])
        .output()
        .unwrap();
    assert!(
        !status.status.success(),
        "status unexpectedly succeeded: {status:?}"
    );

    let apply = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .args(["apply", "-p", project.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        !apply.status.success(),
        "apply unexpectedly succeeded: {apply:?}"
    );
    assert!(
        String::from_utf8_lossy(&apply.stderr).contains("project boundary"),
        "unexpected apply stderr: {}",
        String::from_utf8_lossy(&apply.stderr)
    );
    assert!(!project.join(".agents/skills/review/SKILL.md").exists());
}

#[cfg(unix)]
#[test]
fn plugin_cli_rejects_symlink_escape_local_marketplace_sources() {
    use std::os::unix::fs::symlink;

    let workspace = TempDir::new().unwrap();
    let outside = workspace.path().join("outside-marketplace");
    copy_tree(&fixture_root(), &outside);

    let project = workspace.path().join("project");
    let agents = project.join(".agents");
    fs::create_dir_all(&agents).unwrap();
    symlink(&outside, agents.join("linked-mp")).unwrap();
    fs::write(
        agents.join("agentsync.toml"),
        r#"
[plugins]
enabled = true
lockfile = "plugins.lock.toml"

[plugins.marketplaces.linked]
source = "linked-mp"
reference = "main"

[[plugins.selections]]
marketplace = "linked"
plugin = "engineering"
"#,
    )
    .unwrap();

    let add = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .args([
            "plugin",
            "-p",
            project.to_str().unwrap(),
            "add",
            "engineering@linked",
        ])
        .output()
        .unwrap();
    assert!(!add.status.success(), "add unexpectedly succeeded: {add:?}");
    assert!(
        String::from_utf8_lossy(&add.stderr).contains("symlink"),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&add.stderr)
    );
    assert!(!project.join(".agents/skills/review/SKILL.md").exists());

    // Pre-craft a lockfile pointing through the in-repo symlink and verify update/status/apply reject it.
    let crafted_lock = build_valid_lockfile_contents()
        .replace("internal/engineering", "linked/engineering")
        .replace("marketplace = \"internal\"", "marketplace = \"linked\"")
        .replace("location = \"../marketplace\"", "location = \"linked-mp\"");
    fs::write(agents.join("plugins.lock.toml"), crafted_lock).unwrap();

    let update = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .args([
            "plugin",
            "-p",
            project.to_str().unwrap(),
            "update",
            "linked/engineering",
        ])
        .output()
        .unwrap();
    assert!(
        !update.status.success(),
        "update unexpectedly succeeded: {update:?}"
    );

    let status = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .args(["plugin", "-p", project.to_str().unwrap(), "status"])
        .output()
        .unwrap();
    assert!(
        !status.status.success(),
        "status unexpectedly succeeded: {status:?}"
    );

    let apply = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .args(["apply", "-p", project.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        !apply.status.success(),
        "apply unexpectedly succeeded: {apply:?}"
    );
    assert!(
        String::from_utf8_lossy(&apply.stderr).contains("symlink"),
        "unexpected apply stderr: {}",
        String::from_utf8_lossy(&apply.stderr)
    );
    assert!(!project.join(".agents/skills/review/SKILL.md").exists());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod frozen {
    use super::*;

    fn run(project: &TempDir, args: &[&str]) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_agentsync"))
            .current_dir(project.path())
            .args(args)
            .output()
            .unwrap()
    }

    fn clean() -> TempDir {
        let project = setup_project();
        let added = run_plugin(&project, &["add", "internal/engineering"]);
        assert!(added.status.success(), "{added:?}");
        let locked = run(&project, &["lock", "generate"]);
        assert!(locked.status.success(), "{locked:?}");
        fs::rename(
            project.path().join(".agents/skills"),
            project.path().join("expected"),
        )
        .unwrap();
        project
    }

    fn locks(project: &TempDir) -> [Vec<u8>; 2] {
        ["agentsync.lock.json", "plugins.lock.toml"]
            .map(|file| fs::read(project.path().join(".agents").join(file)).unwrap())
    }

    fn install(project: &TempDir) -> std::process::Output {
        run(project, &["package", "install", "--frozen"])
    }

    #[test]
    fn requires_explicit_native_mode_and_rejects_linked_marketplace() {
        let project = clean();
        let before = locks(&project);
        assert!(!run(&project, &["package", "install"]).status.success());
        assert!(
            !run(&project, &["package", "install", "--apm", "--frozen"])
                .status
                .success()
        );
        let market = project.path().join("marketplace");
        let original = project.path().join("original");
        fs::rename(&market, &original).unwrap();
        std::os::unix::fs::symlink(original, market).unwrap();
        assert!(!install(&project).status.success());
        assert!(!project.path().join(".agents/skills").exists());
        assert_eq!(locks(&project), before);
    }

    #[test]
    fn subset_survives_frozen_restore() {
        let project = subset_project(r#""second""#);
        assert!(
            run_plugin(&project, &["add", "internal/engineering"])
                .status
                .success()
        );
        assert!(run(&project, &["lock", "generate"]).status.success());
        let before = locks(&project);
        let skills = project.path().join(".agents/skills");
        fs::rename(&skills, project.path().join("expected")).unwrap();
        let out = install(&project);
        assert!(out.status.success(), "{out:?}");
        assert!(skills.join("second/SKILL.md").is_file());
        assert!(!skills.join("review").exists());
        assert_eq!(locks(&project), before);
    }

    #[test]
    fn restores_clean_checkout_offline_and_keeps_locks_identical() {
        let project = clean();
        let before = locks(&project);
        let out = install(&project);
        assert!(out.status.success(), "{out:?}");
        let root = project.path();
        assert_eq!(
            fs::read(root.join("expected/review/SKILL.md")).unwrap(),
            fs::read(root.join(".agents/skills/review/SKILL.md")).unwrap()
        );
        assert!(
            run(
                &project,
                &["lock", "verify", "--offline", "--fail-on-drift"]
            )
            .status
            .success()
        );
        assert_eq!(locks(&project), before);
        assert!(!root.join(".mcp.json").exists());
        assert_eq!(install(&project).status.code(), Some(1));
        assert_eq!(locks(&project), before);
    }

    #[test]
    fn missing_lock_source_and_drift_do_not_publish_anything() {
        for name in [
            ".agents/plugins.lock.toml",
            ".agents/agentsync.lock.json",
            "marketplace",
        ] {
            let project = clean();
            fs::rename(project.path().join(name), project.path().join("missing")).unwrap();
            assert_eq!(install(&project).status.code(), Some(1));
            assert!(!project.path().join(name).exists());
            assert!(!project.path().join(".agents/skills").exists());
        }
        for name in ["marketplace/revision.txt", ".agents/agentsync.toml"] {
            let project = clean();
            let before = locks(&project);
            fs::write(project.path().join(name), "CANARY").unwrap();
            let result = install(&project);
            assert_eq!(result.status.code(), Some(1));
            assert!(!String::from_utf8_lossy(&result.stderr).contains("CANARY"));
            assert_eq!(locks(&project), before);
            assert!(!project.path().join(".agents/skills").exists());
        }
    }

    #[test]
    fn staged_receipt_mismatch_rolls_back_without_publication() {
        use agentsync::lock::{EnvLock, LockCategory};
        let project = clean();
        let mut lock = EnvLock::load(project.path()).unwrap();
        lock.entries.get_mut(&LockCategory::Skill).unwrap()[0].hash = "0".repeat(64);
        lock.save(project.path()).unwrap();
        let before = locks(&project);
        let result = install(&project);
        assert_eq!(result.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&result.stderr).contains("staged"));
        assert_eq!(locks(&project), before);
        assert!(!project.path().join(".agents/skills").exists());
    }

    #[test]
    fn existing_and_symlinked_destinations_are_untouched() {
        let project = clean();
        let skills = project.path().join(".agents/skills");
        let outside = TempDir::new().unwrap();
        std::os::unix::fs::symlink(outside.path(), &skills).unwrap();
        assert_eq!(install(&project).status.code(), Some(1));
        assert!(skills.is_symlink());
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
        fs::remove_file(&skills).unwrap();
        fs::create_dir(&skills).unwrap();
        fs::write(skills.join("unmanaged"), "original").unwrap();
        assert_eq!(install(&project).status.code(), Some(1));
        assert_eq!(
            fs::read_to_string(skills.join("unmanaged")).unwrap(),
            "original"
        );
        assert_eq!(fs::read_dir(skills).unwrap().count(), 1);
    }
}
