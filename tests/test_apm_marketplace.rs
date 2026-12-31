use std::process::Command;
use tempfile::TempDir;

fn agentsync() -> Command {
    Command::new(env!("CARGO_BIN_EXE_agentsync"))
}

#[test]
fn marketplace_search_help_documents_explicit_source_and_ref() {
    let output = agentsync()
        .args(["apm", "marketplace", "search", "--help"])
        .output()
        .unwrap();

    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("--source"));
    assert!(stdout.contains("--ref"));
    assert!(stdout.contains("--json"));
}

#[test]
fn marketplace_search_rejects_non_github_sources_without_writing_project_files() {
    let project = TempDir::new().unwrap();
    let output = agentsync()
        .current_dir(project.path())
        .args([
            "apm",
            "marketplace",
            "search",
            "engineering",
            "--source",
            "https://example.com/org/marketplace",
            "--ref",
            "main",
            "--json",
        ])
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("HTTPS GitHub repository URL"));
    assert_eq!(std::fs::read_dir(project.path()).unwrap().count(), 0);
}

#[test]
fn marketplace_search_does_not_echo_source_credentials() {
    let output = agentsync()
        .args([
            "apm",
            "marketplace",
            "search",
            "engineering",
            "--source",
            "https://ghp_canary@github.com/example/marketplace",
            "--ref",
            "main",
        ])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(!output.status.success());
    assert!(!stderr.contains("ghp_canary"));
}
