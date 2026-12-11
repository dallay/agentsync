use agentsync::config::{McpMergeStrategy, McpServerConfig};
use agentsync::mcp::{McpAgent, McpGenerator};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::process::Command;
use tempfile::TempDir;

fn test_server() -> McpServerConfig {
    McpServerConfig {
        command: Some("fixture-mcp".to_string()),
        args: vec!["--stdio".to_string()],
        url: None,
        headers: BTreeMap::new(),
        env: BTreeMap::new(),
        transport_type: None,
        disabled: false,
    }
}

#[test]
fn issue_775_junie_generates_standard_mcp_config() {
    let project = TempDir::new().unwrap();
    let junie = McpAgent::from_id("junie").expect("Junie should support MCP generation");
    let generator = McpGenerator::new(
        [("fixture".to_string(), test_server())],
        McpMergeStrategy::Overwrite,
    );

    generator
        .generate_for_agent(junie, project.path(), false)
        .unwrap();

    let config_path = project.path().join(".junie/mcp/mcp.json");
    let generated: serde_json::Value =
        serde_json::from_slice(&fs::read(config_path).unwrap()).unwrap();
    assert_eq!(
        generated,
        json!({
            "mcpServers": {
                "fixture": {
                    "command": "fixture-mcp",
                    "args": ["--stdio"]
                }
            }
        })
    );
}

#[test]
fn issue_775_junie_merge_preserves_unmanaged_servers_and_native_settings() {
    let project = TempDir::new().unwrap();
    let config_path = project.path().join(".junie/mcp/mcp.json");
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    fs::write(
        &config_path,
        serde_json::to_vec_pretty(&json!({
            "nativeSettings": {"profile": "project"},
            "mcpServers": {
                "local-one": {"command": "local-one"},
                "local-two": {"command": "local-two"}
            }
        }))
        .unwrap(),
    )
    .unwrap();
    let generator = McpGenerator::new(
        [("fixture".to_string(), test_server())],
        McpMergeStrategy::Merge,
    );

    generator
        .generate_for_agent(McpAgent::from_id("junie").unwrap(), project.path(), false)
        .unwrap();

    let generated: serde_json::Value =
        serde_json::from_slice(&fs::read(config_path).unwrap()).unwrap();
    assert_eq!(generated["nativeSettings"]["profile"], "project");
    assert_eq!(generated["mcpServers"]["local-one"]["command"], "local-one");
    assert_eq!(generated["mcpServers"]["local-two"]["command"], "local-two");
    assert_eq!(generated["mcpServers"]["fixture"]["command"], "fixture-mcp");
}

#[test]
fn issue_775_junie_overwrite_replaces_servers_and_preserves_native_settings() {
    let project = TempDir::new().unwrap();
    let config_path = project.path().join(".junie/mcp/mcp.json");
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    fs::write(
        &config_path,
        serde_json::to_vec_pretty(&json!({
            "nativeSettings": {"profile": "project"},
            "mcpServers": {
                "local-only": {"command": "local"},
                "fixture": {"command": "old-fixture"}
            }
        }))
        .unwrap(),
    )
    .unwrap();
    let generator = McpGenerator::new(
        [("fixture".to_string(), test_server())],
        McpMergeStrategy::Overwrite,
    );

    generator
        .generate_for_agent(McpAgent::from_id("junie").unwrap(), project.path(), false)
        .unwrap();

    let generated: serde_json::Value =
        serde_json::from_slice(&fs::read(config_path).unwrap()).unwrap();
    assert_eq!(generated["nativeSettings"]["profile"], "project");
    assert_eq!(
        generated["mcpServers"].as_object().unwrap().len(),
        1,
        "overwrite should remove unmanaged MCP servers"
    );
    assert_eq!(generated["mcpServers"]["fixture"]["command"], "fixture-mcp");
}

#[test]
fn issue_775_junie_generation_is_idempotent() {
    let project = TempDir::new().unwrap();
    let data_dir = TempDir::new().unwrap();
    let agents_dir = project.path().join(".agents");
    fs::create_dir_all(&agents_dir).unwrap();
    fs::write(
        agents_dir.join("agentsync.toml"),
        r#"
source_dir = "."
[mcp]
enabled = true
merge_strategy = "merge"
[mcp_servers.fixture]
command = "fixture-mcp"
args = ["--stdio"]
[agents.junie]
enabled = true
"#,
    )
    .unwrap();
    let run_apply = || {
        Command::new(env!("CARGO_BIN_EXE_agentsync"))
            .current_dir(project.path())
            .env("AGENTSYNC_NO_UPDATE_CHECK", "1")
            .env("AGENTSYNC_DATA_DIR", data_dir.path())
            .args(["apply", "--no-gitignore"])
            .output()
            .unwrap()
    };

    let first = run_apply();
    assert!(
        first.status.success(),
        "first apply failed:\n{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let config_path = project.path().join(".junie/mcp/mcp.json");
    let first_content = fs::read(&config_path).unwrap();
    let second = run_apply();
    assert!(
        second.status.success(),
        "second apply failed:\n{}",
        String::from_utf8_lossy(&second.stderr)
    );
    let second_content = fs::read(&config_path).unwrap();

    assert_eq!(second_content, first_content);
    let second_stdout = String::from_utf8_lossy(&second.stdout);
    assert!(second_stdout.contains("Created: 0"));
    assert!(second_stdout.contains("Updated: 0"));
}

#[test]
fn issue_775_junie_reapply_keeps_unmanaged_and_removes_obsolete_managed_servers() {
    let project = TempDir::new().unwrap();
    let data_dir = TempDir::new().unwrap();
    let config_path = project.path().join(".agents/agentsync.toml");
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    fs::write(
        &config_path,
        r#"
source_dir = "."
[mcp]
enabled = true
merge_strategy = "merge"
[mcp_servers.obsolete]
command = "obsolete-mcp"
[agents.junie]
enabled = true
"#,
    )
    .unwrap();
    let mcp_path = project.path().join(".junie/mcp/mcp.json");
    fs::create_dir_all(mcp_path.parent().unwrap()).unwrap();
    fs::write(
        &mcp_path,
        r#"{"nativeSettings":{"profile":"project"},"mcpServers":{"local":{"command":"local-mcp"}}}"#,
    )
    .unwrap();
    let run_apply = || {
        Command::new(env!("CARGO_BIN_EXE_agentsync"))
            .current_dir(project.path())
            .env("AGENTSYNC_NO_UPDATE_CHECK", "1")
            .env("AGENTSYNC_DATA_DIR", data_dir.path())
            .args(["apply", "--no-gitignore"])
            .output()
            .unwrap()
    };

    let first = run_apply();
    assert!(
        first.status.success(),
        "first apply failed:\n{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let first_config: serde_json::Value =
        serde_json::from_slice(&fs::read(&mcp_path).unwrap()).unwrap();
    assert_eq!(first_config["mcpServers"]["local"]["command"], "local-mcp");
    assert_eq!(
        first_config["mcpServers"]["obsolete"]["command"],
        "obsolete-mcp"
    );

    fs::write(
        &config_path,
        r#"
source_dir = "."
[mcp]
enabled = true
merge_strategy = "merge"
[mcp_servers.current]
command = "current-mcp"
[agents.junie]
enabled = true
"#,
    )
    .unwrap();
    let second = run_apply();
    assert!(
        second.status.success(),
        "second apply failed:\n{}",
        String::from_utf8_lossy(&second.stderr)
    );

    let second_config: serde_json::Value =
        serde_json::from_slice(&fs::read(&mcp_path).unwrap()).unwrap();
    assert_eq!(second_config["nativeSettings"]["profile"], "project");
    assert_eq!(second_config["mcpServers"]["local"]["command"], "local-mcp");
    assert_eq!(
        second_config["mcpServers"]["current"]["command"],
        "current-mcp"
    );
    assert!(second_config["mcpServers"].get("obsolete").is_none());
}

#[test]
fn issue_775_junie_removes_managed_servers_when_the_last_server_is_disabled() {
    let project = TempDir::new().unwrap();
    let data_dir = TempDir::new().unwrap();
    let config_path = project.path().join(".agents/agentsync.toml");
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    fs::write(
        &config_path,
        r#"
source_dir = "."
[mcp]
enabled = true
merge_strategy = "merge"
[mcp_servers.managed]
command = "managed-mcp"
[agents.junie]
enabled = true
"#,
    )
    .unwrap();
    let mcp_path = project.path().join(".junie/mcp/mcp.json");
    fs::create_dir_all(mcp_path.parent().unwrap()).unwrap();
    fs::write(
        &mcp_path,
        r#"{"nativeSettings":{"profile":"project"},"mcpServers":{"local":{"command":"local-mcp"}}}"#,
    )
    .unwrap();
    let run_apply = || {
        Command::new(env!("CARGO_BIN_EXE_agentsync"))
            .current_dir(project.path())
            .env("AGENTSYNC_NO_UPDATE_CHECK", "1")
            .env("AGENTSYNC_DATA_DIR", data_dir.path())
            .args(["apply", "--no-gitignore"])
            .output()
            .unwrap()
    };

    let first = run_apply();
    assert!(
        first.status.success(),
        "first apply failed:\n{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let first_config: serde_json::Value =
        serde_json::from_slice(&fs::read(&mcp_path).unwrap()).unwrap();
    assert_eq!(
        first_config["mcpServers"]["managed"]["command"],
        "managed-mcp"
    );

    fs::write(
        &config_path,
        r#"
source_dir = "."
[mcp]
enabled = true
merge_strategy = "merge"
[mcp_servers.managed]
command = "managed-mcp"
disabled = true
[agents.junie]
enabled = true
"#,
    )
    .unwrap();
    let second = run_apply();
    assert!(
        second.status.success(),
        "second apply failed:\n{}",
        String::from_utf8_lossy(&second.stderr)
    );

    let second_config: serde_json::Value =
        serde_json::from_slice(&fs::read(&mcp_path).unwrap()).unwrap();
    assert_eq!(second_config["nativeSettings"]["profile"], "project");
    assert_eq!(second_config["mcpServers"]["local"]["command"], "local-mcp");
    assert!(second_config["mcpServers"].get("managed").is_none());
}

#[test]
fn issue_775_junie_overwrite_removes_last_managed_server_when_disabled() {
    let project = TempDir::new().unwrap();
    let data_dir = TempDir::new().unwrap();
    let config_path = project.path().join(".agents/agentsync.toml");
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    fs::write(
        &config_path,
        r#"
source_dir = "."
[mcp]
enabled = true
merge_strategy = "overwrite"
[mcp_servers.managed]
command = "managed-mcp"
[agents.junie]
enabled = true
"#,
    )
    .unwrap();
    let mcp_path = project.path().join(".junie/mcp/mcp.json");
    fs::create_dir_all(mcp_path.parent().unwrap()).unwrap();
    fs::write(&mcp_path, r#"{"nativeSettings":{"profile":"project"}}"#).unwrap();
    let run_apply = || {
        Command::new(env!("CARGO_BIN_EXE_agentsync"))
            .current_dir(project.path())
            .env("AGENTSYNC_NO_UPDATE_CHECK", "1")
            .env("AGENTSYNC_DATA_DIR", data_dir.path())
            .args(["apply", "--no-gitignore"])
            .output()
            .unwrap()
    };

    let first = run_apply();
    assert!(
        first.status.success(),
        "first apply failed:\n{}",
        String::from_utf8_lossy(&first.stderr)
    );

    fs::write(
        &config_path,
        r#"
source_dir = "."
[mcp]
enabled = true
merge_strategy = "overwrite"
[mcp_servers.managed]
command = "managed-mcp"
disabled = true
[agents.junie]
enabled = true
"#,
    )
    .unwrap();
    let second = run_apply();
    assert!(
        second.status.success(),
        "second apply failed:\n{}",
        String::from_utf8_lossy(&second.stderr)
    );

    let final_config: serde_json::Value =
        serde_json::from_slice(&fs::read(&mcp_path).unwrap()).unwrap();
    assert_eq!(final_config["nativeSettings"]["profile"], "project");
    assert!(final_config["mcpServers"].as_object().unwrap().is_empty());
}

#[test]
fn issue_775_junie_leaves_never_managed_destination_untouched_when_servers_are_empty() {
    let project = TempDir::new().unwrap();
    let data_dir = TempDir::new().unwrap();
    let config_path = project.path().join(".agents/agentsync.toml");
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    fs::write(
        &config_path,
        r#"
source_dir = "."
[mcp]
enabled = true
merge_strategy = "merge"
[mcp_servers.disabled]
command = "disabled-mcp"
disabled = true
[agents.junie]
enabled = true
"#,
    )
    .unwrap();
    let mcp_path = project.path().join(".junie/mcp/mcp.json");
    fs::create_dir_all(mcp_path.parent().unwrap()).unwrap();
    let original =
        br#"{"nativeSettings":{"profile":"manual"},"mcpServers":{"local":{"command":"local-mcp"}}}"#;
    fs::write(&mcp_path, original).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(project.path())
        .env("AGENTSYNC_NO_UPDATE_CHECK", "1")
        .env("AGENTSYNC_DATA_DIR", data_dir.path())
        .args(["apply", "--no-gitignore"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "apply failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    assert_eq!(fs::read(&mcp_path).unwrap(), original);
}

#[test]
fn issue_775_junie_dry_run_skips_empty_never_managed_destination() {
    let project = TempDir::new().unwrap();
    let data_dir = TempDir::new().unwrap();
    let config_path = project.path().join(".agents/agentsync.toml");
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    fs::write(
        &config_path,
        r#"
source_dir = "."
[mcp]
enabled = true
merge_strategy = "merge"
[mcp_servers.disabled]
command = "disabled-mcp"
disabled = true
[agents.junie]
enabled = true
"#,
    )
    .unwrap();
    let mcp_path = project.path().join(".junie/mcp/mcp.json");
    fs::create_dir_all(mcp_path.parent().unwrap()).unwrap();
    let original =
        br#"{"nativeSettings":{"profile":"manual"},"mcpServers":{"local":{"command":"local-mcp"}}}"#;
    fs::write(&mcp_path, original).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(project.path())
        .env("AGENTSYNC_NO_UPDATE_CHECK", "1")
        .env("AGENTSYNC_DATA_DIR", data_dir.path())
        .args(["apply", "--dry-run", "--no-gitignore"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "dry-run failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("Would update MCP config"));
    assert!(!stdout.contains("Would create MCP config"));
    assert_eq!(fs::read(&mcp_path).unwrap(), original);
}

#[test]
fn issue_775_junie_rebase_preserves_unmanaged_servers_added_after_first_apply() {
    let project = TempDir::new().unwrap();
    let data_dir = TempDir::new().unwrap();
    let config_path = project.path().join(".agents/agentsync.toml");
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    fs::write(
        &config_path,
        r#"
source_dir = "."
[mcp]
enabled = true
merge_strategy = "merge"
[mcp_servers.managed]
command = "managed-mcp"
[agents.junie]
enabled = true
"#,
    )
    .unwrap();
    let run_apply = |rebase: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_agentsync"));
        command
            .current_dir(project.path())
            .env("AGENTSYNC_NO_UPDATE_CHECK", "1")
            .env("AGENTSYNC_DATA_DIR", data_dir.path())
            .args(["apply", "--no-gitignore"]);
        if rebase {
            command.arg("--rebase-mcp-journal");
        }
        command.output().unwrap()
    };

    let first = run_apply(false);
    assert!(
        first.status.success(),
        "first apply failed:\n{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let mcp_path = project.path().join(".junie/mcp/mcp.json");
    let mut existing: serde_json::Value =
        serde_json::from_slice(&fs::read(&mcp_path).unwrap()).unwrap();
    existing["mcpServers"]["manual-after-first-apply"] = json!({"command": "manual-mcp"});
    fs::write(&mcp_path, serde_json::to_vec_pretty(&existing).unwrap()).unwrap();

    let rebased = run_apply(true);
    assert!(
        rebased.status.success(),
        "rebased apply failed:\n{}",
        String::from_utf8_lossy(&rebased.stderr)
    );

    let rebased_config: serde_json::Value =
        serde_json::from_slice(&fs::read(&mcp_path).unwrap()).unwrap();
    assert_eq!(
        rebased_config["mcpServers"]["managed"]["command"],
        "managed-mcp"
    );
    assert_eq!(
        rebased_config["mcpServers"]["manual-after-first-apply"]["command"],
        "manual-mcp"
    );
}
