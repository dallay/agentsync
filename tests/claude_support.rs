use agentsync::config::Config;
use agentsync::init::{DEFAULT_CONFIG, init};
use agentsync::{Linker, SyncOptions};
use std::fs;
use tempfile::TempDir;

#[test]
fn claude_default_config_includes_project_agents_and_rules() {
    let config: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
    let claude_targets = &config.agents["claude"].targets;

    assert_eq!(claude_targets["agents"].source, "agents");
    assert_eq!(claude_targets["agents"].destination, ".claude/agents");
    assert_eq!(claude_targets["rules"].source, "rules");
    assert_eq!(claude_targets["rules"].destination, ".claude/rules");
}

#[test]
#[cfg(unix)]
fn claude_sync_links_subagents_and_nested_rules_to_project_paths() {
    let project = TempDir::new().unwrap();
    let agents_dir = project.path().join(".agents");
    let agent_source = agents_dir.join("agents/reviewer.md");
    let rule_source = agents_dir.join("rules/backend/style.md");
    fs::create_dir_all(agent_source.parent().unwrap()).unwrap();
    fs::create_dir_all(rule_source.parent().unwrap()).unwrap();
    fs::write(&agent_source, "---\nname: reviewer\n---\nReview changes.").unwrap();
    fs::write(&rule_source, "Use the project style.").unwrap();

    let config_path = agents_dir.join("agentsync.toml");
    fs::write(
        &config_path,
        r#"
source_dir = "."

[agents.claude]
enabled = true

[agents.claude.targets.agents]
source = "agents"
destination = ".claude/agents"
type = "symlink"

[agents.claude.targets.rules]
source = "rules"
destination = ".claude/rules"
type = "symlink"
"#,
    )
    .unwrap();

    let config = Config::load(&config_path).unwrap();
    let linker = Linker::new(config, config_path);
    let result = linker.sync(&SyncOptions::default()).unwrap();

    assert_eq!(result.errors, 0);
    for path in [".claude/agents", ".claude/rules"] {
        assert!(
            project
                .path()
                .join(path)
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }
    assert_eq!(
        fs::read_to_string(project.path().join(".claude/agents/reviewer.md")).unwrap(),
        "---\nname: reviewer\n---\nReview changes."
    );
    assert_eq!(
        fs::read_to_string(project.path().join(".claude/rules/backend/style.md")).unwrap(),
        "Use the project style."
    );
}

#[test]
fn init_creates_the_canonical_rules_directory() {
    let project = TempDir::new().unwrap();

    init(project.path(), false, DEFAULT_CONFIG).unwrap();

    assert!(project.path().join(".agents/rules").is_dir());
    assert!(project.path().join(".agents/agents").is_dir());
    assert!(fs::read_to_string(project.path().join(".agents/agentsync.toml")).is_ok());
}
