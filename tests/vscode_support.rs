use agentsync::config::{Config, SyncType};
use agentsync::init::{DEFAULT_CONFIG, init};
use agentsync::{Linker, SyncOptions};
use std::fs;
use tempfile::TempDir;

#[test]
fn copilot_default_config_uses_native_workspace_paths_and_suffixes() {
    let config: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
    let targets = &config.agents["copilot"].targets;

    assert_eq!(targets["instructions"].source, "AGENTS.md");
    assert_eq!(
        targets["instructions"].destination,
        ".github/copilot-instructions.md"
    );
    assert_eq!(targets["rules"].source, "rules");
    assert_eq!(targets["rules"].destination, ".github/instructions");
    assert_eq!(targets["rules"].sync_type, SyncType::SymlinkContents);
    assert_eq!(
        targets["rules"].pattern.as_deref(),
        Some("*.instructions.md")
    );
    assert_eq!(targets["agents"].source, "agents");
    assert_eq!(targets["agents"].destination, ".github/agents");
    assert_eq!(targets["agents"].sync_type, SyncType::SymlinkContents);
    assert_eq!(targets["agents"].pattern.as_deref(), Some("*.agent.md"));
    assert_eq!(targets["commands"].source, "commands");
    assert_eq!(targets["commands"].destination, ".github/prompts");
    assert_eq!(targets["commands"].sync_type, SyncType::SymlinkContents);
    assert_eq!(targets["commands"].pattern.as_deref(), Some("*.prompt.md"));
    assert!(!targets.contains_key("skills"));
}

#[test]
#[cfg(unix)]
fn copilot_syncs_native_files_without_redundant_skills() {
    let project = TempDir::new().unwrap();
    init(project.path(), false, DEFAULT_CONFIG).unwrap();

    let agents_dir = project.path().join(".agents");
    fs::create_dir_all(agents_dir.join("rules")).unwrap();
    fs::write(
        agents_dir.join("rules/tests.instructions.md"),
        "---\napplyTo: 'tests/**'\n---\nUse the project test conventions.",
    )
    .unwrap();
    fs::write(
        agents_dir.join("rules/ignored.md"),
        "Not a Copilot instruction file",
    )
    .unwrap();
    fs::create_dir_all(agents_dir.join("agents")).unwrap();
    fs::write(
        agents_dir.join("agents/reviewer.agent.md"),
        "---\nname: reviewer\ndescription: Review changes.\n---\nReview safely.",
    )
    .unwrap();
    fs::write(agents_dir.join("agents/ignored.md"), "Not a Copilot agent").unwrap();
    fs::create_dir_all(agents_dir.join("commands")).unwrap();
    fs::write(
        agents_dir.join("commands/review.prompt.md"),
        "Review the changes for correctness.",
    )
    .unwrap();
    fs::write(
        agents_dir.join("commands/ignored.md"),
        "Not a Copilot prompt",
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
        .retain(|name, _| name == "copilot" || name == "root");
    let linker = Linker::new(config, config_path);
    let result = linker.sync(&SyncOptions::default()).unwrap();

    assert_eq!(result.errors, 0);
    for path in [
        ".github/copilot-instructions.md",
        ".github/instructions/tests.instructions.md",
        ".github/agents/reviewer.agent.md",
        ".github/prompts/review.prompt.md",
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
            .join(".github/instructions/ignored.md")
            .exists()
    );
    assert!(!project.path().join(".github/agents/ignored.md").exists());
    assert!(!project.path().join(".github/prompts/ignored.md").exists());
    assert!(!project.path().join(".github/skills").exists());
    assert!(agents_dir.join("skills/code-review/SKILL.md").exists());
}
