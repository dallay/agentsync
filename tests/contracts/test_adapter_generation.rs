use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::TempDir;

fn project() -> TempDir {
    let project = TempDir::new().unwrap();
    let definitions = project.path().join(".agents/agent-definitions");
    fs::create_dir_all(&definitions).unwrap();
    fs::write(
        definitions.join("reviewer.md"),
        "Review source changes without editing files.\n",
    )
    .unwrap();
    fs::write(
        project.path().join(".agents/agentsync.toml"),
        r#"
[agent_definitions]
schema_version = 1

[agent_definitions.definitions.reviewer]
name = "Review Bot"
description = "Reviews source changes"
role = "subagent"
instructions_source = ".agents/agent-definitions/reviewer.md"
permission_policy = "read-only"

[agent_definitions.definitions.reviewer.metadata]
max_steps = 8
"#,
    )
    .unwrap();
    project
}

fn make_codex_definition_compatible(project: &TempDir) {
    let config = project.path().join(".agents/agentsync.toml");
    let contents = fs::read_to_string(&config)
        .unwrap()
        .replace(
            "permission_policy = \"read-only\"",
            "permission_policy = \"inherit\"",
        )
        .replace(
            "\n[agent_definitions.definitions.reviewer.metadata]\nmax_steps = 8\n",
            "\n",
        );
    fs::write(config, contents).unwrap();
}

fn run(project: &TempDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(project.path())
        .args(["adapter"])
        .args(args)
        .args(["--project-root"])
        .arg(project.path())
        .output()
        .unwrap()
}

fn assert_matches_fixture(actual: &str, fixture: &str) {
    let actual = actual.replace("\r\n", "\n").replace('\r', "\n");
    let fixture = fixture.replace("\r\n", "\n").replace('\r', "\n");
    assert!(actual.ends_with('\n'));
    assert_eq!(actual.strip_suffix('\n'), Some(fixture.as_str()));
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
                    fs::read_link(path)
                        .unwrap()
                        .to_string_lossy()
                        .as_bytes()
                        .to_vec(),
                );
            } else if metadata.is_dir() {
                entries.insert(relative, b"directory".to_vec());
                visit(root, &path, entries);
            } else {
                entries.insert(relative, fs::read(path).unwrap());
            }
        }
    }

    let mut entries = BTreeMap::new();
    visit(root, root, &mut entries);
    entries
}

#[test]
fn preview_shows_opencode_candidate_and_does_not_write_files() {
    let project = project();
    let before = snapshot(project.path());

    let output = run(&project, &["preview", "--provider", "opencode", "--json"]);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["schema_version"], json!(1));
    assert_eq!(report["provider"], "opencode");
    let entry = &report["entries"][0];
    assert_eq!(entry["definition_id"], "reviewer");
    assert_eq!(entry["destination"], ".opencode/agents/reviewer.md");
    assert_eq!(entry["status"], "requires-human-review");
    let candidate = entry["content"].as_str().unwrap();
    assert!(candidate.contains("name: \"Review Bot\""));
    assert!(candidate.contains("mode: \"subagent\""));
    assert!(candidate.contains("steps: 8"));
    assert!(candidate.contains("Review source changes without editing files."));
    let frontmatter = candidate
        .strip_prefix("---\n")
        .unwrap()
        .split_once("\n---\n")
        .unwrap()
        .0;
    let native: Value = serde_saphyr::from_str(frontmatter).unwrap();
    assert_eq!(native["mode"], "subagent");
    assert_eq!(native["permissions"][0]["effect"], "deny");
    assert_eq!(native["permissions"][1]["action"], "external_directory");
    assert_eq!(native["permissions"][1]["effect"], "deny");
    assert_eq!(native["permissions"][2]["action"], "read");
    let deny_all = candidate.find("- action: \"*\"").unwrap();
    let read_allow = candidate.find("- action: \"read\"").unwrap();
    assert!(deny_all < read_allow);
    assert!(!candidate.contains("action: \"shell\"\n    resource: \"*\"\n    effect: allow"));
    assert_eq!(snapshot(project.path()), before);
}

#[test]
fn workspace_write_opencode_rules_allow_only_scoped_tools_after_default_deny() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = fs::read_to_string(&config_path).unwrap().replace(
        "permission_policy = \"read-only\"",
        "permission_policy = \"workspace-write\"",
    );
    fs::write(config_path, config).unwrap();

    let output = run(&project, &["preview", "--provider", "opencode", "--json"]);

    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let candidate = report["entries"][0]["content"].as_str().unwrap();
    let frontmatter = candidate
        .strip_prefix("---\n")
        .unwrap()
        .split_once("\n---\n")
        .unwrap()
        .0;
    let native: Value = serde_saphyr::from_str(frontmatter).unwrap();
    let rules = native["permissions"].as_array().unwrap();
    assert_eq!(rules[0]["action"], "*");
    assert_eq!(rules[0]["effect"], "deny");
    assert_eq!(rules[1]["action"], "external_directory");
    assert_eq!(rules[1]["effect"], "deny");
    let allowed_actions = rules[2..]
        .iter()
        .map(|rule| rule["action"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(allowed_actions, ["read", "glob", "grep", "edit"]);
}

#[test]
fn generate_writes_opencode_definition_and_is_idempotent() {
    let project = project();

    let first = run(
        &project,
        &["generate", "--provider", "opencode", "--accept-review"],
    );

    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let output_path = project.path().join(".opencode/agents/reviewer.md");
    let generated = fs::read_to_string(&output_path).unwrap();
    assert!(generated.contains("# Generated by AgentSync; definition: reviewer"));
    assert!(generated.contains("name: \"Review Bot\""));
    assert!(generated.contains("mode: \"subagent\""));
    assert!(generated.contains("steps: 8"));
    assert!(generated.contains("Review source changes without editing files."));
    assert_matches_fixture(
        &generated,
        include_str!("../fixtures/adapters/opencode-agent-frontmatter-v2.md"),
    );

    let second = run(
        &project,
        &["generate", "--provider", "opencode", "--accept-review"],
    );

    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert_eq!(fs::read_to_string(output_path).unwrap(), generated);

    fs::write(
        project.path().join(".agents/agent-definitions/reviewer.md"),
        "Review source changes and report findings.\n",
    )
    .unwrap();
    let update = run(
        &project,
        &["generate", "--provider", "opencode", "--accept-review"],
    );
    assert!(update.status.success(), "{update:?}");
    assert!(
        fs::read_to_string(project.path().join(".opencode/agents/reviewer.md"))
            .unwrap()
            .contains("Review source changes and report findings.")
    );
}

#[test]
fn generate_requires_review_acknowledgement_before_creating_output_directories() {
    let project = project();

    let output = run(&project, &["generate", "--provider", "opencode"]);

    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("--accept-review"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!project.path().join(".opencode").exists());
}

#[test]
fn generate_writes_codex_subagent_toml_with_developer_instructions() {
    let project = project();
    make_codex_definition_compatible(&project);

    let output = run(
        &project,
        &[
            "generate",
            "--provider",
            "codex",
            "--accept-review",
            "--json",
        ],
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["schema_version"], json!(1));
    assert_eq!(result["provider"], "codex");
    assert_eq!(result["generated"][0], ".codex/agents/reviewer.toml");
    assert_eq!(result["reports"][0]["disposition"], "review-required");
    assert!(
        !String::from_utf8_lossy(&output.stdout)
            .contains("Review source changes without editing files")
    );
    let generated = fs::read_to_string(project.path().join(".codex/agents/reviewer.toml")).unwrap();
    let parsed: toml::Value = toml::from_str(&generated).unwrap();
    assert_eq!(parsed["name"].as_str(), Some("Review Bot"));
    assert_eq!(
        parsed["description"].as_str(),
        Some("Reviews source changes")
    );
    assert_eq!(
        parsed["developer_instructions"].as_str(),
        Some("Review source changes without editing files.\n")
    );
    assert!(parsed.get("permissions").is_none());
    assert!(parsed.get("max_steps").is_none());
    assert_matches_fixture(
        &generated,
        include_str!("../fixtures/adapters/codex-custom-agent-toml-2026-12-28.toml"),
    );
}

#[test]
fn unknown_provider_has_unknown_fields_and_never_generates_files() {
    let project = project();
    let preview = run(&project, &["preview", "--provider", "unverified", "--json"]);

    assert!(preview.status.success(), "{preview:?}");
    let report: Value = serde_json::from_slice(&preview.stdout).unwrap();
    assert_eq!(report["entries"][0]["status"], "unknown");
    assert!(report["entries"][0]["content"].is_null());
    assert!(
        report["entries"][0]["report"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|field| field["disposition"] == "unknown")
    );

    let generation = run(
        &project,
        &["generate", "--provider", "unverified", "--accept-review"],
    );

    assert!(!generation.status.success());
    assert!(!project.path().join(".opencode").exists());
    assert!(!project.path().join(".codex").exists());
}

#[test]
fn codex_incompatible_permissions_and_limits_block_every_write() {
    let project = project();

    let output = run(
        &project,
        &["generate", "--provider", "codex", "--accept-review"],
    );

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("incompatible fields"));
    assert!(!project.path().join(".codex").exists());
}

#[test]
fn generation_preserves_an_unmanaged_native_file() {
    let project = project();
    let destination = project.path().join(".opencode/agents/reviewer.md");
    fs::create_dir_all(destination.parent().unwrap()).unwrap();
    fs::write(&destination, "User-owned OpenCode agent.\n").unwrap();

    let output = run(
        &project,
        &["generate", "--provider", "opencode", "--accept-review"],
    );

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not marked as AgentSync-managed"));
    assert_eq!(
        fs::read_to_string(destination).unwrap(),
        "User-owned OpenCode agent.\n"
    );
}

#[cfg(unix)]
#[test]
fn generation_refuses_a_symlinked_output_directory() {
    use std::os::unix::fs::symlink;

    let project = project();
    let outside = TempDir::new().unwrap();
    let external_before = snapshot(outside.path());
    symlink(outside.path(), project.path().join(".opencode")).unwrap();

    let output = run(
        &project,
        &["generate", "--provider", "opencode", "--accept-review"],
    );

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("is a symlink"));
    assert_eq!(snapshot(outside.path()), external_before);
}

#[test]
fn one_incompatible_definition_prevents_partial_generation() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let mut config = fs::read_to_string(&config_path).unwrap();
    config.push_str(
        r#"

[agent_definitions.definitions.z_incompatible]
name = "Limited Agent"
description = "Has an unsupported step limit"
role = "subagent"
instructions_source = ".agents/agent-definitions/reviewer.md"
permission_policy = "read-only"

[agent_definitions.definitions.z_incompatible.metadata]
max_steps = 0
"#,
    );
    fs::write(config_path, config).unwrap();

    let output = run(
        &project,
        &["generate", "--provider", "opencode", "--accept-review"],
    );

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("incompatible fields"));
    assert!(!project.path().join(".opencode").exists());
}

#[test]
fn claude_preview_uses_dated_matrix_but_has_no_generator() {
    let project = project();
    let preview = run(&project, &["preview", "--provider", "claude", "--json"]);

    assert!(preview.status.success(), "{preview:?}");
    let report: Value = serde_json::from_slice(&preview.stdout).unwrap();
    assert_eq!(report["entries"][0]["status"], "unsupported");
    assert_eq!(
        report["entries"][0]["report"]["schema_id"],
        "claude-code-subagent-frontmatter-2026-12-28"
    );
    assert!(report["entries"][0]["content"].is_null());

    let generation = run(
        &project,
        &["generate", "--provider", "claude", "--accept-review"],
    );
    assert!(!generation.status.success());
    assert!(!project.path().join(".claude").exists());
}

#[test]
fn opencode_reasoning_effort_requires_a_single_unversioned_model_id() {
    for metadata in [
        "reasoning_effort = \"high\"\n",
        "model = \"anthropic/claude-sonnet-5-5#high\"\nreasoning_effort = \"medium\"\n",
    ] {
        let project = project();
        let config_path = project.path().join(".agents/agentsync.toml");
        let config = fs::read_to_string(&config_path)
            .unwrap()
            .replace("max_steps = 8", metadata);
        fs::write(config_path, config).unwrap();

        let output = run(&project, &["preview", "--provider", "opencode", "--json"]);

        assert!(output.status.success(), "{output:?}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["entries"][0]["status"], "incompatible");
        assert!(report["entries"][0]["content"].is_null());
        assert_eq!(
            report["entries"][0]["report"]["disposition"],
            "incompatible"
        );
    }
}

#[test]
fn generation_rejects_case_insensitive_destination_collisions() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let mut config = fs::read_to_string(&config_path).unwrap();
    config.push_str(
        r#"

[agent_definitions.definitions.Reviewer]
name = "Second Reviewer"
description = "Collides on case-insensitive filesystems"
role = "subagent"
instructions_source = ".agents/agent-definitions/reviewer.md"
permission_policy = "read-only"

[agent_definitions.definitions.Reviewer.metadata]
max_steps = 8
"#,
    );
    fs::write(config_path, config).unwrap();

    let output = run(
        &project,
        &["generate", "--provider", "opencode", "--accept-review"],
    );

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("case-insensitive"));
    assert!(!project.path().join(".opencode").exists());
}

#[test]
fn generation_rejects_windows_reserved_agent_ids() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let mut config = fs::read_to_string(&config_path).unwrap();
    config.push_str(
        r#"

[agent_definitions.definitions.CON]
name = "Reserved Name"
description = "Windows device basename"
role = "subagent"
instructions_source = ".agents/agent-definitions/reviewer.md"
permission_policy = "read-only"

[agent_definitions.definitions.CON.metadata]
max_steps = 8
"#,
    );
    fs::write(config_path, config).unwrap();

    let preview = run(&project, &["preview", "--provider", "opencode", "--json"]);
    assert!(preview.status.success(), "{preview:?}");
    let report: Value = serde_json::from_slice(&preview.stdout).unwrap();
    let reserved = report["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["definition_id"] == "CON")
        .unwrap();
    assert_eq!(reserved["status"], "incompatible");
    assert!(reserved["content"].is_null());

    let generation = run(
        &project,
        &["generate", "--provider", "opencode", "--accept-review"],
    );
    assert!(!generation.status.success());
    assert!(!project.path().join(".opencode").exists());
}
