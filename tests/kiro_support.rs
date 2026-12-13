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
fn kiro_default_config_uses_native_workspace_paths() {
    let config: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
    let Some(kiro) = config.agents.get("kiro") else {
        panic!("Kiro should be configured by default");
    };

    assert_eq!(kiro.targets["steering"].source, "rules");
    assert_eq!(kiro.targets["steering"].destination, ".kiro/steering");
    assert_eq!(
        kiro.targets["steering"].sync_type,
        SyncType::SymlinkContents
    );
    assert_eq!(kiro.targets["steering"].pattern.as_deref(), Some("*.md"));
    assert_eq!(kiro.targets["skills"].source, "skills");
    assert_eq!(kiro.targets["skills"].destination, ".kiro/skills");
    assert_eq!(kiro.targets["skills"].sync_type, SyncType::Symlink);
    assert_eq!(kiro.targets["agents"].destination, ".kiro/agents");
    assert_eq!(kiro.targets["agents"].pattern.as_deref(), Some("*.md"));
    assert_eq!(
        kiro.targets["agents_json"].pattern.as_deref(),
        Some("*.json")
    );
    for (target, pattern) in [
        ("workflows_json", "*.workflow.json"),
        ("workflows_yaml", "*.workflow.yaml"),
        ("workflows_yml", "*.workflow.yml"),
    ] {
        assert_eq!(kiro.targets[target].source, "workflows");
        assert_eq!(kiro.targets[target].destination, ".kiro/workflows");
        assert_eq!(kiro.targets[target].sync_type, SyncType::SymlinkContents);
        assert_eq!(kiro.targets[target].pattern.as_deref(), Some(pattern));
    }

    let repository_config: Config =
        toml::from_str(include_str!("../.agents/agentsync.toml")).unwrap();
    let repository_kiro = repository_config.agents.get("kiro").unwrap();
    for (target, pattern) in [
        ("workflows_json", "*.workflow.json"),
        ("workflows_yaml", "*.workflow.yaml"),
        ("workflows_yml", "*.workflow.yml"),
    ] {
        assert_eq!(
            repository_kiro.targets[target].pattern.as_deref(),
            Some(pattern)
        );
    }
    assert!(!kiro.targets.contains_key("commands"));
}

#[test]
#[cfg(unix)]
fn kiro_syncs_steering_skills_agents_and_workflows() {
    let project = TempDir::new().unwrap();
    init(project.path(), false, DEFAULT_CONFIG).unwrap();

    let agents_dir = project.path().join(".agents");
    assert!(agents_dir.join("workflows").is_dir());
    fs::create_dir_all(agents_dir.join("rules")).unwrap();
    fs::write(
        agents_dir.join("rules/always.md"),
        "---\ninclusion: always\n---\nFollow project conventions.",
    )
    .unwrap();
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
    fs::write(
        agents_dir.join("agents/security.json"),
        r#"{"name":"security","description":"Security reviewer","prompt":"Review safely."}"#,
    )
    .unwrap();
    fs::write(
        agents_dir.join("agents/codex-only.toml"),
        "name = 'ignored'",
    )
    .unwrap();
    fs::create_dir_all(agents_dir.join("workflows")).unwrap();
    for (name, contents) in [
        ("review.workflow.json", "{\"name\":\"review\"}"),
        ("release.workflow.yaml", "name: release"),
        ("deploy.workflow.yml", "name: deploy"),
    ] {
        fs::write(agents_dir.join("workflows").join(name), contents).unwrap();
    }
    fs::write(
        agents_dir.join("workflows/not-a-recipe.md"),
        "not a workflow",
    )
    .unwrap();

    let config_path = agents_dir.join("agentsync.toml");
    let mut config = Config::load(&config_path).unwrap();
    config
        .agents
        .retain(|name, _| name == "kiro" || name == "root");
    let linker = Linker::new(config, config_path);
    let result = linker.sync(&SyncOptions::default()).unwrap();

    assert_eq!(result.errors, 0);
    for path in [
        ".kiro/steering/always.md",
        ".kiro/agents/reviewer.md",
        ".kiro/agents/security.json",
        ".kiro/workflows/review.workflow.json",
        ".kiro/workflows/release.workflow.yaml",
        ".kiro/workflows/deploy.workflow.yml",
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
            .join(".kiro/skills")
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(!project.path().join(".kiro/agents/codex-only.toml").exists());
    assert!(
        !project
            .path()
            .join(".kiro/workflows/not-a-recipe.md")
            .exists()
    );
    assert!(!project.path().join(".kiro/commands").exists());
}

#[test]
fn kiro_mcp_merge_preserves_unmanaged_servers_and_project_settings() {
    let project = TempDir::new().unwrap();
    let config_path = project.path().join(".kiro/settings/mcp.json");
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    fs::write(
        &config_path,
        r#"{"projectSetting":"keep","mcpServers":{"manual":{"command":"manual-mcp"},"fixture":{"command":"old-mcp","disabled":true,"autoApprove":["read_file"],"disabledTools":["delete_file"],"oauthScopes":["openid"],"oauth":{"scopes":["email"]}}}}"#,
    )
    .unwrap();

    let agent = McpAgent::from_id("kiro").expect("Kiro should support MCP");
    let generator = McpGenerator::new(
        [("fixture".to_string(), test_server())],
        McpMergeStrategy::Merge,
    );
    generator
        .generate_for_agent(agent, project.path(), false)
        .unwrap();

    let generated: serde_json::Value =
        serde_json::from_slice(&fs::read(config_path).unwrap()).unwrap();
    assert_eq!(generated["projectSetting"], "keep");
    assert_eq!(generated["mcpServers"]["manual"]["command"], "manual-mcp");
    assert_eq!(generated["mcpServers"]["fixture"]["command"], "fixture-mcp");
    assert_eq!(
        generated["mcpServers"]["fixture"]["args"],
        json!(["--stdio"])
    );
    assert!(
        !generated["mcpServers"]["fixture"]["disabled"]
            .as_bool()
            .unwrap()
    );
    assert_eq!(
        generated["mcpServers"]["fixture"]["autoApprove"],
        json!(["read_file"])
    );
    assert_eq!(
        generated["mcpServers"]["fixture"]["disabledTools"],
        json!(["delete_file"])
    );
    assert_eq!(
        generated["mcpServers"]["fixture"]["oauthScopes"],
        json!(["openid"])
    );
    assert_eq!(
        generated["mcpServers"]["fixture"]["oauth"],
        json!({"scopes": ["email"]})
    );
}
