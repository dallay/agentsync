use agentsync::config::{Config, McpMergeStrategy, McpServerConfig, SyncType};
use agentsync::init::{DEFAULT_CONFIG, init};
use agentsync::mcp::{McpAgent, McpGenerator};
use agentsync::{Linker, SyncOptions};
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

#[test]
fn qwen_default_config_uses_native_project_paths() {
    let config: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
    let targets = &config.agents["qwen"].targets;

    assert_eq!(targets["agents"].source, "agents");
    assert_eq!(targets["agents"].destination, ".qwen/agents");
    assert_eq!(targets["agents"].sync_type, SyncType::SymlinkContents);
    assert_eq!(targets["agents"].pattern.as_deref(), Some("*.md"));
    assert_eq!(targets["commands"].source, ".agents/commands");
    assert_eq!(
        targets["commands"].destination,
        ".qwen/commands/{relative_path}/{file_name}"
    );
    assert_eq!(targets["commands"].sync_type, SyncType::NestedGlob);
    assert_eq!(targets["commands"].pattern.as_deref(), Some("**/*.md"));
    assert!(!targets.contains_key("instructions"));
    assert!(!targets.contains_key("skills"));
}

#[test]
#[cfg(unix)]
fn qwen_syncs_native_context_commands_and_subagents() {
    let project = TempDir::new().unwrap();
    init(project.path(), false, DEFAULT_CONFIG).unwrap();

    let agents_dir = project.path().join(".agents");
    fs::write(agents_dir.join("AGENTS.md"), "Project instructions.").unwrap();
    fs::create_dir_all(agents_dir.join("agents")).unwrap();
    fs::write(
        agents_dir.join("agents/reviewer.md"),
        "---\nname: reviewer\ndescription: Review changes.\n---\nReview safely.",
    )
    .unwrap();
    fs::create_dir_all(agents_dir.join("commands/review")).unwrap();
    fs::write(
        agents_dir.join("commands/status.md"),
        "---\ndescription: Show status\n---\nSummarize the project status.",
    )
    .unwrap();
    fs::write(
        agents_dir.join("commands/review/security.md"),
        "---\ndescription: Security review\n---\nReview {{args}} for security issues.",
    )
    .unwrap();
    fs::create_dir_all(agents_dir.join("skills/code-review")).unwrap();
    fs::write(
        agents_dir.join("skills/code-review/SKILL.md"),
        "---\nname: code-review\ndescription: Review code.\n---\nReview carefully.",
    )
    .unwrap();

    let config_path = agents_dir.join("agentsync.toml");
    let mut config = Config::load(&config_path).unwrap();
    config
        .agents
        .retain(|name, _| name == "qwen" || name == "root");
    let linker = Linker::new(config, config_path);
    let result = linker.sync(&SyncOptions::default()).unwrap();

    assert_eq!(result.errors, 0);
    for path in [
        "AGENTS.md",
        ".qwen/agents/reviewer.md",
        ".qwen/commands/status.md",
        ".qwen/commands/review/security.md",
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
    assert!(!project.path().join("QWEN.md").exists());
    assert!(!project.path().join(".qwen/skills").exists());
    assert!(agents_dir.join("skills/code-review/SKILL.md").exists());
}

#[test]
fn qwen_mcp_merge_preserves_project_settings_and_unmanaged_servers() {
    let project = TempDir::new().unwrap();
    let config_path = project.path().join(".qwen/settings.json");
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    fs::write(
        &config_path,
        r#"{"theme":"dark","mcpServers":{"manual":{"command":"manual-mcp"}}}"#,
    )
    .unwrap();

    let agent = McpAgent::from_id("qwen-code").expect("Qwen Code should support MCP");
    let generator = McpGenerator::new(
        [("fixture".to_string(), test_server())],
        McpMergeStrategy::Merge,
    );
    generator
        .generate_for_agent(agent, project.path(), false)
        .unwrap();

    let generated: serde_json::Value =
        serde_json::from_slice(&fs::read(config_path).unwrap()).unwrap();
    assert_eq!(generated["theme"], "dark");
    assert_eq!(generated["mcpServers"]["manual"]["command"], "manual-mcp");
    assert_eq!(
        generated["mcpServers"]["fixture"],
        json!({"command": "fixture-mcp", "args": ["--stdio"]})
    );
}

#[test]
fn qwen_mcp_overwrite_preserves_project_settings() {
    let project = TempDir::new().unwrap();
    let config_path = project.path().join(".qwen/settings.json");
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    fs::write(
        &config_path,
        r#"{"theme":"dark","mcpServers":{"manual":{"command":"manual-mcp"}}}"#,
    )
    .unwrap();

    let agent = McpAgent::from_id("qwen").expect("Qwen Code should support MCP");
    let generator = McpGenerator::new(
        [("fixture".to_string(), test_server())],
        McpMergeStrategy::Overwrite,
    );
    generator
        .generate_for_agent(agent, project.path(), false)
        .unwrap();

    let generated: serde_json::Value =
        serde_json::from_slice(&fs::read(config_path).unwrap()).unwrap();
    assert_eq!(generated["theme"], "dark");
    assert!(generated["mcpServers"]["manual"].is_null());
    assert_eq!(
        generated["mcpServers"]["fixture"],
        json!({"command": "fixture-mcp", "args": ["--stdio"]})
    );
}
