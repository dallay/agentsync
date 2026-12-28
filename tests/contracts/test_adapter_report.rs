use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::TempDir;

fn project() -> TempDir {
    project_for("codex")
}

fn project_for(provider: &str) -> TempDir {
    let project = TempDir::new().unwrap();
    std::fs::create_dir_all(project.path().join(".agents/agent-definitions")).unwrap();
    std::fs::write(
        project.path().join(".agents/agent-definitions/reviewer.md"),
        "Review source changes without editing files.\n",
    )
    .unwrap();
    std::fs::write(
        project.path().join(".agents/agentsync.toml"),
        format!(
            r#"
[agents.{provider}]
enabled = true

[agent_definitions]
schema_version = 1

[agent_definitions.definitions.reviewer]
name = "reviewer"
description = "Reviews source changes"
role = "subagent"
instructions_source = ".agents/agent-definitions/reviewer.md"
permission_policy = "read-only"

[agent_definitions.definitions.reviewer.metadata]
model = "anthropic/claude-sonnet-5-5"
"#
        ),
    )
    .unwrap();
    project
}

fn inspect(project: &TempDir) -> Output {
    inspect_for(project, "codex")
}

fn inspect_for(project: &TempDir, agent: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(project.path())
        .args(["inspect", "--agent", agent, "--json", "--project-root"])
        .arg(project.path())
        .output()
        .unwrap()
}

fn inspect_human_for(project: &TempDir, agent: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(project.path())
        .args(["inspect", "--agent", agent, "--project-root"])
        .arg(project.path())
        .output()
        .unwrap()
}

fn apply_dry_run(project: &TempDir) -> Output {
    apply_dry_run_with(project, &[])
}

fn apply_dry_run_with(project: &TempDir, options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(project.path())
        .args(["apply", "--dry-run", "--offline"])
        .args(options)
        .arg("--project-root")
        .arg(project.path())
        .output()
        .unwrap()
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

fn field<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["adapter_reports"][0]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|field| field["field"] == name)
        .unwrap_or_else(|| panic!("missing {name} field in {report}"))
}

#[test]
fn inspect_reports_versioned_field_support_without_writing_generated_files() {
    let project = project();
    let before = std::fs::read(project.path().join(".agents/agentsync.toml")).unwrap();

    let output = inspect(&project);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["schema_version"], json!(4));
    assert_eq!(report["adapter_reports"].as_array().unwrap().len(), 1);
    let adapter = &report["adapter_reports"][0];
    assert_eq!(adapter["definition_id"], "reviewer");
    assert_eq!(adapter["provider"], "codex");
    assert_eq!(adapter["schema_id"], "codex-custom-agent-toml-2026-12-27");
    assert_eq!(adapter["definition_schema_version"], 1);
    assert_eq!(adapter["verified_on"], "2026-12-27");
    assert_eq!(adapter["runtime_version"], Value::Null);
    assert_eq!(field(&report, "name")["disposition"], "translated");
    assert_eq!(field(&report, "description")["disposition"], "translated");
    assert_eq!(field(&report, "role")["disposition"], "defaulted");
    assert_eq!(
        field(&report, "instructions")["disposition"],
        "requires-human-review"
    );
    assert_eq!(field(&report, "permissions")["disposition"], "incompatible");
    assert_eq!(field(&report, "model")["disposition"], "incompatible");
    assert!(
        !String::from_utf8_lossy(&output.stdout)
            .contains("Review source changes without editing files")
    );
    assert_eq!(
        std::fs::read(project.path().join(".agents/agentsync.toml")).unwrap(),
        before
    );
    assert!(!project.path().join(".agents/generated-adapters").exists());
}

#[test]
fn inspect_normalizes_provider_aliases_before_schema_lookup() {
    let project = project();

    let output = inspect_for(&project, "codex-cli");

    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["adapter_reports"].as_array().unwrap().len(), 1);
    assert_eq!(report["adapter_reports"][0]["provider"], "codex");
    assert_eq!(
        report["adapter_reports"][0]["schema_id"],
        "codex-custom-agent-toml-2026-12-27"
    );
}

#[test]
fn inspect_human_output_prints_field_level_adapter_losses() {
    let project = project();
    let before = snapshot(project.path());

    let output = inspect_human_for(&project, "codex");

    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Adapter compatibility"), "{stdout}");
    assert!(stdout.contains("reviewer -> codex"), "{stdout}");
    assert!(
        stdout.contains("instructions -> developer_instructions: requires-human-review"),
        "{stdout}"
    );
    assert!(stdout.contains("permissions: incompatible"), "{stdout}");
    assert!(!stdout.contains("Review source changes without editing files"));
    assert_eq!(snapshot(project.path()), before);
}

#[test]
fn inspect_reports_codex_primary_role_as_incompatible() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path)
        .unwrap()
        .replace("role = \"subagent\"", "role = \"primary\"");
    std::fs::write(config_path, config).unwrap();

    let output = inspect(&project);

    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(field(&report, "role")["disposition"], "incompatible");
    assert_eq!(report["adapter_reports"][0]["disposition"], "incompatible");
}

#[test]
fn inspect_rejects_unsupported_agent_definition_schema_versions() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path)
        .unwrap()
        .replace("schema_version = 1", "schema_version = 99");
    std::fs::write(config_path, config).unwrap();

    let output = inspect(&project);

    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("Unsupported agent definitions schema version")
    );
}

#[test]
fn inspect_rejects_instruction_sources_outside_the_project_root() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path)
        .unwrap()
        .replace(".agents/agent-definitions/reviewer.md", "../../outside.md");
    std::fs::write(config_path, config).unwrap();

    let output = inspect(&project);

    assert!(!output.status.success());
    let output_text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output_text.contains("Invalid instructions source"),
        "{output_text}"
    );
}

#[test]
fn inspect_rejects_unknown_agent_definition_fields() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path).unwrap().replace(
        "permission_policy = \"read-only\"",
        "permisions = \"read-only\"\npermission_policy = \"read-only\"",
    );
    std::fs::write(config_path, config).unwrap();

    let output = inspect(&project);

    assert!(!output.status.success());
    let output_text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output_text.contains("Failed to parse config file"),
        "{output_text}"
    );
}

#[test]
fn inspect_reports_opencode_file_schema_without_assuming_runtime_model_availability() {
    let project = project_for("opencode");
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path).unwrap().replace(
        "permission_policy = \"read-only\"",
        "permission_policy = \"inherit\"",
    );
    std::fs::write(config_path, config).unwrap();

    let output = inspect_for(&project, "opencode");

    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let adapter = &report["adapter_reports"][0];
    assert_eq!(adapter["schema_id"], "opencode-agent-frontmatter-v2");
    assert_eq!(adapter["runtime_version"], Value::Null);
    assert_eq!(adapter["loss_count"], 3);
    assert_eq!(
        field(&report, "instructions")["target_field"],
        "markdown_body"
    );
    assert_eq!(
        field(&report, "model")["disposition"],
        "requires-human-review"
    );
    assert_eq!(
        field(&report, "permissions")["disposition"],
        "requires-human-review"
    );
}

#[test]
fn inspect_reports_codex_inherited_permissions_as_defaulted() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path).unwrap().replace(
        "permission_policy = \"read-only\"",
        "permission_policy = \"inherit\"",
    );
    std::fs::write(config_path, config).unwrap();

    let output = inspect(&project);

    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(field(&report, "permissions")["disposition"], "defaulted");
}

#[test]
fn inspect_reports_claude_permission_semantics_for_human_review() {
    let project = project_for("claude");

    let output = inspect_for(&project, "claude");

    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let adapter = &report["adapter_reports"][0];
    assert_eq!(
        adapter["schema_id"],
        "claude-code-subagent-frontmatter-2026-12-27"
    );
    assert_eq!(
        field(&report, "permissions")["disposition"],
        "requires-human-review"
    );
    assert_eq!(
        field(&report, "instructions")["target_field"],
        "markdown_body"
    );
}

#[test]
fn inspect_reports_claude_name_constraints_as_incompatible() {
    let invalid_names = [
        "-reviewer".to_string(),
        "bad:reviewer".to_string(),
        "x".repeat(257),
    ];
    for name in invalid_names {
        let project = project_for("claude");
        let config_path = project.path().join(".agents/agentsync.toml");
        let config = std::fs::read_to_string(&config_path)
            .unwrap()
            .replace("name = \"reviewer\"", &format!("name = \"{name}\""));
        std::fs::write(config_path, config).unwrap();

        let output = inspect_for(&project, "claude");

        assert!(output.status.success(), "{output:?}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(field(&report, "name")["disposition"], "incompatible");
    }
}

#[test]
fn inspect_requires_positive_opencode_max_steps() {
    for (steps, expected) in [(0, "incompatible"), (8, "translated")] {
        let project = project_for("opencode");
        let config_path = project.path().join(".agents/agentsync.toml");
        let config = std::fs::read_to_string(&config_path).unwrap().replace(
            "model = \"anthropic/claude-sonnet-5-5\"",
            &format!("model = \"anthropic/claude-sonnet-5-5\"\nmax_steps = {steps}"),
        );
        std::fs::write(config_path, config).unwrap();

        let output = inspect_for(&project, "opencode");

        assert!(output.status.success(), "{output:?}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(field(&report, "max_steps")["disposition"], expected);
    }
}

#[test]
fn inspect_reports_unknown_fields_for_providers_without_versioned_schemas() {
    let project = project_for("copilot");

    let output = inspect_for(&project, "copilot");

    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["adapter_reports"].as_array().unwrap().len(), 1);
    let adapter = &report["adapter_reports"][0];
    assert_eq!(adapter["provider"], "copilot");
    assert_eq!(adapter["schema_id"], Value::Null);
    assert_eq!(adapter["disposition"], "unknown");
    assert!(
        adapter["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|field| field["disposition"] == "unknown")
    );
    assert!(adapter["fields"].as_array().unwrap().len() >= 5);
}

#[cfg(unix)]
#[test]
fn inspect_rejects_symlinked_instruction_sources() {
    use std::os::unix::fs::symlink;

    let project = project();
    let instructions = project.path().join(".agents/agent-definitions/reviewer.md");
    std::fs::write(
        project.path().join(".agents/agent-definitions/actual.md"),
        "Do not inline this content in reports.\n",
    )
    .unwrap();
    std::fs::remove_file(&instructions).unwrap();
    symlink("actual.md", &instructions).unwrap();

    let output = inspect(&project);

    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        field(&report, "instructions")["disposition"],
        "incompatible"
    );
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains("Do not inline this content in reports")
    );
}

#[test]
fn apply_dry_run_prints_field_losses_without_generating_native_files() {
    let project = project();
    let before = snapshot(project.path());

    let output = apply_dry_run(&project);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Adapter compatibility"), "{stdout}");
    assert!(stdout.contains("reviewer"), "{stdout}");
    assert!(stdout.contains("permissions"), "{stdout}");
    assert!(stdout.contains("incompatible"), "{stdout}");
    assert!(stdout.contains("requires-human-review"), "{stdout}");
    assert_eq!(snapshot(project.path()), before);
    assert!(!project.path().join(".agents/generated-adapters").exists());
}

#[test]
fn apply_dry_run_prints_unknown_schema_without_inventing_support() {
    let project = project_for("copilot");

    let output = apply_dry_run(&project);

    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("unknown schema"), "{stdout}");
    assert!(stdout.contains("unknown"), "{stdout}");
}

#[test]
fn apply_dry_run_uses_the_linker_agent_filter_for_aliases() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path).unwrap().replace(
        "[agents.codex]\nenabled = true",
        "[agents.codex]\nenabled = true\n[agents.opencode]\nenabled = true",
    );
    std::fs::write(config_path, config).unwrap();

    let output = apply_dry_run_with(&project, &["--agents", "code"]);

    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("reviewer -> codex"), "{stdout}");
    assert!(stdout.contains("reviewer -> opencode"), "{stdout}");
    assert!(!stdout.contains("unknown schema"), "{stdout}");
}

#[test]
fn apply_dry_run_resolves_default_agent_aliases() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path)
        .unwrap()
        .replace(
            "[agents.codex]\nenabled = true",
            "default_agents = [\"codex-cli\"]\n[agents.codex]\nenabled = true\n[agents.opencode]\nenabled = true",
        );
    std::fs::write(config_path, config).unwrap();

    let output = apply_dry_run(&project);

    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("reviewer -> codex"), "{stdout}");
    assert!(!stdout.contains("reviewer -> opencode"), "{stdout}");
    assert!(!stdout.contains("unknown schema"), "{stdout}");
}

#[test]
fn apply_dry_run_does_not_report_disabled_agent_matches() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path)
        .unwrap()
        .replace(
            "[agents.codex]\nenabled = true",
            "[agents.codex]\nenabled = true\n[agents.opencode]\nenabled = true\n[agents.copilot]\nenabled = false",
        );
    std::fs::write(config_path, config).unwrap();

    let output = apply_dry_run_with(&project, &["--agents", "c"]);

    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("reviewer -> codex"), "{stdout}");
    assert!(stdout.contains("reviewer -> opencode"), "{stdout}");
    assert!(!stdout.contains("copilot"), "{stdout}");
}

#[test]
fn audit_remains_available_with_unsupported_agent_definition_schema() {
    let project = project();
    let skill = project.path().join(".agents/skills/demo");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(skill.join("SKILL.md"), "Read the local guide.\n").unwrap();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path)
        .unwrap()
        .replace("schema_version = 1", "schema_version = 99");
    std::fs::write(config_path, config).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(project.path())
        .args(["audit", "--skill", "demo", "--format", "json"])
        .output()
        .unwrap();

    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["status"], "complete");
}

#[test]
fn policy_validation_ignores_unsupported_agent_definition_schema() {
    let project = project();
    std::fs::create_dir_all(project.path().join(".agents/policies")).unwrap();
    std::fs::write(
        project.path().join(".agents/policies/team.toml"),
        "schema_version = 1\n",
    )
    .unwrap();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path)
        .unwrap()
        .replace("schema_version = 1", "schema_version = 99");
    std::fs::write(config_path, config).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(project.path())
        .args(["policy", "--project-root"])
        .arg(project.path())
        .output()
        .unwrap();

    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("All policies passed"));
}

#[test]
fn native_import_preserves_existing_config_with_unsupported_adapter_schema() {
    let project = project();
    std::fs::write(
        project.path().join(".mcp.json"),
        r#"{"mcpServers":{"shared":{"command":"node","args":["server.js"]}}}"#,
    )
    .unwrap();
    let config_path = project.path().join(".agents/agentsync.toml");
    let mut config = std::fs::read_to_string(&config_path).unwrap();
    config.push_str("\n[mcp_servers.shared]\ncommand = \"node\"\nargs = [\"server.js\"]\n");
    config = config.replace("schema_version = 1", "schema_version = 99");
    std::fs::write(config_path, config).unwrap();

    let result = agentsync::import::import_native_config(project.path(), "claude").unwrap();

    assert!(result.diff.mcp_added.is_empty());
    assert!(result.diff.mcp_modified.is_empty());
    assert!(result.diff.instructions_added.is_empty());
}

#[test]
fn clean_and_revert_recover_with_unsupported_agent_definition_schema() {
    for operation in ["clean", "revert"] {
        let project = TempDir::new().unwrap();
        let agents = project.path().join(".agents");
        std::fs::create_dir_all(&agents).unwrap();
        std::fs::write(agents.join("AGENTS.md"), "managed agent instructions\n").unwrap();
        std::fs::write(
            agents.join("agentsync.toml"),
            r#"
[agents.codex]
enabled = true
[agents.codex.targets.instructions]
source = "AGENTS.md"
destination = "AGENTS.md"
type = "symlink"
"#,
        )
        .unwrap();

        let apply = Command::new(env!("CARGO_BIN_EXE_agentsync"))
            .current_dir(project.path())
            .args([
                "--log-level",
                "off",
                "apply",
                "--offline",
                "--no-gitignore",
                "--project-root",
            ])
            .arg(project.path())
            .output()
            .unwrap();
        assert!(apply.status.success(), "{apply:?}");
        let destination = project.path().join("AGENTS.md");
        assert!(
            std::fs::symlink_metadata(&destination)
                .unwrap()
                .is_symlink()
        );

        let config_path = agents.join("agentsync.toml");
        let mut config = std::fs::read_to_string(&config_path).unwrap();
        config.push_str("\n[agent_definitions]\nschema_version = 99\n");
        std::fs::write(config_path, config).unwrap();

        let cleanup = Command::new(env!("CARGO_BIN_EXE_agentsync"))
            .current_dir(project.path())
            .args(["--log-level", "off", operation, "--project-root"])
            .arg(project.path())
            .output()
            .unwrap();

        assert!(cleanup.status.success(), "{operation}: {cleanup:?}");
        assert!(std::fs::symlink_metadata(destination).is_err());
        assert_eq!(
            std::fs::read_to_string(agents.join("AGENTS.md")).unwrap(),
            "managed agent instructions\n"
        );
    }
}

#[cfg(unix)]
#[test]
fn clean_preserves_unmanaged_links_excluded_by_active_profile_during_adapter_recovery() {
    use std::os::unix::fs::symlink;

    let project = TempDir::new().unwrap();
    let agents = project.path().join(".agents");
    let profiles = agents.join("profiles");
    std::fs::create_dir_all(&profiles).unwrap();
    std::fs::write(agents.join("AGENTS.md"), "managed source\n").unwrap();
    std::fs::write(
        agents.join("agentsync.toml"),
        r#"
[profiles]
active = ["exclude-instructions"]

[agents.codex]
enabled = true

[agents.codex.targets.instructions]
source = "AGENTS.md"
destination = "AGENTS.md"
type = "symlink"

[agent_definitions]
schema_version = 99
"#,
    )
    .unwrap();
    std::fs::write(
        profiles.join("exclude-instructions.toml"),
        "schema_version = 1\n[remove_targets]\ncodex = ['instructions']\n",
    )
    .unwrap();
    let destination = project.path().join("AGENTS.md");
    symlink(".agents/AGENTS.md", &destination).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(project.path())
        .args(["clean", "--log-level", "off", "--project-root"])
        .arg(project.path())
        .output()
        .unwrap();

    assert!(output.status.success(), "{output:?}");
    assert!(
        std::fs::symlink_metadata(&destination)
            .unwrap()
            .is_symlink()
    );
    assert_eq!(
        std::fs::read_link(destination).unwrap(),
        PathBuf::from(".agents/AGENTS.md")
    );
}

#[test]
fn revert_removes_managed_gitignore_block_with_unsupported_adapter_schema() {
    let project = TempDir::new().unwrap();
    let data = TempDir::new().unwrap();
    let agents = project.path().join(".agents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(agents.join("AGENTS.md"), "managed agent instructions\n").unwrap();
    std::fs::write(project.path().join(".gitignore"), "node_modules/\n").unwrap();
    std::fs::write(
        agents.join("agentsync.toml"),
        r#"
[gitignore]
marker = "AdapterRecovery"

[agents.codex]
enabled = true
[agents.codex.targets.instructions]
source = "AGENTS.md"
destination = "AGENTS.md"
type = "symlink"
"#,
    )
    .unwrap();

    let apply = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(project.path())
        .env("AGENTSYNC_DATA_DIR", data.path())
        .args(["apply", "--offline", "--project-root"])
        .arg(project.path())
        .output()
        .unwrap();
    assert!(apply.status.success(), "{apply:?}");
    let ignore_path = project.path().join(".gitignore");
    let applied_ignore = std::fs::read_to_string(&ignore_path).unwrap();
    assert!(applied_ignore.contains("# START AdapterRecovery"));

    let config_path = agents.join("agentsync.toml");
    let mut config = std::fs::read_to_string(&config_path).unwrap();
    config.push_str("\n[agent_definitions]\nschema_version = 99\n");
    std::fs::write(config_path, config).unwrap();

    let revert = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(project.path())
        .env("AGENTSYNC_DATA_DIR", data.path())
        .args(["revert", "--project-root"])
        .arg(project.path())
        .output()
        .unwrap();

    assert!(revert.status.success(), "{revert:?}");
    assert!(!project.path().join("AGENTS.md").exists());
    assert_eq!(
        std::fs::read_to_string(ignore_path).unwrap(),
        "node_modules/\n"
    );
}
