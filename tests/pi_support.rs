use agentsync::init::{DEFAULT_CONFIG, init};
use agentsync::{Config, Linker, SyncOptions};
use std::fs;
use tempfile::TempDir;

#[cfg(unix)]
#[test]
fn pi_sync_links_prompt_templates_and_extensions_to_project_paths() {
    let project = TempDir::new().unwrap();
    let agents_dir = project.path().join(".agents");
    let commands_dir = agents_dir.join("commands");
    let extensions_dir = agents_dir.join("extensions");
    let pi_dir = agents_dir.join("pi");
    fs::create_dir_all(&commands_dir).unwrap();
    fs::create_dir_all(extensions_dir.join("sample-extension")).unwrap();
    fs::create_dir_all(&pi_dir).unwrap();
    fs::write(commands_dir.join("review.md"), "review prompt").unwrap();
    fs::write(commands_dir.join("notes.txt"), "not a prompt template").unwrap();
    fs::write(pi_dir.join("SYSTEM.md"), "Project system prompt.").unwrap();
    fs::write(
        pi_dir.join("APPEND_SYSTEM.md"),
        "Additional project instructions.",
    )
    .unwrap();
    fs::write(extensions_dir.join("standalone.ts"), "export default {};\n").unwrap();
    fs::write(
        extensions_dir.join("sample-extension/index.ts"),
        "export default {};\n",
    )
    .unwrap();

    let config_path = agents_dir.join("agentsync.toml");
    fs::write(
        &config_path,
        r#"
source_dir = "."

[agents.pi]
enabled = true

[agents.pi.targets.prompts]
source = "commands"
destination = ".pi/prompts"
type = "symlink-contents"
pattern = "*.md"

[agents.pi.targets.extensions]
source = "extensions"
destination = ".pi/extensions"
type = "symlink-contents"
pattern = "*"

[agents.pi.targets.system_prompt]
source = "pi/SYSTEM.md"
destination = ".pi/SYSTEM.md"
type = "symlink"

[agents.pi.targets.append_system_prompt]
source = "pi/APPEND_SYSTEM.md"
destination = ".pi/APPEND_SYSTEM.md"
type = "symlink"
"#,
    )
    .unwrap();

    let config = Config::load(&config_path).unwrap();
    let linker = Linker::new(config, config_path);
    let result = linker.sync(&SyncOptions::default()).unwrap();

    assert_eq!(result.errors, 0);
    let prompt = project.path().join(".pi/prompts/review.md");
    assert!(prompt.symlink_metadata().unwrap().file_type().is_symlink());
    assert_eq!(fs::read_to_string(prompt).unwrap(), "review prompt");
    assert!(!project.path().join(".pi/prompts/notes.txt").exists());
    for extension in ["standalone.ts", "sample-extension"] {
        assert!(
            project
                .path()
                .join(".pi/extensions")
                .join(extension)
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }
    for (path, expected) in [
        (".pi/SYSTEM.md", "Project system prompt."),
        (".pi/APPEND_SYSTEM.md", "Additional project instructions."),
    ] {
        let destination = project.path().join(path);
        assert!(
            destination
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(destination).unwrap(), expected);
    }
}

#[test]
fn pi_default_config_uses_native_skills_and_supports_optional_system_prompts() {
    let config: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
    let pi_targets = &config.agents["pi"].targets;

    assert!(!pi_targets.contains_key("skills"));
    assert_eq!(pi_targets["system_prompt"].source, "pi/SYSTEM.md");
    assert_eq!(pi_targets["system_prompt"].destination, ".pi/SYSTEM.md");
    assert_eq!(
        pi_targets["append_system_prompt"].source,
        "pi/APPEND_SYSTEM.md"
    );
    assert_eq!(
        pi_targets["append_system_prompt"].destination,
        ".pi/APPEND_SYSTEM.md"
    );

    let project = TempDir::new().unwrap();
    init(project.path(), false, DEFAULT_CONFIG).unwrap();
    assert!(project.path().join(".agents/pi").is_dir());
}
