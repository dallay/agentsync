use agentsync::config::{Config, SyncType};
use agentsync::init::{DEFAULT_CONFIG, init};
use agentsync::{Linker, SyncOptions};
use std::fs;
use tempfile::TempDir;

#[test]
fn gemini_default_config_uses_native_project_paths() {
    let config: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
    let targets = &config.agents["gemini"].targets;

    assert_eq!(targets["instructions"].destination, "GEMINI.md");
    assert_eq!(targets["agents"].source, "agents");
    assert_eq!(targets["agents"].destination, ".gemini/agents");
    assert_eq!(targets["agents"].sync_type, SyncType::SymlinkContents);
    assert_eq!(targets["agents"].pattern.as_deref(), Some("*.md"));
    assert_eq!(targets["commands"].source, ".agents/commands");
    assert_eq!(
        targets["commands"].destination,
        ".gemini/commands/{relative_path}/{file_name}"
    );
    assert_eq!(targets["commands"].sync_type, SyncType::NestedGlob);
    assert_eq!(targets["commands"].pattern.as_deref(), Some("**/*.toml"));
    assert!(!targets.contains_key("skills"));
}

#[test]
#[cfg(unix)]
fn gemini_syncs_project_subagents_and_nested_toml_commands() {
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
        agents_dir.join("commands/status.toml"),
        "description = \"Show status\"\nprompt = \"Summarize the project status.\"\n",
    )
    .unwrap();
    fs::write(
        agents_dir.join("commands/review/security.toml"),
        "description = \"Security review\"\nprompt = \"Review {{args}} for security issues.\"\n",
    )
    .unwrap();
    fs::write(
        agents_dir.join("commands/review/README.md"),
        "This is not a Gemini command.",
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
    config.agents.retain(|name, _| name == "gemini");
    let linker = Linker::new(config, config_path);
    let result = linker.sync(&SyncOptions::default()).unwrap();

    assert_eq!(result.errors, 0);
    for path in [
        "GEMINI.md",
        ".gemini/agents/reviewer.md",
        ".gemini/commands/status.toml",
        ".gemini/commands/review/security.toml",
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
    assert_eq!(
        fs::read_to_string(project.path().join(".gemini/agents/reviewer.md")).unwrap(),
        "---\nname: reviewer\ndescription: Review changes.\n---\nReview safely."
    );
    assert!(
        !project
            .path()
            .join(".gemini/commands/review/README.md")
            .exists()
    );
    assert!(!project.path().join(".gemini/skills").exists());
    assert!(agents_dir.join("skills/code-review/SKILL.md").exists());
}
