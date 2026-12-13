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
fn commandcode_default_config_uses_native_project_paths() {
    let config: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
    let targets = &config.agents["commandcode"].targets;

    assert_eq!(targets["agents"].source, "agents");
    assert_eq!(targets["agents"].destination, ".commandcode/agents");
    assert_eq!(targets["agents"].sync_type, SyncType::SymlinkContents);
    assert_eq!(targets["agents"].pattern.as_deref(), Some("*.md"));
    assert_eq!(targets["commands"].source, ".agents/commands");
    assert_eq!(
        targets["commands"].destination,
        ".commandcode/commands/{relative_path}/{file_name}"
    );
    assert_eq!(targets["commands"].sync_type, SyncType::NestedGlob);
    assert_eq!(targets["commands"].pattern.as_deref(), Some("**/*.md"));
    assert!(!targets.contains_key("instructions"));
    assert!(!targets.contains_key("skills"));
    assert_eq!(config.agents["root"].targets["agents"].source, "AGENTS.md");
    assert_eq!(
        config.agents["root"].targets["agents"].destination,
        "AGENTS.md"
    );
}

#[test]
#[cfg(unix)]
fn commandcode_syncs_agents_and_nested_commands_without_duplicate_native_resources() {
    let project = TempDir::new().unwrap();
    init(project.path(), false, DEFAULT_CONFIG).unwrap();

    let agents_dir = project.path().join(".agents");
    fs::write(agents_dir.join("AGENTS.md"), "Project instructions.").unwrap();
    fs::create_dir_all(agents_dir.join("agents")).unwrap();
    fs::write(
        agents_dir.join("agents/reviewer.md"),
        "---\nname: reviewer\ndescription: Review changes\n---\nReview safely.",
    )
    .unwrap();
    fs::create_dir_all(agents_dir.join("commands/review")).unwrap();
    fs::write(
        agents_dir.join("commands/summary.md"),
        "Summarize {{args}}.",
    )
    .unwrap();
    fs::write(
        agents_dir.join("commands/review/security.md"),
        "Review {{args}} for security issues.",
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
        .retain(|name, _| name == "commandcode" || name == "root");
    let linker = Linker::new(config, config_path);
    let result = linker.sync(&SyncOptions::default()).unwrap();

    assert_eq!(result.errors, 0);
    for path in [
        "AGENTS.md",
        ".commandcode/agents/reviewer.md",
        ".commandcode/commands/summary.md",
        ".commandcode/commands/review/security.md",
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
    assert!(!project.path().join(".commandcode/AGENTS.md").exists());
    assert!(!project.path().join(".commandcode/skills").exists());
    assert!(agents_dir.join("skills/code-review/SKILL.md").exists());
}

#[test]
fn commandcode_shares_claude_project_mcp_config_and_preserves_unmanaged_servers() {
    let project = TempDir::new().unwrap();
    let config_path = project.path().join(".mcp.json");
    fs::write(
        &config_path,
        r#"{"mcpServers":{"manual":{"command":"manual-mcp"}}}"#,
    )
    .unwrap();

    let commandcode = McpAgent::from_id("command-code").expect("Command Code supports MCP");
    assert_eq!(commandcode, McpAgent::CommandCode);
    assert_eq!(commandcode.config_path(), ".mcp.json");

    let generator = McpGenerator::new(
        [("fixture".to_string(), test_server())],
        McpMergeStrategy::Merge,
    );
    let result = generator
        .generate_all(project.path(), &[commandcode, McpAgent::ClaudeCode], false)
        .unwrap();

    assert_eq!(result.errors, 0);
    assert_eq!(result.created + result.updated, 1);
    let generated: serde_json::Value =
        serde_json::from_slice(&fs::read(config_path).unwrap()).unwrap();
    assert_eq!(generated["mcpServers"]["manual"]["command"], "manual-mcp");
    assert_eq!(
        generated["mcpServers"]["fixture"],
        json!({"command": "fixture-mcp", "args": ["--stdio"]})
    );
}
