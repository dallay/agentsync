use agentsync::config::{Config, McpMergeStrategy, McpServerConfig, SyncType};
use agentsync::init::{DEFAULT_CONFIG, init};
use agentsync::mcp::{ClaudeCodeFormatter, KimiFormatter, McpAgent, McpFormatter, McpGenerator};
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
fn kimi_default_config_uses_native_project_paths() {
    let config: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
    let Some(kimi) = config.agents.get("kimi") else {
        panic!("Kimi Code should be configured by default");
    };

    assert_eq!(kimi.targets["instructions"].source, "AGENTS.md");
    assert_eq!(
        kimi.targets["instructions"].destination,
        ".kimi-code/AGENTS.md"
    );
    assert_eq!(kimi.targets["skills"].source, "skills");
    assert_eq!(kimi.targets["skills"].destination, ".kimi-code/skills");
    assert_eq!(kimi.targets["skills"].sync_type, SyncType::Symlink);
    assert_eq!(kimi.targets["agents"].source, "agents");
    assert_eq!(kimi.targets["agents"].destination, ".kimi-code/agents");
    assert_eq!(kimi.targets["agents"].sync_type, SyncType::SymlinkContents);
    assert_eq!(kimi.targets["agents"].pattern.as_deref(), Some("*.md"));
    assert!(!kimi.targets.contains_key("commands"));
}

#[test]
#[cfg(unix)]
fn kimi_syncs_project_instructions_skills_and_agents_without_commands() {
    let project = TempDir::new().unwrap();
    init(project.path(), false, DEFAULT_CONFIG).unwrap();

    let agents_dir = project.path().join(".agents");
    fs::create_dir_all(agents_dir.join("skills/code-review")).unwrap();
    fs::write(
        agents_dir.join("skills/code-review/SKILL.md"),
        "---\nname: code-review\ndescription: Review code.\n---\nReview carefully.",
    )
    .unwrap();
    fs::create_dir_all(agents_dir.join("agents")).unwrap();
    fs::write(
        agents_dir.join("agents/reviewer.md"),
        "---\nname: reviewer\ndescription: Review changes.\n---\nReview safely.",
    )
    .unwrap();

    let config_path = agents_dir.join("agentsync.toml");
    let mut config = Config::load(&config_path).unwrap();
    config
        .agents
        .retain(|name, _| name == "kimi" || name == "root");
    let linker = Linker::new(config, config_path);
    let result = linker.sync(&SyncOptions::default()).unwrap();

    assert_eq!(result.errors, 0);
    for path in [
        "AGENTS.md",
        ".kimi-code/AGENTS.md",
        ".kimi-code/agents/reviewer.md",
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
    assert!(
        project
            .path()
            .join(".kimi-code/skills")
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(!project.path().join(".kimi-code/commands").exists());
}

#[test]
fn kimi_mcp_merge_preserves_unmanaged_servers_and_project_settings() {
    let project = TempDir::new().unwrap();
    let config_path = project.path().join(".kimi-code/mcp.json");
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    fs::write(
        &config_path,
        r#"{"projectSetting":"keep","mcpServers":{"manual":{"command":"manual-mcp"}}}"#,
    )
    .unwrap();

    let agent = McpAgent::from_id("kimi-code").expect("Kimi Code should support MCP");
    let generator = McpGenerator::new(
        [("fixture".to_string(), test_server())],
        McpMergeStrategy::Merge,
    );
    generator
        .generate_for_agent(agent, project.path(), false)
        .unwrap();

    let generated: serde_json::Value =
        serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
    assert_eq!(generated["projectSetting"], "keep");
    assert_eq!(generated["mcpServers"]["manual"]["command"], "manual-mcp");
    assert_eq!(
        generated["mcpServers"]["fixture"],
        json!({"command": "fixture-mcp", "args": ["--stdio"]})
    );

    let overwrite_generator = McpGenerator::new(
        [("fixture".to_string(), test_server())],
        McpMergeStrategy::Overwrite,
    );
    overwrite_generator
        .generate_for_agent(agent, project.path(), false)
        .unwrap();

    let overwritten: serde_json::Value =
        serde_json::from_slice(&fs::read(config_path).unwrap()).unwrap();
    assert_eq!(overwritten["projectSetting"], "keep");
    assert!(overwritten["mcpServers"].get("manual").is_none());
    assert_eq!(
        overwritten["mcpServers"]["fixture"],
        json!({"command": "fixture-mcp", "args": ["--stdio"]})
    );
}

#[test]
fn kimi_mcp_sse_transport_is_preserved_across_generation_paths() {
    let sse: McpServerConfig = toml::from_str(
        r#"type = "sse"
url = "https://example.test/events"
headers = { Authorization = "fixture" }"#,
    )
    .unwrap();
    let http: McpServerConfig =
        toml::from_str("type = 'http'\nurl = 'https://example.test/mcp'").unwrap();
    let stdio: McpServerConfig = toml::from_str("type = 'stdio'\ncommand = 'fixture'").unwrap();
    let implicit_stdio = test_server();
    let servers = BTreeMap::from([
        ("sse", &sse),
        ("http", &http),
        ("stdio", &stdio),
        ("implicit", &implicit_stdio),
    ]);
    let expected = json!({
        "sse": {"url": "https://example.test/events", "headers": {"Authorization": "fixture"}, "transport": "sse"},
        "http": {"url": "https://example.test/mcp", "type": "http"},
        "stdio": {"command": "fixture", "type": "stdio"},
        "implicit": {"command": "fixture-mcp", "args": ["--stdio"]}
    });

    assert_eq!(KimiFormatter.format(&servers)["mcpServers"], expected);
    assert_eq!(
        ClaudeCodeFormatter.format(&servers)["mcpServers"]["sse"]["type"],
        "sse"
    );
    let existing = r#"{"projectSetting":"keep","mcpServers":{"manual":{"type":"sse","url":"https://manual.test"}}}"#;
    let merged: serde_json::Value =
        serde_json::from_str(&KimiFormatter.merge(existing, &servers).unwrap()).unwrap();
    assert_eq!(merged["mcpServers"]["sse"], expected["sse"]);
    assert_eq!(merged["mcpServers"]["manual"]["type"], "sse");

    for (strategy, has_existing) in [
        (McpMergeStrategy::Merge, false),
        (McpMergeStrategy::Merge, true),
        (McpMergeStrategy::Overwrite, true),
    ] {
        let project = TempDir::new().unwrap();
        let path = project.path().join(".kimi-code/mcp.json");
        if has_existing {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, existing).unwrap();
        }
        let generator = McpGenerator::new(
            servers
                .iter()
                .map(|(name, config)| ((*name).to_string(), (*config).clone())),
            strategy,
        );
        generator
            .generate_for_agent(McpAgent::Kimi, project.path(), false)
            .unwrap();
        let generated: serde_json::Value =
            serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        for name in servers.keys() {
            assert_eq!(generated["mcpServers"][*name], expected[*name]);
        }
        if has_existing {
            assert_eq!(generated["projectSetting"], "keep");
            if strategy == McpMergeStrategy::Merge {
                assert_eq!(generated["mcpServers"]["manual"]["type"], "sse");
            } else {
                assert!(generated["mcpServers"].get("manual").is_none());
            }
        }
    }
}
