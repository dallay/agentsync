use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;

fn inspect(root: &Path) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(root)
        .args(["apm", "inspect", "--json"])
        .output()
        .unwrap();
    for stream in [&output.stdout, &output.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains("CANARY"));
    }
    output
}

#[test]
fn offline_manifest_report_is_stable_and_read_only() {
    let root = tempdir().unwrap();
    let fixture = include_str!("fixtures/apm/manifest.yml");
    let path = root.path().join("apm.yml");
    fs::write(&path, fixture).unwrap();
    let first = inspect(root.path());
    assert!(first.status.success(), "{:?}", first.stderr);
    assert_eq!(first.stdout, inspect(root.path()).stdout);
    let value: Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(value["schema_version"], 1);
    let rows = value["mappings"].as_array().unwrap();
    for (field, state) in [
        ("targets[0]", "equivalent"),
        ("targets[1]", "equivalent"),
        ("targets[2]", "unsupported"),
        ("dependencies.apm[0].git", "approval-required"),
        ("dependencies.apm[0].ref", "lossy"),
        ("dependencies.apm[0].skills[0]", "lossy"),
        ("dependencies.mcp[0]", "approval-required"),
        ("scripts", "unsupported"),
        ("unknown", "unsupported"),
    ] {
        assert!(
            rows.iter()
                .any(|r| r["field"] == field && r["state"] == state),
            "{field}"
        );
    }
    assert_eq!(fs::read_to_string(path).unwrap(), fixture);
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn rejects_ambiguous_malformed_and_unsafe_input() {
    let root = tempdir().unwrap();
    for extra in [
        "name: CANARY",
        "targets: [CANARY",
        "target: claude\ntargets: [codex]",
        "dependencies: {apm: [{git: example/a, git: CANARY}]}",
        "dependencies: {apm: [{path: ../CANARY}]}",
        "dependencies: {apm: [{git: ../CANARY}]}",
        "dependencies: {apm: [{git: a/b, id: CANARY}]}",
        "dependencies: {apm: [{path: ~/CANARY}]}",
        "dependencies: {apm: [{git: 'https://example.net/../CANARY'}]}",
        "dependencies: {apm: [{git: example/a, skills: ['..\\CANARY']}]}",
        "dependencies: {apm: [{path: 'C:/CANARY'}]}",
        "dependencies: {mcp: [{name: demo, cwd: /CANARY}]}",
        "dependencies: {apm: ['../CANARY']}",
        "x-example: &anchor [CANARY]\nx-alias: *anchor",
        "---\nname: CANARY",
        &format!("note: {}", "x".repeat(262144)),
    ] {
        fs::write(
            root.path().join("apm.yml"),
            format!("name: demo\nversion: '1.0.0'\n{extra}\n"),
        )
        .unwrap();
        let out = inspect(root.path());
        assert_eq!(out.status.code(), Some(1), "{extra:.80}");
        assert!(out.stdout.is_empty());
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn rejects_manifest_fifo_without_waiting_for_a_writer() {
    use rustix::fs::{CWD, Mode, mkfifoat};
    use std::time::{Duration, Instant};

    let root = tempdir().unwrap();
    mkfifoat(CWD, root.path().join("apm.yml"), Mode::RUSR | Mode::WUSR).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(root.path())
        .args(["apm", "inspect", "--json"])
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("inspection blocked on a FIFO without a writer");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Expected a regular apm.yml"));
}

#[cfg(unix)]
#[test]
fn refuses_manifest_symlinks() {
    let root = tempdir().unwrap();
    fs::write(root.path().join("other"), "name: demo\nversion: '1.0.0'").unwrap();
    std::os::unix::fs::symlink("other", root.path().join("apm.yml")).unwrap();
    assert_eq!(inspect(root.path()).status.code(), Some(1));
}

#[test]
fn human_output_uses_safe_labels_and_explicit_root() {
    let root = tempdir().unwrap();
    fs::write(root.path().join("apm.yml"), "name: CANARY\nversion: '1.0.0'\ntargets: all\nhooks: [CANARY]\ndevDependencies: {apm: [example/demo], mcp: [CANARY]}\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .args(["apm", "inspect", "--project-root"])
        .arg(root.path())
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(out.stderr.is_empty());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("targets[0] lossy"));
    assert!(stdout.contains("hooks unsupported"));
    assert!(stdout.contains("devDependencies.apm[0] approval-required"));
    assert!(stdout.contains("devDependencies.mcp[0] approval-required"));
    assert!(!stdout.contains("CANARY"));
}
