use serde_json::Value;
use sha2::{Digest, Sha256};
use std::process::Command;
use tempfile::TempDir;

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_agentsync")
}

fn project() -> TempDir {
    let project = TempDir::new().unwrap();
    std::fs::create_dir_all(project.path().join(".agents/skills/demo")).unwrap();
    std::fs::create_dir_all(project.path().join(".agents/commands")).unwrap();
    std::fs::write(
        project.path().join(".agents/AGENTS.md"),
        "fixture instructions\n",
    )
    .unwrap();
    std::fs::write(
        project.path().join(".agents/skills/demo/SKILL.md"),
        "fixture skill\n",
    )
    .unwrap();
    std::fs::write(
        project.path().join(".agents/commands/review.md"),
        "fixture command\n",
    )
    .unwrap();
    std::fs::write(
        project.path().join(".agents/agentsync.toml"),
        r#"
source_dir = "."
[mcp]
enabled = true
merge_strategy = "merge"
[mcp_servers.fixture]
command = "fixture-mcp"
args = ["--token", "CANARY_ARG_SECRET", "--api-key=CANARY_INLINE_SECRET", "${MCP_TOKEN}"]
url = "https://user:CANARY_USERINFO_SECRET@example.invalid/path?token=CANARY_URL_SECRET&api_key=CANARY_QUERY_KEY_SECRET"
[mcp_servers.fixture.env]
API_TOKEN = "CANARY_ENV_SECRET"
LOG_LEVEL = "debug"
MCP_INSPECT_KEY_IDENTIFIER_CANARY_6d3 = "CANARY_ENV_KEY_VALUE"
[mcp_servers.fixture.headers]
Authorization = "Bearer CANARY_HEADER_SECRET"
[agents.opencode]
enabled = true
[agents.opencode.targets.instructions]
source = "AGENTS.md"
destination = "AGENTS.md"
type = "symlink"
[agents.opencode.targets.skills]
source = "skills"
destination = ".opencode/skills"
type = "symlink-contents"
[agents.opencode.targets.commands]
source = "commands"
destination = ".opencode/command"
type = "symlink-contents"
[agents.codex]
enabled = true
[agents.codex.targets.instructions]
source = "AGENTS.md"
destination = "AGENTS.md"
type = "symlink"
[agents.codex.targets.skills]
source = "skills"
destination = ".codex/skills"
type = "symlink-contents"
[agents.codex.targets.commands]
source = "commands"
destination = ".codex/commands"
type = "symlink-contents"
"#,
    )
    .unwrap();
    project
}

#[test]
fn inspect_resolves_explicitly_selected_profile_and_reports_origin() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let mut config = std::fs::read_to_string(&config_path).unwrap();
    config.push_str("\n[profiles]\nactive = [\"backend\"]\n");
    std::fs::write(&config_path, config).unwrap();

    let profiles_dir = project.path().join(".agents/profiles");
    std::fs::create_dir_all(&profiles_dir).unwrap();
    std::fs::write(
        profiles_dir.join("backend.toml"),
        r#"
schema_version = 1

[agents.opencode.targets.backend]
source = "../skills/demo/SKILL.md"
destination = "../../.opencode/backend.md"
type = "symlink"
"#,
    )
    .unwrap();

    let output = inspect(&project, "opencode", false);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let items = report["items"].as_array().unwrap();
    assert!(items.iter().any(|item| item["target"] == "instructions"));
    let backend = items
        .iter()
        .find(|item| item["target"] == "backend")
        .expect("explicitly selected profile target should be resolved");
    assert_eq!(backend["origin"], "config");
    assert_eq!(backend["profile"], "backend");
    assert_eq!(backend["source"], ".agents/skills/demo/SKILL.md");
    assert_eq!(backend["destination"], ".opencode/backend.md");
}

#[test]
fn inspect_separates_global_and_server_profile_provenance() {
    let global_project = project();
    let global_config_path = global_project.path().join(".agents/agentsync.toml");
    let mut global_config = std::fs::read_to_string(&global_config_path).unwrap();
    global_config.push_str("\n[profiles]\nactive = [\"mcp-off\"]\n");
    std::fs::write(&global_config_path, global_config).unwrap();
    let global_profiles = global_project.path().join(".agents/profiles");
    std::fs::create_dir_all(&global_profiles).unwrap();
    std::fs::write(
        global_profiles.join("mcp-off.toml"),
        "schema_version = 1\n\n[mcp]\nenabled = false\n",
    )
    .unwrap();

    let global_output = inspect(&global_project, "opencode", false);
    let global_report: Value = serde_json::from_slice(&global_output.stdout).unwrap();
    assert_eq!(global_report["mcp"]["profile"], "mcp-off");
    assert!(
        global_report["mcp"]["servers"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let server_project = project();
    let server_config_path = server_project.path().join(".agents/agentsync.toml");
    let mut server_config = std::fs::read_to_string(&server_config_path).unwrap();
    server_config.push_str("\n[profiles]\nactive = [\"server-only\"]\n");
    std::fs::write(&server_config_path, server_config).unwrap();
    let server_profiles = server_project.path().join(".agents/profiles");
    std::fs::create_dir_all(&server_profiles).unwrap();
    std::fs::write(
        server_profiles.join("server-only.toml"),
        "schema_version = 1\n\n[mcp_servers.fixture]\ncommand = \"profile-mcp\"\n",
    )
    .unwrap();

    let server_output = inspect(&server_project, "opencode", false);
    let server_report: Value = serde_json::from_slice(&server_output.stdout).unwrap();
    assert!(server_report["mcp"].get("profile").is_none());
    let fixture = server_report["mcp"]["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|server| server["name"] == "fixture")
        .unwrap();
    assert_eq!(fixture["origin"], "config");
    assert_eq!(fixture["profile"], "server-only");
}

#[test]
fn profile_selection_is_shared_by_inspect_apply_status_and_doctor() {
    let project = project();
    let data_root = TempDir::new().unwrap();
    let config_path = project.path().join(".agents/agentsync.toml");
    let mut config = std::fs::read_to_string(&config_path).unwrap();
    config.push_str("\n[profiles]\nactive = [\"backend\"]\n");
    std::fs::write(&config_path, config).unwrap();
    let profiles_dir = project.path().join(".agents/profiles");
    std::fs::create_dir_all(&profiles_dir).unwrap();
    std::fs::write(
        profiles_dir.join("backend.toml"),
        r#"
schema_version = 1

[agents.opencode.targets.backend]
source = "../skills/demo/missing.md"
destination = "../../.opencode/backend.md"
type = "symlink"
"#,
    )
    .unwrap();

    let inspect_output = inspect(&project, "opencode", false);
    let inspect_report: Value = serde_json::from_slice(&inspect_output.stdout).unwrap();
    assert!(
        inspect_report["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| {
                item["target"] == "backend"
                    && item["origin"] == "config"
                    && item["profile"] == "backend"
            })
    );

    let apply_output = Command::new(binary())
        .args(["--log-level", "off", "apply", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args([
            "--offline",
            "--no-gitignore",
            "--agents",
            "opencode",
            "--dry-run",
        ])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&apply_output.stdout).contains("missing.md"),
        "{}",
        String::from_utf8_lossy(&apply_output.stdout)
    );
    assert!(!project.path().join(".opencode/backend.md").exists());

    let status_output = Command::new(binary())
        .args(["--log-level", "off", "status", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&status_output.stdout).contains("backend.md"),
        "{}",
        String::from_utf8_lossy(&status_output.stdout)
    );

    let doctor_output = Command::new(binary())
        .args(["--log-level", "off", "doctor", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .output()
        .unwrap();
    let doctor_stdout = String::from_utf8_lossy(&doctor_output.stdout);
    assert!(doctor_stdout.contains("target backend"), "{doctor_stdout}");
    assert!(doctor_stdout.contains("missing.md"), "{doctor_stdout}");
}

#[cfg(unix)]
#[test]
fn apply_and_revert_use_the_same_active_profile_resolution() {
    let project = project();
    let data_root = TempDir::new().unwrap();
    let config_path = project.path().join(".agents/agentsync.toml");
    let mut config = std::fs::read_to_string(&config_path).unwrap();
    config.push_str("\n[profiles]\nactive = [\"backend\"]\n");
    std::fs::write(&config_path, config).unwrap();
    let profiles_dir = project.path().join(".agents/profiles");
    std::fs::create_dir_all(&profiles_dir).unwrap();
    std::fs::write(
        profiles_dir.join("backend.toml"),
        r#"
schema_version = 1

[agents.opencode.targets.backend]
source = "../skills/demo/SKILL.md"
destination = "../../.opencode/backend.md"
type = "symlink"
"#,
    )
    .unwrap();

    let apply = Command::new(binary())
        .args(["--log-level", "off", "apply", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--offline", "--no-gitignore", "--agents", "opencode"])
        .output()
        .unwrap();
    assert!(
        apply.status.success(),
        "{}",
        String::from_utf8_lossy(&apply.stderr)
    );
    let destination = project.path().join(".opencode/backend.md");
    assert!(destination.is_symlink());

    let revert = Command::new(binary())
        .args(["--log-level", "off", "revert", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--agents", "opencode"])
        .output()
        .unwrap();
    assert!(
        revert.status.success(),
        "{}",
        String::from_utf8_lossy(&revert.stderr)
    );
    assert!(!destination.exists());
    assert!(!destination.is_symlink());
}

#[cfg(unix)]
#[test]
fn revert_removes_destinations_from_a_previously_active_profile() {
    let project = project();
    let data_root = TempDir::new().unwrap();
    let source = project.path().join(".agents/skills/demo/backend.md");
    std::fs::write(&source, "backend profile content\n").unwrap();
    let profiles_dir = project.path().join(".agents/profiles");
    std::fs::create_dir_all(&profiles_dir).unwrap();
    std::fs::write(
        profiles_dir.join("backend.toml"),
        r#"
schema_version = 1

[agents.opencode.targets.backend]
source = "../skills/demo/backend.md"
destination = "../../.opencode/backend.md"
type = "symlink"

[agents.opencode.targets.backend-user]
source = "../skills/demo/backend.md"
destination = "../../.opencode/backend-user.md"
type = "symlink"
"#,
    )
    .unwrap();

    let use_profile = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "backend"])
        .output()
        .unwrap();
    assert!(use_profile.status.success());
    let apply = Command::new(binary())
        .args(["--log-level", "off", "apply", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--offline", "--no-gitignore", "--agents", "opencode"])
        .output()
        .unwrap();
    assert!(
        apply.status.success(),
        "{}",
        String::from_utf8_lossy(&apply.stderr)
    );

    let destination = project.path().join(".opencode/backend.md");
    let user_destination = project.path().join(".opencode/backend-user.md");
    let user_target = project.path().join(".agents/skills/demo/SKILL.md");
    assert!(destination.is_symlink());
    assert!(user_destination.is_symlink());
    std::fs::remove_file(&user_destination).unwrap();
    std::os::unix::fs::symlink(&user_target, &user_destination).unwrap();
    let clear_profile = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "--clear"])
        .output()
        .unwrap();
    assert!(clear_profile.status.success());

    let revert = Command::new(binary())
        .args(["--log-level", "off", "revert", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--agents", "opencode"])
        .output()
        .unwrap();
    assert!(
        revert.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&revert.stdout),
        String::from_utf8_lossy(&revert.stderr)
    );
    assert!(!destination.is_symlink());
    assert!(!destination.exists());
    assert!(user_destination.is_symlink());
    assert_eq!(std::fs::read_link(user_destination).unwrap(), user_target);
}

#[cfg(unix)]
#[test]
fn revert_uses_ownership_ledger_when_active_profile_is_invalid() {
    let project = project();
    let data_root = TempDir::new().unwrap();
    let source = project.path().join(".agents/skills/demo/backend.md");
    std::fs::write(&source, "backend profile content\n").unwrap();
    let profile_path = project.path().join(".agents/profiles/backend.toml");
    std::fs::create_dir_all(profile_path.parent().unwrap()).unwrap();
    std::fs::write(
        &profile_path,
        r#"
schema_version = 1

[agents.opencode.targets.backend]
source = "../skills/demo/backend.md"
destination = "../../.opencode/backend.md"
type = "symlink"
"#,
    )
    .unwrap();
    let use_profile = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "backend"])
        .output()
        .unwrap();
    assert!(use_profile.status.success());
    let apply = Command::new(binary())
        .args(["--log-level", "off", "apply", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--offline", "--no-gitignore", "--agents", "opencode"])
        .output()
        .unwrap();
    assert!(
        apply.status.success(),
        "{}",
        String::from_utf8_lossy(&apply.stderr)
    );
    let destination = project.path().join(".opencode/backend.md");
    assert!(destination.is_symlink());

    std::fs::write(
        &profile_path,
        "schema_version = 2\n\n[agents.opencode.targets.backend]\nsource = \"../skills/demo/backend.md\"\ndestination = \"../../.opencode/backend.md\"\ntype = \"symlink\"\n",
    )
    .unwrap();
    let revert = Command::new(binary())
        .args(["--log-level", "off", "revert", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--agents", "opencode"])
        .output()
        .unwrap();

    assert!(
        revert.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&revert.stdout),
        String::from_utf8_lossy(&revert.stderr)
    );
    assert!(
        String::from_utf8_lossy(&revert.stdout).contains("using base config and ownership ledger")
    );
    assert!(!destination.is_symlink());
    assert!(!destination.exists());
}

#[cfg(unix)]
#[test]
fn revert_retires_ledger_record_when_destination_parent_is_missing() {
    let project = project();
    let data_root = TempDir::new().unwrap();
    let source = project.path().join(".agents/skills/demo/backend.md");
    std::fs::write(&source, "backend profile content\n").unwrap();
    let profiles_dir = project.path().join(".agents/profiles");
    std::fs::create_dir_all(&profiles_dir).unwrap();
    std::fs::write(
        profiles_dir.join("backend.toml"),
        r#"
schema_version = 1

[agents.opencode.targets.backend]
source = "../skills/demo/backend.md"
destination = "../../.opencode/backend.md"
type = "symlink"
"#,
    )
    .unwrap();
    let select = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "backend"])
        .output()
        .unwrap();
    assert!(select.status.success());
    let apply = Command::new(binary())
        .args(["--log-level", "off", "apply", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--offline", "--no-gitignore", "--agents", "opencode"])
        .output()
        .unwrap();
    assert!(apply.status.success());
    std::fs::remove_dir_all(project.path().join(".opencode")).unwrap();

    let revert = Command::new(binary())
        .args(["--log-level", "off", "revert", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--agents", "opencode"])
        .output()
        .unwrap();
    assert!(
        revert.status.success(),
        "{}",
        String::from_utf8_lossy(&revert.stderr)
    );
}

#[cfg(unix)]
#[test]
fn apply_clean_recovers_ownership_when_active_profile_is_invalid_without_applying_base() {
    let project = project();
    let data_root = TempDir::new().unwrap();
    let source = project.path().join(".agents/skills/demo/backend.md");
    std::fs::write(&source, "backend profile content\n").unwrap();
    let profile_path = project.path().join(".agents/profiles/backend.toml");
    std::fs::create_dir_all(profile_path.parent().unwrap()).unwrap();
    std::fs::write(
        &profile_path,
        r#"
schema_version = 1

[agents.opencode.targets.backend]
source = "../skills/demo/backend.md"
destination = "../../.opencode/backend.md"
type = "symlink"
"#,
    )
    .unwrap();
    let selection = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "backend"])
        .output()
        .unwrap();
    assert!(selection.status.success());
    let apply = Command::new(binary())
        .args(["--log-level", "off", "apply", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--offline", "--no-gitignore", "--agents", "opencode"])
        .output()
        .unwrap();
    assert!(apply.status.success());
    let destination = project.path().join(".opencode/backend.md");
    assert!(destination.is_symlink());
    std::fs::write(
        &profile_path,
        "schema_version = 2\n\n[agents.opencode.targets.backend]\nsource = \"../skills/demo/backend.md\"\ndestination = \"../../.opencode/backend.md\"\ntype = \"symlink\"\n",
    )
    .unwrap();

    let cleanup = Command::new(binary())
        .args(["--log-level", "off", "apply", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args([
            "--offline",
            "--no-gitignore",
            "--agents",
            "opencode",
            "--clean",
        ])
        .output()
        .unwrap();

    assert!(!cleanup.status.success());
    assert!(
        String::from_utf8_lossy(&cleanup.stdout)
            .contains("Configuration resolution failed; using base config and ownership ledger"),
        "{}",
        String::from_utf8_lossy(&cleanup.stdout)
    );
    assert!(!destination.is_symlink());
    assert!(!project.path().join("AGENTS.md").exists());
}

#[cfg(unix)]
#[test]
fn clean_removes_destinations_from_a_previously_active_profile() {
    let project = project();
    let data_root = TempDir::new().unwrap();
    let source = project.path().join(".agents/skills/demo/backend.md");
    std::fs::write(&source, "backend profile content\n").unwrap();
    let profiles_dir = project.path().join(".agents/profiles");
    std::fs::create_dir_all(&profiles_dir).unwrap();
    std::fs::write(
        profiles_dir.join("backend.toml"),
        r#"
schema_version = 1

[agents.opencode.targets.backend]
source = "../skills/demo/backend.md"
destination = "../../.opencode/backend.md"
type = "symlink"

[agents.opencode.targets.backend-user]
source = "../skills/demo/backend.md"
destination = "../../.opencode/backend-user.md"
type = "symlink"
"#,
    )
    .unwrap();
    let use_profile = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "backend"])
        .output()
        .unwrap();
    assert!(use_profile.status.success());
    let apply = Command::new(binary())
        .args(["--log-level", "off", "apply", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--offline", "--no-gitignore", "--agents", "opencode"])
        .output()
        .unwrap();
    assert!(
        apply.status.success(),
        "{}",
        String::from_utf8_lossy(&apply.stderr)
    );

    let destination = project.path().join(".opencode/backend.md");
    let user_destination = project.path().join(".opencode/backend-user.md");
    let user_target = project.path().join(".agents/skills/demo/SKILL.md");
    assert!(destination.is_symlink());
    assert!(user_destination.is_symlink());
    std::fs::remove_file(&user_destination).unwrap();
    std::os::unix::fs::symlink(&user_target, &user_destination).unwrap();
    let clear_profile = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "--clear"])
        .output()
        .unwrap();
    assert!(clear_profile.status.success());

    let clean = Command::new(binary())
        .args(["--log-level", "off", "clean", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .output()
        .unwrap();
    assert!(
        clean.status.success(),
        "{}",
        String::from_utf8_lossy(&clean.stderr)
    );
    assert!(
        String::from_utf8_lossy(&clean.stdout).contains("Errors: 0"),
        "{}",
        String::from_utf8_lossy(&clean.stdout)
    );
    assert!(!destination.is_symlink());
    assert!(!destination.exists());
    assert!(user_destination.is_symlink());
    assert_eq!(std::fs::read_link(user_destination).unwrap(), user_target);
}

#[cfg(unix)]
#[test]
fn apply_clean_removes_old_profile_destinations_before_applying_new_selection() {
    let project = project();
    let data_root = TempDir::new().unwrap();
    let profiles_dir = project.path().join(".agents/profiles");
    std::fs::create_dir_all(&profiles_dir).unwrap();
    std::fs::write(
        profiles_dir.join("backend.toml"),
        r#"
schema_version = 1

[agents.opencode.targets.backend]
source = "../skills/demo/SKILL.md"
destination = "../../.opencode/backend.md"
type = "symlink"
"#,
    )
    .unwrap();
    std::fs::write(
        profiles_dir.join("frontend.toml"),
        r#"
schema_version = 1

[agents.opencode.targets.frontend]
source = "../commands/review.md"
destination = "../../.opencode/frontend.md"
type = "symlink"
"#,
    )
    .unwrap();

    for (profile, clean) in [("backend", false), ("frontend", true)] {
        let selection = Command::new(binary())
            .args(["profile", "--project-root"])
            .arg(project.path())
            .env("AGENTSYNC_DATA_DIR", data_root.path())
            .args(["use", profile])
            .output()
            .unwrap();
        assert!(selection.status.success());
        let mut command = Command::new(binary());
        command
            .args(["--log-level", "off", "apply", "--path"])
            .arg(project.path())
            .env("AGENTSYNC_DATA_DIR", data_root.path())
            .args(["--offline", "--no-gitignore", "--agents", "opencode"]);
        if clean {
            command.arg("--clean");
        }
        let apply = command.output().unwrap();
        assert!(
            apply.status.success(),
            "{}",
            String::from_utf8_lossy(&apply.stderr)
        );
    }

    assert!(!project.path().join(".opencode/backend.md").is_symlink());
    assert!(project.path().join(".opencode/frontend.md").is_symlink());
}

#[cfg(unix)]
#[test]
fn revert_uses_ownership_ledger_when_nested_glob_source_is_missing() {
    let project = project();
    let data_root = TempDir::new().unwrap();
    let docs = project.path().join(".agents/docs/guides");
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::write(docs.join("guide.md"), "nested profile content\n").unwrap();
    let profiles_dir = project.path().join(".agents/profiles");
    std::fs::create_dir_all(&profiles_dir).unwrap();
    std::fs::write(
        profiles_dir.join("docs.toml"),
        r#"
schema_version = 1

[agents.opencode.targets.generated]
source = "../docs"
destination = "../../.opencode/generated/{relative_path}/{file_name}"
pattern = "**/*.md"
type = "nested-glob"
"#,
    )
    .unwrap();
    let selection = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "docs"])
        .output()
        .unwrap();
    assert!(selection.status.success());
    let apply = Command::new(binary())
        .args(["--log-level", "off", "apply", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--offline", "--no-gitignore", "--agents", "opencode"])
        .output()
        .unwrap();
    assert!(
        apply.status.success(),
        "{}",
        String::from_utf8_lossy(&apply.stderr)
    );

    let destination = project.path().join(".opencode/generated/guides/guide.md");
    assert!(destination.is_symlink());
    std::fs::remove_dir_all(project.path().join(".agents/docs")).unwrap();
    let revert = Command::new(binary())
        .args(["--log-level", "off", "revert", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--agents", "opencode"])
        .output()
        .unwrap();
    assert!(
        revert.status.success(),
        "{}",
        String::from_utf8_lossy(&revert.stderr)
    );
    assert!(!destination.is_symlink());
    assert!(!destination.exists());
}

#[cfg(unix)]
#[test]
fn revert_preserves_user_repointed_profile_destination() {
    let project = project();
    let data_root = TempDir::new().unwrap();
    let source = project.path().join(".agents/skills/demo/backend.md");
    std::fs::write(&source, "backend profile content\n").unwrap();
    let user_target = project.path().join(".agents/skills/demo/SKILL.md");
    let profiles_dir = project.path().join(".agents/profiles");
    std::fs::create_dir_all(&profiles_dir).unwrap();
    std::fs::write(
        profiles_dir.join("backend.toml"),
        r#"
schema_version = 1

[agents.opencode.targets.backend]
source = "../skills/demo/backend.md"
destination = "../../.opencode/backend.md"
type = "symlink"
"#,
    )
    .unwrap();
    let use_profile = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "backend"])
        .output()
        .unwrap();
    assert!(use_profile.status.success());
    let apply = Command::new(binary())
        .args(["--log-level", "off", "apply", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--offline", "--no-gitignore", "--agents", "opencode"])
        .output()
        .unwrap();
    assert!(
        apply.status.success(),
        "{}",
        String::from_utf8_lossy(&apply.stderr)
    );

    let destination = project.path().join(".opencode/backend.md");
    assert!(destination.is_symlink());
    std::fs::remove_file(&destination).unwrap();
    std::os::unix::fs::symlink(&user_target, &destination).unwrap();
    let clear_profile = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "--clear"])
        .output()
        .unwrap();
    assert!(clear_profile.status.success());

    let revert = Command::new(binary())
        .args(["--log-level", "off", "revert", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--agents", "opencode"])
        .output()
        .unwrap();
    assert!(
        revert.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&revert.stdout),
        String::from_utf8_lossy(&revert.stderr)
    );
    assert!(destination.is_symlink());
    assert_eq!(std::fs::read_link(destination).unwrap(), user_target);
}

#[cfg(unix)]
#[test]
fn revert_agent_filter_does_not_consume_another_agents_ledger_entry() {
    let project = project();
    let data_root = TempDir::new().unwrap();
    let profiles_dir = project.path().join(".agents/profiles");
    std::fs::create_dir_all(&profiles_dir).unwrap();
    for (profile, agent) in [("opencode-profile", "opencode"), ("codex-profile", "codex")] {
        std::fs::write(
            profiles_dir.join(format!("{profile}.toml")),
            format!(
                "schema_version = 1\n\n[agents.{agent}.targets.backend]\nsource = \"../skills/demo/SKILL.md\"\ndestination = \"../../.opencode/backend.md\"\ntype = \"symlink\"\n"
            ),
        )
        .unwrap();
    }
    let use_opencode = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "opencode-profile"])
        .output()
        .unwrap();
    assert!(use_opencode.status.success());
    let apply = Command::new(binary())
        .args(["--log-level", "off", "apply", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--offline", "--no-gitignore", "--agents", "opencode"])
        .output()
        .unwrap();
    assert!(
        apply.status.success(),
        "{}",
        String::from_utf8_lossy(&apply.stderr)
    );

    let destination = project.path().join(".opencode/backend.md");
    let original_target = std::fs::read_link(&destination).unwrap();
    let use_codex = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "codex-profile"])
        .output()
        .unwrap();
    assert!(use_codex.status.success());

    let revert = Command::new(binary())
        .args(["--log-level", "off", "revert", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--agents", "codex"])
        .output()
        .unwrap();
    assert!(
        revert.status.success(),
        "{}",
        String::from_utf8_lossy(&revert.stderr)
    );
    assert!(destination.is_symlink());
    assert_eq!(std::fs::read_link(destination).unwrap(), original_target);
}

#[cfg(unix)]
#[test]
fn shared_destination_stays_until_all_agent_owners_revert() {
    let project = project();
    let data_root = TempDir::new().unwrap();
    let profiles_dir = project.path().join(".agents/profiles");
    std::fs::create_dir_all(&profiles_dir).unwrap();
    std::fs::write(
        profiles_dir.join("shared.toml"),
        r#"
schema_version = 1

[agents.codex.targets.shared]
source = "../skills/demo/SKILL.md"
destination = "../../shared.md"
type = "symlink"

[agents.opencode.targets.shared]
source = "../skills/demo/SKILL.md"
destination = "../../shared.md"
type = "symlink"
"#,
    )
    .unwrap();
    let selection = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "shared"])
        .output()
        .unwrap();
    assert!(selection.status.success());
    let apply = Command::new(binary())
        .args(["--log-level", "off", "apply", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--offline", "--no-gitignore"])
        .output()
        .unwrap();
    assert!(
        apply.status.success(),
        "{}",
        String::from_utf8_lossy(&apply.stderr)
    );
    let destination = project.path().join("shared.md");
    assert!(destination.is_symlink());

    for agent in ["opencode", "codex"] {
        let revert = Command::new(binary())
            .args(["--log-level", "off", "revert", "--path"])
            .arg(project.path())
            .env("AGENTSYNC_DATA_DIR", data_root.path())
            .args(["--agents", agent])
            .output()
            .unwrap();
        assert!(
            revert.status.success(),
            "{}",
            String::from_utf8_lossy(&revert.stderr)
        );
        if agent == "opencode" {
            assert!(destination.is_symlink());
        }
    }
    assert!(!destination.is_symlink());
    assert!(!destination.exists());
}

#[cfg(unix)]
#[test]
fn revert_preserves_backup_replaced_after_apply() {
    let project = project();
    let data_root = TempDir::new().unwrap();
    let destination = project.path().join("AGENTS.md");
    let backup = project.path().join("AGENTS.md.bak");
    std::fs::write(&destination, "original user content\n").unwrap();

    let apply = Command::new(binary())
        .args(["--log-level", "off", "apply", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--offline", "--no-gitignore", "--agents", "opencode"])
        .output()
        .unwrap();
    assert!(
        apply.status.success(),
        "{}",
        String::from_utf8_lossy(&apply.stderr)
    );
    assert!(destination.is_symlink());
    assert_eq!(
        std::fs::read_to_string(&backup).unwrap(),
        "original user content\n"
    );

    std::fs::remove_file(&backup).unwrap();
    std::fs::write(&backup, "UNOWNED_BACKUP_CANARY\n").unwrap();
    let revert = Command::new(binary())
        .args(["--log-level", "off", "revert", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--agents", "opencode"])
        .output()
        .unwrap();

    assert!(
        revert.status.success(),
        "{}",
        String::from_utf8_lossy(&revert.stderr)
    );
    assert!(!destination.is_symlink());
    assert!(!destination.exists());
    assert_eq!(
        std::fs::read_to_string(&backup).unwrap(),
        "UNOWNED_BACKUP_CANARY\n"
    );
}

#[cfg(unix)]
#[test]
fn apply_refuses_to_overwrite_an_unowned_backup() {
    let project = project();
    let data_root = TempDir::new().unwrap();
    let destination = project.path().join("AGENTS.md");
    let backup = project.path().join("AGENTS.md.bak");
    std::fs::write(&destination, "original user content\n").unwrap();
    std::fs::write(&backup, "UNOWNED_BACKUP_CANARY\n").unwrap();

    let apply = Command::new(binary())
        .args(["--log-level", "off", "apply", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--offline", "--no-gitignore", "--agents", "opencode"])
        .output()
        .unwrap();

    assert!(!apply.status.success());
    assert!(!destination.is_symlink());
    assert_eq!(
        std::fs::read_to_string(destination).unwrap(),
        "original user content\n"
    );
    assert_eq!(
        std::fs::read_to_string(backup).unwrap(),
        "UNOWNED_BACKUP_CANARY\n"
    );
}

#[cfg(unix)]
#[test]
fn apply_adopts_an_existing_correct_symlink_and_its_legacy_backup() {
    let project = project();
    let data_root = TempDir::new().unwrap();
    let profiles_dir = project.path().join(".agents/profiles");
    std::fs::create_dir_all(&profiles_dir).unwrap();
    std::fs::write(
        profiles_dir.join("backend.toml"),
        r#"
schema_version = 1

[agents.opencode.targets.backend]
source = "../skills/demo/SKILL.md"
destination = "../../.opencode/backend.md"
type = "symlink"
"#,
    )
    .unwrap();
    let destination = project.path().join(".opencode/backend.md");
    let backup = project.path().join(".opencode/backend.md.bak");
    std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink("../.agents/skills/demo/SKILL.md", &destination).unwrap();
    std::fs::write(&backup, "legacy original content\n").unwrap();

    let selection = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "backend"])
        .output()
        .unwrap();
    assert!(selection.status.success());
    let apply = Command::new(binary())
        .args(["--log-level", "off", "apply", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--offline", "--no-gitignore", "--agents", "opencode"])
        .output()
        .unwrap();
    assert!(
        apply.status.success(),
        "{}",
        String::from_utf8_lossy(&apply.stderr)
    );
    assert!(destination.is_symlink());
    assert_eq!(
        std::fs::read_to_string(&backup).unwrap(),
        "legacy original content\n"
    );

    let revert = Command::new(binary())
        .args(["--log-level", "off", "revert", "--path"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["--agents", "opencode"])
        .output()
        .unwrap();

    assert!(
        revert.status.success(),
        "{}",
        String::from_utf8_lossy(&revert.stderr)
    );
    assert!(!destination.is_symlink());
    assert_eq!(
        std::fs::read_to_string(&destination).unwrap(),
        "legacy original content\n"
    );
    assert!(!backup.exists());
}

#[test]
fn profile_use_persists_active_profiles_and_preserves_other_configuration() {
    let project = project();
    let data_root = TempDir::new().unwrap();
    let profiles_dir = project.path().join(".agents/profiles");
    std::fs::create_dir_all(&profiles_dir).unwrap();
    std::fs::write(
        profiles_dir.join("backend.toml"),
        "schema_version = 1\ndescription = \"Backend profile\"\n",
    )
    .unwrap();
    std::fs::write(
        profiles_dir.join("frontend.toml"),
        "schema_version = 1\ndescription = \"Frontend profile\"\n",
    )
    .unwrap();
    let config_path = project.path().join(".agents/agentsync.toml");
    let before = std::fs::read_to_string(&config_path).unwrap();

    let output = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "backend", "frontend"])
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let after = std::fs::read_to_string(&config_path).unwrap();
    let parsed: toml::Value = toml::from_str(&after).unwrap();
    let active = parsed["profiles"]["active"].as_array().unwrap();
    assert_eq!(
        active
            .iter()
            .map(toml::Value::as_str)
            .collect::<Option<Vec<_>>>(),
        Some(vec!["backend", "frontend"])
    );
    assert_eq!(
        parsed["mcp_servers"]["fixture"]["env"]["API_TOKEN"].as_str(),
        Some("CANARY_ENV_SECRET")
    );
    assert!(after.contains("CANARY_ARG_SECRET"));
    assert!(before.contains("CANARY_ENV_SECRET"));

    let cleared = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "--clear"])
        .output()
        .unwrap();
    assert!(cleared.status.success());
    let cleared_config = std::fs::read_to_string(&config_path).unwrap();
    let parsed_cleared: toml::Value = toml::from_str(&cleared_config).unwrap();
    assert!(parsed_cleared.get("profiles").is_none());
    assert!(cleared_config.contains("CANARY_ENV_SECRET"));
}

#[test]
fn profile_use_rejects_missing_profile_without_changing_config() {
    let project = project();
    let data_root = TempDir::new().unwrap();
    let config_path = project.path().join(".agents/agentsync.toml");
    let before = std::fs::read(&config_path).unwrap();

    let output = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "missing-profile"])
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert_eq!(before, std::fs::read(&config_path).unwrap());
}

#[test]
fn profile_validate_rejects_paths_outside_project_root() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let before = std::fs::read(&config_path).unwrap();
    let profiles_dir = project.path().join(".agents/profiles");
    std::fs::create_dir_all(&profiles_dir).unwrap();
    std::fs::write(
        profiles_dir.join("escape.toml"),
        r#"
schema_version = 1

[agents.opencode.targets.escape]
source = "../../../outside.md"
destination = "../../.opencode/escape.md"
type = "symlink"
"#,
    )
    .unwrap();

    let output = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .args(["validate", "escape"])
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert_eq!(before, std::fs::read(&config_path).unwrap());
}

#[test]
fn profile_use_updates_and_clears_inline_profiles_table_without_losing_other_keys() {
    let project = project();
    let data_root = TempDir::new().unwrap();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = format!(
        "profiles = {{ active = [\"backend\"], note = \"keep-me\" }}\n{}",
        std::fs::read_to_string(&config_path).unwrap()
    );
    std::fs::write(&config_path, config).unwrap();
    let profiles_dir = project.path().join(".agents/profiles");
    std::fs::create_dir_all(&profiles_dir).unwrap();
    for name in ["backend", "frontend"] {
        std::fs::write(
            profiles_dir.join(format!("{name}.toml")),
            format!("schema_version = 1\ndescription = \"{name}\"\n"),
        )
        .unwrap();
    }

    let select = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "frontend"])
        .output()
        .unwrap();
    assert!(select.status.success());
    let selected: toml::Value =
        toml::from_str(&std::fs::read_to_string(&config_path).unwrap()).unwrap();
    assert_eq!(selected["profiles"]["note"].as_str(), Some("keep-me"));
    assert_eq!(selected["profiles"]["active"][0].as_str(), Some("frontend"));

    let clear = Command::new(binary())
        .args(["profile", "--project-root"])
        .arg(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .args(["use", "--clear"])
        .output()
        .unwrap();
    assert!(clear.status.success());
    let cleared: toml::Value =
        toml::from_str(&std::fs::read_to_string(&config_path).unwrap()).unwrap();
    assert_eq!(cleared["profiles"]["note"].as_str(), Some("keep-me"));
    assert!(cleared["profiles"].get("active").is_none());
}

#[test]
fn inspect_classifies_custom_agents_separately_from_instructions() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let mut config = std::fs::read_to_string(&config_path).unwrap();
    config.push_str(
        r#"
[agents.opencode.targets.agents]
source = "agents"
destination = ".opencode/agents"
type = "symlink-contents"

[agents.opencode.targets.agent]
source = "AGENTS.md"
destination = ".opencode/AGENTS.md"
type = "symlink"
"#,
    );
    std::fs::write(config_path, config).unwrap();

    let output = inspect(&project, "opencode", false);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let items = value["items"].as_array().unwrap();
    let instructions = items
        .iter()
        .find(|item| item["target"] == "instructions")
        .unwrap();
    let agents = items
        .iter()
        .find(|item| item["target"] == "agents")
        .unwrap();
    let root_agents = items.iter().find(|item| item["target"] == "agent").unwrap();

    assert_eq!(instructions["kind"], "instructions");
    assert_eq!(agents["kind"], "other");
    assert_eq!(root_agents["kind"], "instructions");
}

fn inspect_plugin_project() -> TempDir {
    inspect_plugin_project_with(|_| {})
}

fn inspect_plugin_project_with(configure: impl FnOnce(&std::path::Path)) -> TempDir {
    let project = project();
    let fixture =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/plugin-marketplace");
    copy_tree(&fixture, &project.path().join("marketplace"));
    let config_path = project.path().join(".agents/agentsync.toml");
    let mut config = std::fs::read_to_string(&config_path).unwrap();
    config.push_str(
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
    );
    std::fs::write(config_path, config).unwrap();
    configure(project.path());
    let add = Command::new(binary())
        .args(["plugin", "--project-root"])
        .arg(project.path())
        .args(["add", "internal/engineering"])
        .output()
        .unwrap();
    assert!(
        add.status.success(),
        "plugin add failed: {}",
        String::from_utf8_lossy(&add.stderr)
    );
    project
}

fn inspect_git_plugin_project() -> (TempDir, std::path::PathBuf) {
    let project = inspect_plugin_project();
    let lock_path = project.path().join(".agents/plugins.lock.toml");
    let mut lock = agentsync::plugins::PluginLock::load(&lock_path).unwrap();
    let location = "https://example.invalid/marketplace.git";
    let revision = "0123456789abcdef0123456789abcdef01234567";
    for plugin in lock.plugins.values_mut() {
        plugin.source.kind = agentsync::plugins::LockedSourceKind::Git;
        plugin.source.location = location.into();
        plugin.source.revision = revision.into();
        plugin.provenance.resolved_revision = revision.into();
    }
    lock.save_atomic(&lock_path).unwrap();
    let digest = Sha256::digest(location.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let snapshot = project
        .path()
        .join(".agents/.agentsync-plugin-sources")
        .join(format!("{}-{revision}", &digest[..16]));
    (project, snapshot)
}

fn copy_tree(source: &std::path::Path, target: &std::path::Path) {
    std::fs::create_dir_all(target).unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let source_path = entry.path();
        let target_path = target.join(entry.file_name());
        if source_path.is_dir() {
            copy_tree(&source_path, &target_path);
        } else {
            std::fs::create_dir_all(target_path.parent().unwrap()).unwrap();
            std::fs::copy(source_path, target_path).unwrap();
        }
    }
}

fn inspect(project: &TempDir, agent: &str, strict: bool) -> std::process::Output {
    inspect_with_data_dir(project, agent, strict, None)
}

fn inspect_with_data_dir(
    project: &TempDir,
    agent: &str,
    strict: bool,
    data_dir: Option<&std::path::Path>,
) -> std::process::Output {
    let mut command = Command::new(binary());
    command.args([
        "inspect",
        "--agent",
        if agent == "human" { "opencode" } else { agent },
        "--project-root",
    ]);
    command.arg(project.path());
    if let Some(data_dir) = data_dir {
        command.env("AGENTSYNC_DATA_DIR", data_dir);
    }
    if agent != "human" {
        command.arg("--json");
    }
    if strict {
        command.arg("--strict");
    }
    command.output().unwrap()
}

#[test]
fn inspect_projects_approved_plugin_mcp_and_reports_pending_plugin_mcp() {
    let project = inspect_plugin_project();

    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path).unwrap().replace(
        "allowed_mcp = [\"plugin/internal/engineering/safe-fixture\"]",
        "allowed_mcp = []",
    );
    std::fs::write(config_path, config).unwrap();

    let output = inspect(&project, "opencode", false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let servers = value["mcp"]["servers"].as_array().unwrap();
    let plugin_server = servers
        .iter()
        .find(|server| server["name"] == "plugin/internal/engineering/safe-fixture")
        .unwrap();
    assert_eq!(plugin_server["origin"], "plugin");
    assert_eq!(plugin_server["state"], "configured");
    assert_eq!(plugin_server["included"], false);
    assert!(
        value["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| {
                diagnostic["code"] == "pending-plugin-approval"
                    && diagnostic["severity"] == "warning"
            })
    );

    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path).unwrap().replace(
        "allowed_mcp = []",
        "allowed_mcp = [\"plugin/internal/engineering/safe-fixture\"]",
    );
    std::fs::write(config_path, config).unwrap();
    let output = inspect(&project, "opencode", false);
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let plugin_server = value["mcp"]["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|server| server["name"] == "plugin/internal/engineering/safe-fixture")
        .unwrap();
    assert_eq!(plugin_server["state"], "projected");
    assert_eq!(plugin_server["included"], true);
}

#[test]
fn inspect_reports_plugin_mcp_collision_with_explicit_server() {
    let project = inspect_plugin_project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let mut config = std::fs::read_to_string(&config_path).unwrap();
    config.push_str(
        r#"
[mcp_servers."plugin/internal/engineering/safe-fixture"]
command = "/bin/true"
"#,
    );
    std::fs::write(&config_path, &config).unwrap();

    let output = inspect(&project, "opencode", false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let plugin_server = value["mcp"]["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|server| {
            server["name"] == "plugin/internal/engineering/safe-fixture"
                && server["origin"] == "plugin"
        })
        .unwrap();
    assert_eq!(plugin_server["included"], false);
    assert_eq!(plugin_server["state"], "conflicted");
    assert!(
        value["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| {
                diagnostic["code"] == "mcp-name-collision" && diagnostic["severity"] == "error"
            })
    );

    let config = config.replace(
        "allowed_mcp = [\"plugin/internal/engineering/safe-fixture\"]",
        "allowed_mcp = []",
    );
    std::fs::write(config_path, config).unwrap();
    let output = inspect(&project, "opencode", false);
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let plugin_server = value["mcp"]["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|server| server["origin"] == "plugin")
        .unwrap();
    assert_eq!(plugin_server["included"], false);
    assert_eq!(plugin_server["state"], "conflicted");
}

#[test]
fn inspect_compares_plugins_with_agent_only_declarations() {
    let project = inspect_plugin_project();
    let path = project.path().join(".agents/agentsync.toml");
    let base = std::fs::read_to_string(&path).unwrap();
    let name = "plugin/internal/engineering/safe-fixture";
    for (command, conflict) in [("/bin/false", false), ("/bin/true", true)] {
        std::fs::write(
            &path,
            format!(
                r#"{base}
[agents.opencode.mcp_servers."{name}"]
command = "{command}"
args = ["--fixture"]
env = {{ FIXTURE = "true" }}
"#
            ),
        )
        .unwrap();
        let out = inspect(&project, "opencode", false);
        assert!(out.status.success());
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        let included = report["mcp"]["servers"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["name"] == name && s["included"] == true)
            .count();
        assert_eq!(included, 1);
        assert_eq!(
            report["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["code"] == "mcp-name-collision"),
            conflict
        );
    }
}

#[test]
fn inspect_deduplicates_identical_explicit_and_plugin_mcp_declarations() {
    let project = inspect_plugin_project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let mut config = std::fs::read_to_string(&config_path).unwrap();
    config.push_str(
        r#"
[mcp_servers."plugin/internal/engineering/safe-fixture"]
command = "/bin/false"
args = ["--fixture"]

[mcp_servers."plugin/internal/engineering/safe-fixture".env]
FIXTURE = "true"
"#,
    );
    std::fs::write(&config_path, config).unwrap();

    let output = inspect(&project, "opencode", false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let servers = value["mcp"]["servers"].as_array().unwrap();
    let matching = servers
        .iter()
        .filter(|server| server["name"] == "plugin/internal/engineering/safe-fixture")
        .collect::<Vec<_>>();

    assert_eq!(matching.len(), 1);
    assert_eq!(matching[0]["origin"], "config");
    assert_eq!(matching[0]["included"], true);
    assert!(
        !value["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| { diagnostic["code"] == "mcp-name-collision" })
    );
}

#[test]
fn inspect_reports_plugin_error_when_lockfile_is_missing() {
    let project = inspect_plugin_project();
    std::fs::remove_file(project.path().join(".agents/plugins.lock.toml")).unwrap();

    let output = inspect(&project, "opencode", false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        value["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| {
                diagnostic["code"] == "unsupported-plugin-component"
                    && diagnostic["severity"] == "warning"
            })
    );
}

#[test]
fn inspect_reports_missing_plugin_snapshot_from_git_lock_entry() {
    let (project, snapshot) = inspect_git_plugin_project();
    assert!(!snapshot.exists());

    let output = inspect(&project, "opencode", false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        value["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| {
                diagnostic["code"] == "missing-plugin-snapshot"
                    && diagnostic["severity"] == "warning"
            }),
        "diagnostics: {}",
        value["diagnostics"]
    );
}

#[test]
fn inspect_classifies_plugin_failures_by_the_actual_error() {
    let (project, snapshot) = inspect_git_plugin_project();
    let fixture = project.path().join("marketplace");
    copy_tree(&fixture, &snapshot);
    let before = std::fs::read(project.path().join(".agents/plugins.lock.toml")).unwrap();
    let manifest = snapshot.join(".agents/plugins/marketplace.json");
    assert!(manifest.is_file());
    std::fs::write(&manifest, "invalid json").unwrap();

    let output = inspect(&project, "opencode", false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let diagnostics = value["diagnostics"].as_array().unwrap();
    assert!(
        diagnostics
            .iter()
            .any(|d| d["code"] == "unsupported-plugin-component")
    );
    assert!(
        !diagnostics
            .iter()
            .any(|d| d["code"] == "missing-plugin-snapshot")
    );
    assert_eq!(std::fs::read(manifest).unwrap(), b"invalid json");
    assert_eq!(
        std::fs::read(project.path().join(".agents/plugins.lock.toml")).unwrap(),
        before
    );
    assert!(!project.path().join(".agents/plugins").exists());
}

#[test]
fn inspect_reports_stale_approvals_before_missing_git_snapshot() {
    let (project, snapshot) = inspect_git_plugin_project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path).unwrap().replace(
        "plugin/internal/engineering/safe-fixture",
        "plugin/internal/engineering/unknown",
    );
    std::fs::write(config_path, config).unwrap();
    let output = inspect(&project, "opencode", false);
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let diagnostics = value["diagnostics"].as_array().unwrap();
    assert!(
        diagnostics
            .iter()
            .any(|d| d["code"] == "unsupported-plugin-component")
    );
    assert!(
        !diagnostics
            .iter()
            .any(|d| d["code"] == "missing-plugin-snapshot")
    );
    assert!(!snapshot.exists());
}

#[test]
fn inspect_reports_invalid_plugin_lock_path_without_aborting() {
    let project = inspect_plugin_project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path).unwrap().replace(
        "lockfile = \"plugins.lock.toml\"",
        "lockfile = \"../plugins.lock.toml\"",
    );
    std::fs::write(config_path, config).unwrap();
    let output = inspect(&project, "opencode", false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let diagnostic = value["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["code"] == "unsupported-plugin-component")
        .unwrap();
    assert!(diagnostic["path"].is_null());
    assert!(!project.path().join("plugins.lock.toml").exists());
}

#[test]
fn inspect_distinguishes_custom_agents_from_root_instructions() {
    let project = TempDir::new().unwrap();
    let agents_dir = project.path().join(".agents");
    std::fs::create_dir_all(agents_dir.join("agents")).unwrap();
    std::fs::write(agents_dir.join("agents/review.md"), "# Review agent").unwrap();
    std::fs::write(agents_dir.join("AGENTS.md"), "# Instructions").unwrap();
    std::fs::write(
        agents_dir.join("agentsync.toml"),
        agentsync::init::DEFAULT_CONFIG,
    )
    .unwrap();

    for (agent, expected_kind) in [("opencode", "other"), ("root", "instructions")] {
        let output = inspect(&project, agent, false);
        assert!(output.status.success(), "{:?}", output);
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        let target = value["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["target"] == "agents")
            .unwrap();
        assert_eq!(target["kind"], expected_kind);
    }
}

#[test]
fn inspect_json_is_stable_read_only_and_secret_safe() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path)
        .unwrap()
        .replace(
            "--api-key=CANARY_INLINE_SECRET",
            "--api-key=CANARY_INLINE_SECRET\", \"-p\", \"CANARY_ARG_PASSWORD\", \"--endpoint=https://user:CANARY_ARG_URL_USERINFO@example.invalid/mcp?sig=CANARY_ARG_URL_SIGNATURE\", \"--endpoint\", \"//user:CANARY_PROTOCOL_RELATIVE_ARG_SECRET@example.invalid/mcp",
        )
        .replace(
            "api_key=CANARY_QUERY_KEY_SECRET",
        "api_key=CANARY_QUERY_KEY_SECRET&api%5Fkey=CANARY_ENCODED_QUERY_SECRET&sig=CANARY_AZURE_SIGNATURE&X-Amz-Signature=CANARY_AWS_SIGNATURE&X-Amz%2dSignature=CANARY_ENCODED_AWS_SIGNATURE&X-Goog-Signature=CANARY_GOOGLE_SIGNATURE&Signature=CANARY_CLOUDFRONT_SIGNATURE&key=CANARY_BARE_KEY&mode=read;X-Amz-Signature=CANARY_SEMICOLON_SIGNATURE&mode=read#access_token=CANARY_FRAGMENT_SECRET",
        )
        .replace(
            "[mcp_servers.fixture.env]",
            "[mcp_servers.protocol_relative]\nurl = \"//user:CANARY_SCHEMELESS_USERINFO@example.invalid/mcp/CANARY_PATH_SECRET\"\n[mcp_servers.bare_key]\nurl = \"https://example.invalid/path?key=CANARY_BARE_KEY\"\n[mcp_servers.fixture.env]",
        );
    std::fs::write(config_path, config).unwrap();
    let before = std::fs::read_dir(project.path()).unwrap().count();
    let first = inspect(&project, "opencode", false);
    let second = inspect(&project, "opencode", false);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert_eq!(first.stdout, second.stdout);
    assert!(first.stderr.is_empty());
    let value: Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(value["schema_version"], 4);
    assert!(value["adapter_reports"].as_array().unwrap().is_empty());
    assert_eq!(value["scope"], "agentsync-managed");
    assert!(
        value["scope_notice"]
            .as_str()
            .unwrap()
            .contains("not a claim")
    );
    assert!(
        value["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["kind"] == "instructions")
    );
    assert!(
        value["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["kind"] == "skills")
    );
    assert!(
        value["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["kind"] == "commands")
    );
    let fixture_server = value["mcp"]["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|server| server["name"] == "fixture")
        .unwrap();
    assert_eq!(fixture_server["environment"]["entry_1"], "redacted-literal");
    assert_eq!(fixture_server["environment"]["entry_2"], "literal-redacted");
    assert_eq!(fixture_server["environment"]["entry_3"], "literal-redacted");
    assert_eq!(fixture_server["headers"]["entry_1"], "redacted-literal");
    assert!(
        String::from_utf8_lossy(&first.stdout)
            .find("CANARY_ENV_SECRET")
            .is_none()
    );
    assert!(
        String::from_utf8_lossy(&first.stdout)
            .find("CANARY_ARG_SECRET")
            .is_none()
    );
    assert!(
        String::from_utf8_lossy(&first.stdout)
            .find("CANARY_INLINE_SECRET")
            .is_none()
    );
    assert!(!String::from_utf8_lossy(&first.stdout).contains("${MCP_TOKEN}"));
    assert!(!String::from_utf8_lossy(&first.stdout).contains("CANARY_USERINFO_SECRET"));
    assert!(!String::from_utf8_lossy(&first.stdout).contains("CANARY_URL_SECRET"));
    assert!(!String::from_utf8_lossy(&first.stdout).contains("CANARY_QUERY_KEY_SECRET"));
    assert!(!String::from_utf8_lossy(&first.stdout).contains("CANARY_ENCODED_QUERY_SECRET"));
    for canary in [
        "CANARY_AZURE_SIGNATURE",
        "CANARY_AWS_SIGNATURE",
        "CANARY_ENCODED_AWS_SIGNATURE",
        "CANARY_GOOGLE_SIGNATURE",
        "CANARY_CLOUDFRONT_SIGNATURE",
        "CANARY_BARE_KEY",
        "CANARY_SEMICOLON_SIGNATURE",
        "CANARY_FRAGMENT_SECRET",
        "CANARY_SCHEMELESS_USERINFO",
        "CANARY_PATH_SECRET",
        "CANARY_ARG_URL_USERINFO",
        "CANARY_ARG_URL_SIGNATURE",
        "CANARY_PROTOCOL_RELATIVE_ARG_SECRET",
        "CANARY_ARG_PASSWORD",
        "CANARY_HEADER_SECRET",
        "CANARY_ENV_KEY_VALUE",
        "API_TOKEN",
        "LOG_LEVEL",
        "Authorization",
        "MCP_INSPECT_KEY_IDENTIFIER_CANARY_6d3",
    ] {
        assert!(
            !String::from_utf8_lossy(&first.stdout).contains(canary),
            "URL credential canary leaked: {canary}"
        );
    }
    let url = value["mcp"]["servers"][0]["url"].as_str().unwrap();
    assert!(
        url.contains("example.invalid/<redacted>"),
        "redacted URL: {url}"
    );
    assert_eq!(std::fs::read_dir(project.path()).unwrap().count(), before);
    assert!(!project.path().join("AGENTS.md").exists());
    assert!(!project.path().join(".opencode").exists());
}

#[test]
fn inspect_codex_projects_canonical_sources_and_destinations() {
    let project = project();
    let output = inspect(&project, "codex", false);
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let instructions = value["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["kind"] == "instructions")
        .unwrap();
    assert_eq!(instructions["source"], ".agents/AGENTS.md");
    assert_eq!(instructions["destination"], "AGENTS.md");
    assert_eq!(instructions["sync_mode"], "symlink");
    assert_eq!(value["mcp"]["capability"], "managed");
    assert_eq!(value["mcp"]["servers"][0]["name"], "fixture");
}

#[test]
fn inspect_redacts_environment_references_in_url_authorities() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path).unwrap();
    let config = config.replace(
        "https://user:CANARY_USERINFO_SECRET@example.invalid/path?token=CANARY_URL_SECRET&api_key=CANARY_QUERY_KEY_SECRET",
        "https://${MCP_HOST_REFERENCE_CANARY}/path?mode=read",
    );
    std::fs::write(config_path, config).unwrap();

    let output = inspect(&project, "opencode", false);

    assert!(output.status.success());
    assert!(!String::from_utf8_lossy(&output.stdout).contains("MCP_HOST_REFERENCE_CANARY"));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("MCP_HOST_REFERENCE_CANARY"));
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        report["mcp"]["servers"][0]["url"],
        "https://<redacted>/<redacted>?mode=read"
    );
}

#[test]
fn inspect_module_map_projects_each_mapping_as_child() {
    let project = TempDir::new().unwrap();
    let data_root = TempDir::new().unwrap();
    let agents = project.path().join(".agents/source");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(agents.join("first.md"), "first\n").unwrap();
    std::fs::write(agents.join("second.md"), "second\n").unwrap();
    std::fs::write(
        project.path().join(".agents/agentsync.toml"),
        r#"
source_dir = "source"
[agents.codex]
enabled = true
[agents.codex.targets.modules]
source = "placeholder-source"
destination = "placeholder-destination"
type = "module-map"
[[agents.codex.targets.modules.mappings]]
source = "first.md"
destination = "src/one"
[[agents.codex.targets.modules.mappings]]
source = "second.md"
destination = "src/two"
"#,
    )
    .unwrap();
    let apply = Command::new(binary())
        .current_dir(project.path())
        .env("AGENTSYNC_DATA_DIR", data_root.path())
        .arg("apply")
        .arg("--offline")
        .output()
        .unwrap();
    assert!(
        apply.status.success(),
        "{}",
        String::from_utf8_lossy(&apply.stderr)
    );
    let output = inspect(&project, "codex", false);
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let item = value["items"].as_array().unwrap().first().unwrap();
    let children = item["children"].as_array().unwrap();
    assert_eq!(children.len(), 2);
    assert_eq!(children[0]["source"], ".agents/source/first.md");
    assert_eq!(children[0]["destination"], "src/one/AGENTS.md");
    assert_eq!(children[1]["source"], ".agents/source/second.md");
    assert_eq!(children[1]["destination"], "src/two/AGENTS.md");

    std::fs::remove_file(agents.join("first.md")).unwrap();
    std::fs::remove_file(agents.join("second.md")).unwrap();
    let output = inspect(&project, "codex", false);
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let broken_paths = value["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "broken-symlink")
        .map(|d| d["path"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(broken_paths, ["src/one/AGENTS.md", "src/two/AGENTS.md"]);
}

#[test]
fn inspect_human_diagnostics_show_code_severity_target_and_path() {
    let project = project();
    std::fs::remove_file(project.path().join(".agents/AGENTS.md")).unwrap();
    let output = inspect(&project, "human", false);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("MissingSource [Error]"));
    assert!(stdout.contains("target=instructions"));
    assert!(stdout.contains("path=.agents/AGENTS.md"));
}

#[test]
fn inspect_default_is_report_only_and_strict_fails_for_missing_source() {
    let project = project();
    std::fs::remove_file(project.path().join(".agents/AGENTS.md")).unwrap();
    let default = inspect(&project, "codex", false);
    assert!(default.status.success());
    let value: Value = serde_json::from_slice(&default.stdout).unwrap();
    assert!(
        value["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| diagnostic["code"] == "missing-source")
    );
    let strict = inspect(&project, "codex", true);
    assert_eq!(strict.status.code(), Some(1));
}

#[test]
fn inspect_broken_symlink_has_distinct_typed_diagnostic() {
    let project = project();
    #[cfg(unix)]
    {
        let path = project.path().join("AGENTS.md");
        std::os::unix::fs::symlink("missing-source.md", &path).unwrap();
        let output = inspect(&project, "codex", false);
        assert!(output.status.success());
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(
            value["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|diagnostic| diagnostic["code"] == "broken-symlink")
        );
    }
}

#[test]
#[cfg(unix)]
fn inspect_observed_symlink_targets_do_not_expose_absolute_paths() {
    let project = project();
    let link = project.path().join("AGENTS.md");
    let internal_target = project.path().join(".agents/AGENTS.md");
    std::os::unix::fs::symlink(&internal_target, &link).unwrap();

    let output = inspect(&project, "codex", false);
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let instructions = value["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["target"] == "instructions")
        .unwrap();
    assert_eq!(instructions["observed"]["points_to"], ".agents/AGENTS.md");

    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(".agents/../.agents/AGENTS.md", &link).unwrap();
    let output = inspect(&project, "codex", false);
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let instructions = value["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["target"] == "instructions")
        .unwrap();
    assert_eq!(
        instructions["observed"]["points_to"],
        ".agents/../.agents/AGENTS.md"
    );

    std::fs::remove_file(&link).unwrap();
    let outside = TempDir::new().unwrap();
    let external_target = outside.path().join("private-target");
    std::os::unix::fs::symlink(&external_target, &link).unwrap();

    let output = inspect(&project, "codex", false);
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let instructions = value["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["target"] == "instructions")
        .unwrap();
    assert_eq!(instructions["observed"]["points_to"], "<outside-project>");
    assert!(!String::from_utf8_lossy(&output.stdout).contains(outside.path().to_str().unwrap()));

    std::fs::remove_file(&link).unwrap();
    let relative_target = format!(
        "../{}/private-target",
        outside.path().file_name().unwrap().to_string_lossy()
    );
    std::os::unix::fs::symlink(relative_target, &link).unwrap();
    let output = inspect(&project, "codex", false);
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let instructions = value["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["target"] == "instructions")
        .unwrap();
    assert_eq!(instructions["observed"]["points_to"], "<outside-project>");
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains(
            &outside
                .path()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_string()
        )
    );
}

#[test]
fn inspect_masks_configured_paths_that_escape_the_project() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let mut config = std::fs::read_to_string(&config_path).unwrap();
    config.push_str(
        r#"
[agents.codex.targets.escaped]
source = "../../SOURCE_ESCAPE_CANARY"
destination = "../DESTINATION_ESCAPE_CANARY"
type = "symlink"
"#,
    );
    std::fs::write(config_path, config).unwrap();

    let output = inspect(&project, "codex", false);

    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let item = value["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["target"] == "escaped")
        .unwrap();
    assert_eq!(item["source"], "<outside-project>");
    assert_eq!(item["destination"], "<outside-project>");
    let missing_source = value["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|diagnostic| {
            diagnostic["target"] == "escaped" && diagnostic["code"] == "missing-source"
        })
        .unwrap();
    assert_eq!(missing_source["path"], "<outside-project>");
    assert!(!String::from_utf8_lossy(&output.stdout).contains("SOURCE_ESCAPE_CANARY"));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("DESTINATION_ESCAPE_CANARY"));

    let output = Command::new(binary())
        .current_dir(project.path())
        .args([
            "inspect",
            "--agent",
            "codex",
            "--project-root",
            ".",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let item = value["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["target"] == "escaped")
        .unwrap();
    assert_eq!(item["source"], "<outside-project>");
    assert_eq!(item["destination"], "<outside-project>");
    assert!(!String::from_utf8_lossy(&output.stdout).contains("SOURCE_ESCAPE_CANARY"));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("DESTINATION_ESCAPE_CANARY"));

    let relative_root = project.path().file_name().unwrap().to_str().unwrap();
    let output = Command::new(binary())
        .current_dir(project.path().parent().unwrap())
        .args(["inspect", "--agent", "codex", "--project-root"])
        .arg(relative_root)
        .arg("--json")
        .output()
        .unwrap();
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let item = value["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["target"] == "escaped")
        .unwrap();
    assert_eq!(item["source"], "<outside-project>");
    assert_eq!(item["destination"], "<outside-project>");
    assert!(!String::from_utf8_lossy(&output.stdout).contains("SOURCE_ESCAPE_CANARY"));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("DESTINATION_ESCAPE_CANARY"));
}

#[test]
fn inspect_unknown_agent_reports_unknown_managed_scope_without_failure() {
    let project = project();
    let output = inspect(&project, "unconfigured", false);
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["items"], serde_json::json!([]));
    assert!(
        value["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| diagnostic["code"] == "agent-not-configured")
    );
}

#[test]
fn inspect_reports_overwrite_without_claiming_unmanaged_servers_survive() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let mut config = std::fs::read_to_string(&config_path).unwrap();
    config = config.replace(
        "merge_strategy = \"merge\"",
        "merge_strategy = \"overwrite\"",
    );
    std::fs::write(&config_path, config).unwrap();
    std::fs::create_dir_all(project.path().join(".codex")).unwrap();
    std::fs::write(
        project.path().join(".codex/config.toml"),
        "[mcp_servers.local-only]\ncommand = 'local'\n",
    )
    .unwrap();

    let output = inspect(&project, "codex", false);
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["mcp"]["merge_strategy"], "overwrite");
    assert!(
        value["mcp"]["existing_server_names"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn inspect_malformed_existing_mcp_config_falls_back_to_projection() {
    let project = project();
    std::fs::create_dir_all(project.path().join(".codex")).unwrap();
    std::fs::write(
        project.path().join(".codex/config.toml"),
        "mcp_servers = [\n",
    )
    .unwrap();

    let output = inspect(&project, "codex", false);
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["mcp"]["servers"][0]["name"], "fixture");
    assert_eq!(value["mcp"]["servers"][0]["state"], "projected");
    assert!(
        value["mcp"]["existing_server_names"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn inspect_disabled_server_is_configured_and_not_included() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path).unwrap().replace(
        "command = \"fixture-mcp\"",
        "command = \"fixture-mcp\"\ndisabled = true",
    );
    std::fs::write(config_path, config).unwrap();

    let output = inspect(&project, "codex", false);
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let server = &value["mcp"]["servers"][0];
    assert_eq!(server["disabled"], true);
    assert_eq!(server["included"], false);
    assert_eq!(server["state"], "configured");
    assert!(
        value["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| diagnostic["code"] == "disabled-mcp-server")
    );
}

#[test]
fn inspect_disabled_mcp_does_not_claim_servers_are_projected() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path).unwrap().replace(
        "enabled = true\nmerge_strategy",
        "enabled = false\nmerge_strategy",
    );
    std::fs::write(config_path, config).unwrap();

    let output = inspect(&project, "codex", false);
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(value["mcp"]["servers"].as_array().unwrap().is_empty());
    assert!(
        value["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| { diagnostic["code"] == "disabled-mcp-server" })
    );
}

#[test]
fn inspect_redacts_sensitive_assignment_variants() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let config = std::fs::read_to_string(&config_path).unwrap().replace(
        "\"${MCP_TOKEN}\"]",
        "\"--authorization:CANARY_AUTH_SECRET\", \"--client-secret=CANARY_CLIENT_SECRET\", \"${MCP_TOKEN}\"]",
    );
    std::fs::write(config_path, config).unwrap();

    let output = inspect(&project, "codex", false);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("CANARY_AUTH_SECRET"));
    assert!(!stdout.contains("CANARY_CLIENT_SECRET"));
}

#[test]
fn inspect_junie_reports_mcp_config_existence() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let mut config = std::fs::read_to_string(&config_path).unwrap();
    config.push_str("\n[agents.junie]\nenabled = true\n");
    std::fs::write(&config_path, config).unwrap();

    let output = inspect(&project, "junie", false);
    assert!(output.status.success());
    let missing: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(missing["agent"], "junie");
    assert_eq!(missing["mcp"]["destination"], ".junie/mcp/mcp.json");
    assert_eq!(missing["mcp"]["config_exists"], false);

    let mcp_path = project.path().join(".junie/mcp/mcp.json");
    std::fs::create_dir_all(mcp_path.parent().unwrap()).unwrap();
    std::fs::write(
        &mcp_path,
        r#"{"mcpServers":{"local":{"command":"local-server"}}}"#,
    )
    .unwrap();

    let output = inspect(&project, "junie", false);
    assert!(output.status.success());
    let existing: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(existing["mcp"]["config_exists"], true);
    assert_eq!(existing["mcp"]["existing_server_names"][0], "local");
}

#[test]
fn inspect_junie_does_not_report_obsolete_managed_servers_as_unmanaged() {
    let project = project();
    let data_dir = TempDir::new().unwrap();
    let config_path = project.path().join(".agents/agentsync.toml");
    std::fs::write(
        &config_path,
        r#"
source_dir = "."
[mcp]
enabled = true
merge_strategy = "merge"
[mcp_servers.managed-a]
command = "server-a"
[mcp_servers.managed-b]
command = "server-b"
[agents.junie]
enabled = true
"#,
    )
    .unwrap();

    let apply = Command::new(binary())
        .current_dir(project.path())
        .env("AGENTSYNC_NO_UPDATE_CHECK", "1")
        .env("AGENTSYNC_DATA_DIR", data_dir.path())
        .args(["apply", "--no-gitignore"])
        .output()
        .unwrap();
    assert!(
        apply.status.success(),
        "apply failed:\n{}",
        String::from_utf8_lossy(&apply.stderr)
    );

    let mcp_path = project.path().join(".junie/mcp/mcp.json");
    let mut existing: Value = serde_json::from_slice(&std::fs::read(&mcp_path).unwrap()).unwrap();
    existing["mcpServers"]["manual"] = serde_json::json!({"command": "manual-server"});
    std::fs::write(&mcp_path, serde_json::to_vec_pretty(&existing).unwrap()).unwrap();

    std::fs::write(
        &config_path,
        r#"
source_dir = "."
[mcp]
enabled = true
merge_strategy = "merge"
[mcp_servers.managed-b]
command = "server-b"
[agents.junie]
enabled = true
"#,
    )
    .unwrap();

    let output = inspect_with_data_dir(&project, "junie", false, Some(data_dir.path()));
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        value["mcp"]["existing_server_names"],
        serde_json::json!(["manual"])
    );
    assert!(
        value["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .all(|diagnostic| !diagnostic["message"]
                .as_str()
                .unwrap()
                .contains("managed-a"))
    );
}

#[test]
fn inspect_codex_does_not_report_obsolete_managed_servers_as_unmanaged() {
    let project = project();
    let data_dir = TempDir::new().unwrap();
    let config_path = project.path().join(".agents/agentsync.toml");
    std::fs::write(
        &config_path,
        r#"
source_dir = "."
[mcp]
enabled = true
merge_strategy = "merge"
[mcp_servers.managed-a]
command = "server-a"
[mcp_servers.managed-b]
command = "server-b"
[agents.codex]
enabled = true
"#,
    )
    .unwrap();

    let apply = Command::new(binary())
        .current_dir(project.path())
        .env("AGENTSYNC_NO_UPDATE_CHECK", "1")
        .env("AGENTSYNC_DATA_DIR", data_dir.path())
        .args(["apply", "--no-gitignore"])
        .output()
        .unwrap();
    assert!(
        apply.status.success(),
        "apply failed:\n{}",
        String::from_utf8_lossy(&apply.stderr)
    );

    let mcp_path = project.path().join(".codex/config.toml");
    let mut existing = std::fs::read_to_string(&mcp_path).unwrap();
    existing.push_str("\n[mcp_servers.manual]\ncommand = \"manual-server\"\n");
    std::fs::write(&mcp_path, existing).unwrap();

    std::fs::write(
        &config_path,
        r#"
source_dir = "."
[mcp]
enabled = true
merge_strategy = "merge"
[mcp_servers.managed-b]
command = "server-b"
[agents.codex]
enabled = true
"#,
    )
    .unwrap();

    let output = inspect_with_data_dir(&project, "codex", false, Some(data_dir.path()));
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        value["mcp"]["existing_server_names"],
        serde_json::json!(["manual"])
    );
    assert!(
        value["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .all(|diagnostic| !diagnostic["message"]
                .as_str()
                .unwrap()
                .contains("managed-a"))
    );
}

#[test]
fn inspect_junie_reports_mcp_without_agent_configuration() {
    let project = project();
    let mcp_path = project.path().join(".junie/mcp/mcp.json");
    std::fs::create_dir_all(mcp_path.parent().unwrap()).unwrap();
    std::fs::write(
        &mcp_path,
        r#"{"mcpServers":{"local":{"command":"local-server"}}}"#,
    )
    .unwrap();

    let output = inspect(&project, "junie", false);
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["agent"], "junie");
    assert_eq!(value["items"], serde_json::json!([]));
    assert_eq!(value["mcp"]["destination"], ".junie/mcp/mcp.json");
    assert_eq!(value["mcp"]["config_exists"], true);
    assert_eq!(value["mcp"]["existing_server_names"][0], "local");
    assert!(
        value["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .all(|diagnostic| diagnostic["code"] != "agent-not-configured")
    );
}

#[test]
fn inspect_reports_unsupported_mcp_for_configured_non_mcp_agent() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let mut config = std::fs::read_to_string(&config_path).unwrap();
    config.push_str("\n[agents.windsurf]\nenabled = true\n");
    std::fs::write(&config_path, config).unwrap();

    let output = inspect(&project, "windsurf", false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["mcp"]["capability"], "unsupported");
    assert_eq!(value["mcp"]["destination"], Value::Null);
    assert_eq!(value["mcp"]["config_exists"], false);
    assert!(
        value["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| diagnostic["code"] == "unsupported-target")
    );
}

#[test]
fn inspect_sorts_junie_mcp_diagnostics_with_or_without_agent_configuration() {
    let project = project();
    let config_path = project.path().join(".agents/agentsync.toml");
    let mut config = std::fs::read_to_string(&config_path)
        .unwrap()
        .replace("[mcp_servers.fixture]", "[mcp_servers.a-existing]");
    config.push_str(
        r#"
[mcp_servers.b-disabled]
command = "disabled-mcp"
disabled = true
"#,
    );
    std::fs::write(&config_path, config.clone()).unwrap();

    let mcp_path = project.path().join(".junie/mcp/mcp.json");
    std::fs::create_dir_all(mcp_path.parent().unwrap()).unwrap();
    std::fs::write(
        &mcp_path,
        r#"{"mcpServers":{"a-existing":{"command":"old-mcp"}}}"#,
    )
    .unwrap();

    let unconfigured = inspect(&project, "junie", false);
    assert!(unconfigured.status.success());
    let unconfigured: Value = serde_json::from_slice(&unconfigured.stdout).unwrap();
    let unconfigured_diagnostics = unconfigured["diagnostics"].as_array().unwrap();

    config.push_str("\n[agents.junie]\nenabled = true\n");
    std::fs::write(&config_path, config).unwrap();
    let configured = inspect(&project, "junie", false);
    assert!(configured.status.success());
    let configured: Value = serde_json::from_slice(&configured.stdout).unwrap();
    let configured_diagnostics = configured["diagnostics"].as_array().unwrap();

    assert_eq!(
        unconfigured_diagnostics, configured_diagnostics,
        "Junie diagnostics must have the same sorted order before and after its agent block is added"
    );
}

#[test]
fn adr_702_inspect_hides_approved_plugin_header_reference() {
    let project = inspect_plugin_project_with(|root| {
        let path = root.join("marketplace/plugins/engineering/.mcp.json");
        let mut declaration: Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        declaration["mcpServers"]["safe-fixture"]["headers"] =
            serde_json::json!({"Authorization": "Bearer ${ADR_PLUGIN_CANARY}"});
        std::fs::write(path, serde_json::to_vec(&declaration).unwrap()).unwrap();
    });
    let data = TempDir::new().unwrap();
    let expanded = "TEST_PLUGIN_HEADER_VALUE_702";
    for json in [true, false] {
        let mut command = Command::new(binary());
        command
            .current_dir(project.path())
            .env("AGENTSYNC_DATA_DIR", data.path())
            .env("ADR_PLUGIN_CANARY", expanded)
            .args(["inspect", "--agent", "opencode"]);
        if json {
            command.arg("--json");
        }
        let output = command.output().unwrap();
        assert!(output.status.success());
        for stream in [&output.stdout, &output.stderr] {
            let text = String::from_utf8_lossy(stream);
            assert!(!text.contains(expanded));
            assert!(!text.contains("ADR_PLUGIN_CANARY"));
            assert!(!text.contains("Authorization"));
        }
        if json {
            let report: Value = serde_json::from_slice(&output.stdout).unwrap();
            let plugin = report["mcp"]["servers"]
                .as_array()
                .unwrap()
                .iter()
                .find(|server| server["name"] == "plugin/internal/engineering/safe-fixture")
                .unwrap();
            assert_eq!(plugin["included"], true);
            assert_eq!(plugin["headers"].as_object().unwrap().len(), 1);
        }
    }
}

#[test]
fn adr_702_cli_preserves_references_without_expanding_environment_values() {
    let project = project();
    let data = TempDir::new().unwrap();
    let root = project.path();
    let config = root.join(".agents/agentsync.toml");
    let mut source = std::fs::read_to_string(&config).unwrap();
    source.push_str(
        r#"
[mcp_servers.refs]
command = "echo"
[mcp_servers.refs.env]
API_TOKEN = "${ADR_REF_CANARY}"
LEGACY_TOKEN = "$ADR_LEGACY_CANARY"
ESCAPED_TOKEN = "$$${ADR_ESCAPED_CANARY}"
INVALID_TOKEN = "${ADR-INVALID-CANARY}"
"#,
    );
    std::fs::write(&config, &source).unwrap();
    let run = |args: &[&str], value: &str| {
        let output = Command::new(binary())
            .current_dir(root)
            .env("AGENTSYNC_NO_UPDATE_CHECK", "1")
            .env("AGENTSYNC_DATA_DIR", data.path())
            .env("ADR_REF_CANARY", value)
            .env("ADR_LEGACY_CANARY", value)
            .env("ADR_ESCAPED_CANARY", value)
            .args(args)
            .args(["--log-level", "trace", "--log-format", "json"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?} failed");
        for stream in [&output.stdout, &output.stderr] {
            let text = String::from_utf8_lossy(stream);
            for marker in [
                value,
                "ADR_REF_CANARY",
                "ADR_LEGACY_CANARY",
                "ADR_ESCAPED_CANARY",
                "ADR-INVALID-CANARY",
                "CANARY_ENV_SECRET",
            ] {
                assert!(!text.contains(marker), "{args:?} exposed a canary");
            }
        }
        output.stdout
    };
    let first = "TEST_SECRET_CANARY_12345";
    let second = "TEST_SECRET_CANARY_67890";
    let native = root.join(".codex/config.toml");
    let report = run(&["inspect", "--agent", "codex", "--json"], first);
    let parsed: Value = serde_json::from_slice(&report).unwrap();
    let refs = parsed["mcp"]["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|server| server["name"] == "refs")
        .unwrap();
    let values = refs["environment"].as_object().unwrap();
    assert_eq!(
        values
            .values()
            .filter(|v| **v == "environment-reference")
            .count(),
        2
    );
    assert_eq!(
        values
            .values()
            .filter(|v| **v == "redacted-literal")
            .count(),
        2
    );
    run(
        &["apply", "--agents", "codex", "--offline", "--dry-run"],
        first,
    );
    assert!(!native.exists());
    let lock = agentsync::lock::EnvLock::lockfile_path(root);
    run(&["lock", "generate"], first);
    let before = std::fs::read_to_string(&lock).unwrap();
    assert!(!before.contains(first));
    assert!(!before.contains("CANARY_ENV_SECRET"));
    run(&["lock", "generate"], second);
    assert_eq!(before, std::fs::read_to_string(lock).unwrap());
    run(&["apply", "--agents", "codex", "--offline"], first);
    let generated = std::fs::read_to_string(native).unwrap();
    assert!(!generated.contains(first));
    let doc = generated.parse::<toml::Table>().unwrap();
    let env = &doc["mcp_servers"]["refs"]["env"];
    assert_eq!(env["API_TOKEN"].as_str(), Some("${ADR_REF_CANARY}"));
    assert_eq!(env["LEGACY_TOKEN"].as_str(), Some("$ADR_LEGACY_CANARY"));
    assert_eq!(env["ESCAPED_TOKEN"].as_str(), Some("${ADR_ESCAPED_CANARY}"));
    assert_eq!(env["INVALID_TOKEN"].as_str(), Some("${ADR-INVALID-CANARY}"));
    assert_eq!(std::fs::read_to_string(config).unwrap(), source);
}

#[test]
fn policy_checks_the_locked_plugin_host_when_the_marketplace_has_changed() {
    let (project, snapshot) = inspect_git_plugin_project();
    copy_tree(&project.path().join("marketplace"), &snapshot);
    let policies = project.path().join(".agents/policies");
    std::fs::create_dir(&policies).unwrap();
    std::fs::write(
        policies.join("team.toml"),
        "schema_version = 2\nallowed_source_hosts = ['trusted.invalid']",
    )
    .unwrap();
    let output = Command::new(binary())
        .current_dir(project.path())
        .args(["policy", "check", "--json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let findings = report["reports"][0]["diagnostics"].as_array().unwrap();
    assert!(
        findings
            .iter()
            .any(|d| d["rule_id"] == "allowed-source-hosts"
                && d["source_path"] == ".agents/plugins.lock.toml"),
        "{findings:?}"
    );
}
