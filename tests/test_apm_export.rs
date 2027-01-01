use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;

fn run(root: &Path, args: &[&str]) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .args(["apm", "export", "--project-root"])
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    for stream in [&output.stdout, &output.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains("CANARY"));
    }
    output
}

fn preview(root: &Path) -> Value {
    let out = run(root, &["--json"]);
    assert!(out.status.success(), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn preview_redacts_losses_and_round_trips_only_selected_targets() {
    let project = tempdir().unwrap();
    let root = project.path();
    fs::create_dir(root.join(".agents")).unwrap();
    fs::write(
        root.join(".agents/agentsync.toml"),
        include_str!("fixtures/apm/export.toml"),
    )
    .unwrap();
    fs::write(root.join("agentsync.toml"), "[agents.pi]").unwrap();
    let report = preview(root);
    assert_eq!(report, preview(root));
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["written"], false);
    assert_eq!(
        report["manifest"],
        "name: agentsync-export\nversion: \"0.1.0\"\ntargets:\n  - claude\n  - codex\n"
    );
    for (field, state) in [
        ("source_dir", "unsupported"),
        ("default_agents", "lossy"),
        ("mcp_servers", "approval-required"),
        ("plugins", "approval-required"),
        ("unknown", "unsupported"),
        ("agents[2].description", "unsupported"),
        ("agents[2].targets", "lossy"),
    ] {
        assert!(
            report["omissions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["field"] == field && row["state"] == state),
            "{report}"
        );
    }
    let sha = report["review_sha256"].as_str().unwrap();
    let text = run(root, &[]);
    assert!(text.status.success());
    assert!(String::from_utf8(text.stdout).unwrap().contains(sha));
    assert!(!root.join("apm.yml").exists());
    let write = run(root, &["--write", sha, "--json"]);
    assert!(write.status.success(), "{write:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&write.stdout).unwrap()["written"],
        true
    );
    assert_eq!(
        fs::read_to_string(root.join("apm.yml")).unwrap(),
        report["manifest"]
    );
    let roundtrip = agentsync::apm::inspect(root).unwrap();
    assert_eq!(
        serde_json::to_value(roundtrip).unwrap()["mappings"],
        report["mappings"]
    );
    assert!(!run(root, &["--write", sha]).status.success());
}

#[test]
fn changed_losses_refuse_stale_review_and_existing_files_are_preserved() {
    let project = tempdir().unwrap();
    let root = project.path();
    let config = root.join("agentsync.toml");
    fs::write(&config, "[agents.codex]").unwrap();
    let report = preview(root);
    fs::write(&config, "[agents.codex]\n[mcp]").unwrap();
    assert!(
        !run(
            root,
            &["--write", report["review_sha256"].as_str().unwrap()]
        )
        .status
        .success()
    );
    assert!(!root.join("apm.yml").exists());
    fs::write(root.join("apm.yml"), "CANARY").unwrap();
    assert!(
        !run(
            root,
            &["--write", preview(root)["review_sha256"].as_str().unwrap()]
        )
        .status
        .success()
    );
    assert_eq!(fs::read_to_string(root.join("apm.yml")).unwrap(), "CANARY");
}

#[test]
fn invalid_config_or_no_portable_target_never_writes() {
    let project = tempdir().unwrap();
    for config in [
        "CANARY = [",
        "[agents.CANARY]",
        "[agents.claude]\nenabled=false",
    ] {
        fs::write(project.path().join("agentsync.toml"), config).unwrap();
        assert!(
            !run(project.path(), &["--write", "invalid"])
                .status
                .success()
        );
        assert!(!project.path().join("apm.yml").exists());
    }
}

#[cfg(unix)]
#[test]
fn refuses_linked_inputs_and_dangling_output() {
    use std::os::unix::fs::symlink;
    let project = tempdir().unwrap();
    let root = project.path();
    fs::write(root.join("agentsync.toml"), "[agents.codex]").unwrap();
    let report = preview(root);
    symlink("CANARY", root.join("apm.yml")).unwrap();
    assert!(
        !run(
            root,
            &["--write", report["review_sha256"].as_str().unwrap()]
        )
        .status
        .success()
    );
    assert!(!root.join("CANARY").exists());
    symlink(".", root.join(".agents")).unwrap();
    assert!(!run(root, &["--json"]).status.success());
}
