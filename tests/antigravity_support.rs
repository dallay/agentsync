use agentsync::config::{Config, McpMergeStrategy, McpServerConfig};
use agentsync::init::DEFAULT_CONFIG;
use agentsync::mcp::{McpAgent, McpGenerator};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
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

fn remote_server() -> McpServerConfig {
    McpServerConfig {
        command: None,
        args: Vec::new(),
        url: Some("https://example.test/mcp".to_string()),
        headers: BTreeMap::from([("Authorization".to_string(), "Bearer token".to_string())]),
        env: BTreeMap::new(),
        transport_type: Some("http".to_string()),
        disabled: false,
    }
}

#[test]
fn antigravity_uses_workspace_mcp_config() {
    let project = TempDir::new().unwrap();
    let agent = McpAgent::from_id("antigravity-cli").expect("Antigravity should support MCP");
    let generator = McpGenerator::new(
        [("fixture".to_string(), test_server())],
        McpMergeStrategy::Overwrite,
    );

    generator
        .generate_for_agent(agent, project.path(), false)
        .unwrap();

    let config_path = project.path().join(".agents/mcp_config.json");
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
fn antigravity_defaults_rely_on_native_agents_resources() {
    let config: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
    let antigravity = &config.agents["antigravity"];

    assert!(antigravity.targets.is_empty());
}

#[test]
fn antigravity_formats_remote_servers_with_native_fields() {
    let project = TempDir::new().unwrap();
    let config_path = project.path().join(".agents/mcp_config.json");
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    fs::write(
        &config_path,
        r#"{"mcpServers":{"manual":{"command":"manual-mcp"}}}"#,
    )
    .unwrap();
    let agent = McpAgent::from_id("antigravity").unwrap();
    let generator = McpGenerator::new(
        [("remote".to_string(), remote_server())],
        McpMergeStrategy::Merge,
    );

    generator
        .generate_for_agent(agent, project.path(), false)
        .unwrap();

    let generated: serde_json::Value =
        serde_json::from_slice(&fs::read(config_path).unwrap()).unwrap();
    assert_eq!(
        generated,
        json!({
            "mcpServers": {
                "manual": {"command": "manual-mcp"},
                "remote": {
                    "serverUrl": "https://example.test/mcp",
                    "headers": {"Authorization": "Bearer token"}
                }
            }
        })
    );
}
