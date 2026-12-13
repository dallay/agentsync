use agentsync::config::{Config, McpMergeStrategy, McpServerConfig, SyncType};
use agentsync::init::{DEFAULT_CONFIG, init};
use agentsync::mcp::{McpAgent, McpGenerator};
use agentsync::{Linker, SyncOptions};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use tempfile::TempDir;

fn local_server() -> McpServerConfig {
    McpServerConfig {
        command: Some("node".to_string()),
        args: vec!["server.js".to_string()],
        url: None,
        headers: BTreeMap::new(),
        env: BTreeMap::from([("API_KEY".to_string(), "secret".to_string())]),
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
        transport_type: None,
        disabled: false,
    }
}

#[test]
fn kilocode_default_config_uses_native_project_paths() {
    let config: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
    let targets = &config.agents["kilocode"].targets;

    assert_eq!(targets["rules"].source, "rules");
    assert_eq!(targets["rules"].destination, ".kilocode/rules");
    assert_eq!(targets["rules"].sync_type, SyncType::SymlinkContents);
    assert_eq!(targets["rules"].pattern.as_deref(), Some("*.md"));
    assert_eq!(targets["agents"].source, "agents");
    assert_eq!(targets["agents"].destination, ".kilo/agents");
    assert_eq!(targets["agents"].sync_type, SyncType::SymlinkContents);
    assert_eq!(targets["agents"].pattern.as_deref(), Some("*.md"));
    assert_eq!(targets["commands"].source, "commands");
    assert_eq!(targets["commands"].destination, ".kilo/commands");
    assert_eq!(targets["commands"].sync_type, SyncType::SymlinkContents);
    assert_eq!(targets["commands"].pattern.as_deref(), Some("*.md"));
    assert!(!targets.contains_key("instructions"));
    assert!(!targets.contains_key("skills"));
}

#[test]
#[cfg(unix)]
fn kilocode_syncs_native_resources_without_duplicate_instructions_or_skills() {
    let project = TempDir::new().unwrap();
    init(project.path(), false, DEFAULT_CONFIG).unwrap();

    let agents_dir = project.path().join(".agents");
    fs::create_dir_all(agents_dir.join("rules")).unwrap();
    fs::write(
        agents_dir.join("rules/style.md"),
        "Follow the shared style guide.",
    )
    .unwrap();
    fs::create_dir_all(agents_dir.join("agents")).unwrap();
    fs::write(
        agents_dir.join("agents/reviewer.md"),
        "---\ndescription: Review changes\nmode: subagent\n---\nReview safely.",
    )
    .unwrap();
    fs::create_dir_all(agents_dir.join("commands")).unwrap();
    fs::write(
        agents_dir.join("commands/review.md"),
        "---\ndescription: Review this change\n---\nReview the current changes.",
    )
    .unwrap();
    fs::create_dir_all(agents_dir.join("skills/code-review")).unwrap();
    fs::write(
        agents_dir.join("skills/code-review/SKILL.md"),
        "---\nname: code-review\ndescription: Review code\n---\nReview carefully.",
    )
    .unwrap();

    let config_path = agents_dir.join("agentsync.toml");
    let mut config = Config::load(&config_path).unwrap();
    config
        .agents
        .retain(|name, _| name == "kilocode" || name == "root");
    let linker = Linker::new(config, config_path);
    let result = linker.sync(&SyncOptions::default()).unwrap();

    assert_eq!(result.errors, 0);
    for path in [
        "AGENTS.md",
        ".kilocode/rules/style.md",
        ".kilo/agents/reviewer.md",
        ".kilo/commands/review.md",
    ] {
        assert!(
            project
                .path()
                .join(path)
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink(),
            "expected {path} to be a symlink"
        );
    }
    assert!(!project.path().join(".kilo/skills").exists());
    assert!(agents_dir.join("skills/code-review/SKILL.md").exists());
}

#[test]
fn kilocode_mcp_merge_preserves_project_settings_and_unmanaged_servers() {
    let project = TempDir::new().unwrap();
    let config_path = project.path().join(".kilo/kilo.json");
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    fs::write(
        &config_path,
        r#"{"theme":"dark","agent":{"reviewer":{"prompt":"Keep"}},"mcp":{"manual":{"type":"local","command":["manual-mcp"],"enabled":true}}}"#,
    )
    .unwrap();

    let agent = McpAgent::from_id("kilo-code").expect("Kilo Code should support MCP");
    let generator = McpGenerator::new(
        [
            ("local-fixture".to_string(), local_server()),
            ("remote-fixture".to_string(), remote_server()),
        ],
        McpMergeStrategy::Merge,
    );
    generator
        .generate_for_agent(agent, project.path(), false)
        .unwrap();

    let generated: serde_json::Value =
        serde_json::from_slice(&fs::read(config_path).unwrap()).unwrap();
    assert_eq!(generated["theme"], "dark");
    assert_eq!(generated["agent"]["reviewer"]["prompt"], "Keep");
    assert_eq!(generated["mcp"]["manual"]["command"], json!(["manual-mcp"]));
    assert_eq!(
        generated["mcp"]["local-fixture"],
        json!({
            "type": "local",
            "command": ["node", "server.js"],
            "environment": {"API_KEY": "secret"},
            "enabled": true
        })
    );
    assert_eq!(
        generated["mcp"]["remote-fixture"],
        json!({
            "type": "remote",
            "url": "https://example.test/mcp",
            "headers": {"Authorization": "Bearer token"},
            "enabled": true
        })
    );
}

#[test]
fn kilocode_mcp_overwrite_keeps_unrelated_project_settings() {
    let project = TempDir::new().unwrap();
    let config_path = project.path().join(".kilo/kilo.json");
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    fs::write(
        &config_path,
        r#"{"theme":"dark","mcp":{"manual":{"type":"local","command":["manual-mcp"]}}}"#,
    )
    .unwrap();

    let agent = McpAgent::from_id("kilocode").expect("Kilo Code should support MCP");
    let generator = McpGenerator::new(
        [("fixture".to_string(), local_server())],
        McpMergeStrategy::Overwrite,
    );
    generator
        .generate_for_agent(agent, project.path(), false)
        .unwrap();

    let generated: serde_json::Value =
        serde_json::from_slice(&fs::read(config_path).unwrap()).unwrap();
    assert_eq!(generated["theme"], "dark");
    assert!(generated["mcp"]["manual"].is_null());
    assert!(generated["mcp"]["fixture"].is_object());
}

#[test]
fn kilocode_reuses_existing_jsonc_and_preserves_comments() {
    let project = TempDir::new().unwrap();
    let config_path = project.path().join("kilo.jsonc");
    fs::write(
        &config_path,
        r#"{
  // Keep the existing project setting.
  "theme": "dark",
  "mcp": {
    // Keep this manually managed server.
    "manual": { "type": "local", "command": ["manual-mcp"], "enabled": true },
  },
}"#,
    )
    .unwrap();

    let agent = McpAgent::from_id("kilocode").expect("Kilo Code should support MCP");
    assert_eq!(
        agent.resolved_config_path(project.path()),
        Some(config_path.clone())
    );

    let generator = McpGenerator::new(
        [("fixture".to_string(), local_server())],
        McpMergeStrategy::Merge,
    );
    generator
        .generate_for_agent(agent, project.path(), false)
        .unwrap();

    let generated = fs::read_to_string(&config_path).unwrap();
    assert!(generated.contains("// Keep the existing project setting."));
    assert!(generated.contains("// Keep this manually managed server."));
    assert!(generated.contains("\"fixture\""));
    assert!(!project.path().join(".kilo/kilo.json").exists());
}

#[test]
fn kilocode_creates_default_project_config_when_none_exists() {
    let project = TempDir::new().unwrap();
    let agent = McpAgent::from_id("kilocode").unwrap();
    let generator = McpGenerator::new(
        [("fixture".to_string(), local_server())],
        McpMergeStrategy::Merge,
    );

    generator
        .generate_for_agent(agent, project.path(), false)
        .unwrap();

    let config_path = project.path().join(".kilo/kilo.json");
    let generated: serde_json::Value =
        serde_json::from_slice(&fs::read(config_path).unwrap()).unwrap();
    assert!(generated["mcp"]["fixture"].is_object());
}

#[test]
fn kilocode_rejects_non_object_mcp_without_modifying_config() {
    let project = TempDir::new().unwrap();
    let config_path = project.path().join("kilo.json");
    let original = r#"{"mcp":[],"theme":"dark"}"#;
    fs::write(&config_path, original).unwrap();

    let agent = McpAgent::from_id("kilocode").unwrap();
    let generator = McpGenerator::new(
        [("fixture".to_string(), local_server())],
        McpMergeStrategy::Merge,
    );

    assert!(
        generator
            .generate_for_agent(agent, project.path(), false)
            .is_err()
    );
    assert_eq!(fs::read_to_string(config_path).unwrap(), original);
}

#[test]
fn kilocode_rejects_duplicate_mcp_keys_without_modifying_config() {
    let project = TempDir::new().unwrap();
    let config_path = project.path().join("kilo.jsonc");
    let agent = McpAgent::KiloCode;
    let generator = McpGenerator::new(
        [("fixture".to_string(), local_server())],
        McpMergeStrategy::Merge,
    );
    for original in [
        r#"{"mcp": {}, "m\u0063p": {"fixture": {}}}"#,
        r#"{"mcp": {"fixture": {}, "fixt\u0075re": {}}}"#,
    ] {
        fs::write(&config_path, original).unwrap();
        assert!(
            generator
                .generate_for_agent(agent, project.path(), false)
                .is_err()
        );
        assert_eq!(fs::read_to_string(&config_path).unwrap(), original);
    }
}
