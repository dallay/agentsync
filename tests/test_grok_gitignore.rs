use std::fs;
use std::process::Command;
use tempfile::TempDir;

#[test]
fn apply_ignores_grok_project_directory_for_enabled_agent() {
    let project = TempDir::new().unwrap();
    let agents_dir = project.path().join(".agents");
    fs::create_dir_all(&agents_dir).unwrap();
    fs::write(
        agents_dir.join("agentsync.toml"),
        r#"
source_dir = "."
[gitignore]
enabled = true
[agents.grok]
enabled = true
"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(project.path())
        .env("AGENTSYNC_NO_UPDATE_CHECK", "1")
        .args(["apply"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "apply failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let gitignore = fs::read_to_string(project.path().join(".gitignore")).unwrap();
    assert!(
        gitignore.lines().any(|entry| entry == ".grok/"),
        "the managed .gitignore should contain .grok/:\n{gitignore}"
    );
}
