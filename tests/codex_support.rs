use agentsync::config::{Config, SyncType};
use agentsync::init::{DEFAULT_CONFIG, init};
use agentsync::{Linker, SyncOptions};
use std::fs;
use tempfile::TempDir;

#[test]
fn codex_default_config_uses_native_project_paths() {
    let config: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
    let codex = &config.agents["codex"];

    assert!(!codex.targets.contains_key("instructions"));
    assert!(!codex.targets.contains_key("skills"));
    assert!(!codex.targets.contains_key("commands"));

    let agents = &codex.targets["agents"];
    assert_eq!(agents.source, "agents");
    assert_eq!(agents.destination, ".codex/agents");
    assert_eq!(agents.sync_type, SyncType::SymlinkContents);
    assert_eq!(agents.pattern.as_deref(), Some("*.toml"));
}

#[test]
#[cfg(unix)]
fn codex_syncs_project_toml_agents_and_uses_native_skills() {
    let project = TempDir::new().unwrap();
    init(project.path(), false, DEFAULT_CONFIG).unwrap();

    let agents_dir = project.path().join(".agents");
    let codex_agents_dir = agents_dir.join("agents");
    fs::create_dir_all(&codex_agents_dir).unwrap();
    fs::write(
        codex_agents_dir.join("reviewer.toml"),
        "name = \"reviewer\"\ndescription = \"Review changes.\"\ndeveloper_instructions = \"Review safely.\"\n",
    )
    .unwrap();
    fs::write(codex_agents_dir.join("README.md"), "Not a Codex agent.").unwrap();
    fs::create_dir_all(agents_dir.join("skills/review")).unwrap();
    fs::write(
        agents_dir.join("skills/review/SKILL.md"),
        "---\nname: review\ndescription: Review changes.\n---\nReview safely.",
    )
    .unwrap();

    let config_path = agents_dir.join("agentsync.toml");
    let mut config = Config::load(&config_path).unwrap();
    config.agents.retain(|name, _| name == "codex");
    let linker = Linker::new(config, config_path);
    let result = linker.sync(&SyncOptions::default()).unwrap();

    assert_eq!(result.errors, 0);
    let agent_link = project.path().join(".codex/agents/reviewer.toml");
    assert!(
        agent_link
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read_to_string(agent_link).unwrap(),
        "name = \"reviewer\"\ndescription = \"Review changes.\"\ndeveloper_instructions = \"Review safely.\"\n"
    );
    assert!(!project.path().join(".codex/agents/README.md").exists());
    assert!(!project.path().join(".codex/skills").exists());
    assert!(!project.path().join(".codex/commands").exists());
    assert!(agents_dir.join("skills/review/SKILL.md").exists());
}
