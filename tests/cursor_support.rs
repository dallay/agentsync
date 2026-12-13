use agentsync::config::{Config, SyncType};
use agentsync::init::{DEFAULT_CONFIG, init};
use agentsync::{Linker, SyncOptions};
use std::fs;
use tempfile::TempDir;

#[test]
fn cursor_default_config_uses_native_workspace_paths() {
    let config: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
    let targets = &config.agents["cursor"].targets;

    assert_eq!(targets["rules"].source, "rules");
    assert_eq!(targets["rules"].destination, ".cursor/rules");
    assert_eq!(targets["rules"].sync_type, SyncType::SymlinkContents);
    assert_eq!(targets["rules"].pattern.as_deref(), Some("*.mdc"));
    assert_eq!(targets["agents"].source, "agents");
    assert_eq!(targets["agents"].destination, ".cursor/agents");
    assert_eq!(targets["agents"].sync_type, SyncType::SymlinkContents);
    assert_eq!(targets["agents"].pattern.as_deref(), Some("*.md"));
    assert_eq!(targets["commands"].source, "commands");
    assert_eq!(targets["commands"].destination, ".cursor/commands");
    assert_eq!(targets["commands"].sync_type, SyncType::SymlinkContents);
    assert_eq!(targets["commands"].pattern.as_deref(), Some("*.md"));
    assert!(!targets.contains_key("skills"));
    assert!(!targets.contains_key("instructions"));
}

#[test]
#[cfg(unix)]
fn cursor_syncs_rules_commands_and_custom_agents_without_redundant_resources() {
    let project = TempDir::new().unwrap();
    init(project.path(), false, DEFAULT_CONFIG).unwrap();

    let agents_dir = project.path().join(".agents");
    fs::write(agents_dir.join("AGENTS.md"), "Project instructions.").unwrap();
    fs::create_dir_all(agents_dir.join("rules")).unwrap();
    fs::write(
        agents_dir.join("rules/always.mdc"),
        "---\ndescription: Project conventions\nalwaysApply: true\n---\nFollow project conventions.",
    )
    .unwrap();
    fs::write(
        agents_dir.join("rules/not-a-cursor-rule.md"),
        "Ignored by Cursor.",
    )
    .unwrap();
    fs::create_dir_all(agents_dir.join("agents")).unwrap();
    fs::write(
        agents_dir.join("agents/reviewer.md"),
        "---\nname: reviewer\ndescription: Review changes.\n---\nReview safely.",
    )
    .unwrap();
    fs::create_dir_all(agents_dir.join("commands")).unwrap();
    fs::write(
        agents_dir.join("commands/security.md"),
        "Review the changes for security issues.",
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
        .retain(|name, _| name == "cursor" || name == "root");
    let linker = Linker::new(config, config_path);
    let result = linker.sync(&SyncOptions::default()).unwrap();

    assert_eq!(result.errors, 0);
    for path in [
        "AGENTS.md",
        ".cursor/rules/always.mdc",
        ".cursor/agents/reviewer.md",
        ".cursor/commands/security.md",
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
        !project
            .path()
            .join(".cursor/rules/not-a-cursor-rule.md")
            .exists()
    );
    assert!(!project.path().join(".cursor/skills").exists());
    assert!(agents_dir.join("skills/code-review/SKILL.md").exists());
}
