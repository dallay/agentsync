use agentsync::lock::EnvLock;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

fn lock(root: &Path, args: &[&str]) -> Output {
    let cwd = TempDir::new().unwrap();
    // A valid but unrelated project must never be selected over --project-root.
    fs::write(cwd.path().join("agentsync.toml"), "").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(cwd.path())
        .arg("lock")
        .args(args)
        .arg("--project-root")
        .arg(root)
        .output()
        .unwrap();
    assert!(!EnvLock::lockfile_path(cwd.path()).exists());
    result
}

fn fixture() -> TempDir {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join(".agents/profiles")).unwrap();
    fs::write(
        root.join("agentsync.toml"),
        "[profiles]\nactive = ['dev']\n[agents.codex]\nenabled = true\n",
    )
    .unwrap();
    fs::write(
        root.join(".agents/profiles/dev.toml"),
        "schema_version = 1\n[mcp_servers.extra]\ncommand = 'echo'\n",
    )
    .unwrap();
    dir
}

#[test]
fn lock_uses_selected_project_and_profiles_without_materialized_targets() {
    let a = fixture();
    let b = fixture();
    for dir in [&a, &b] {
        let out = lock(dir.path(), &["generate"]);
        assert!(out.status.success(), "{out:?}");
        let verify = lock(dir.path(), &["verify", "--offline", "--fail-on-drift"]);
        assert!(verify.status.success(), "{verify:?}");
    }
    let path = EnvLock::lockfile_path(a.path());
    let bytes = fs::read_to_string(&path).unwrap();
    assert_eq!(
        bytes,
        fs::read_to_string(EnvLock::lockfile_path(b.path())).unwrap()
    );
    assert!(bytes.contains("\"agentsync.toml\""));
    assert!(bytes.contains(".agents/profiles/dev.toml"));
    assert!(bytes.contains("mcp_servers/extra"));
    assert!(bytes.contains("adapters/v1/codex"));
    fs::write(a.path().join("agentsync.toml"), "[profiles]\nactive = []\n").unwrap();
    let drift = lock(a.path(), &["verify", "--offline", "--fail-on-drift"]);
    assert_eq!(drift.status.code(), Some(1));
    let report = String::from_utf8_lossy(&drift.stdout);
    assert!(report.contains("agentsync.toml") && report.contains("mcp_servers/extra"));
    assert_eq!(fs::read_to_string(path).unwrap(), bytes);
}

#[test]
fn lock_rejects_unknown_schemas_without_rewriting() {
    let dir = fixture();
    let path = EnvLock::lockfile_path(dir.path());
    let body = r#"{"schema_version":999,"entries":{},"total":0}"#;
    fs::write(&path, body).unwrap();
    let output = lock(dir.path(), &["verify"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("schema"));
    assert_eq!(fs::read_to_string(path).unwrap(), body);
}

#[cfg(unix)]
#[test]
fn lock_rejects_symlink_destination_without_touching_original() {
    let dir = fixture();
    let target = dir.path().join("unmanaged");
    fs::write(&target, "keep").unwrap();
    std::os::unix::fs::symlink(&target, EnvLock::lockfile_path(dir.path())).unwrap();
    for command in ["generate", "verify"] {
        assert!(!lock(dir.path(), &[command]).status.success());
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
    }
}

#[test]
fn lock_ignores_install_times_and_marks_missing_registered_skills() {
    let dir = fixture();
    let skills = dir.path().join(".agents/skills");
    fs::create_dir_all(skills.join("demo")).unwrap();
    let manifest = skills.join("demo/SKILL.md");
    fs::write(&manifest, "# local").unwrap();
    let install = |time: &str| {
        let reg = serde_json::json!({"schemaVersion":1,"last_updated":time,"skills":{
            "demo":{"source":"/private/CANARY_LOCAL_SOURCE","installedAt":time}
        }});
        fs::write(skills.join("registry.json"), reg.to_string()).unwrap();
    };
    install("yesterday");
    let out = lock(dir.path(), &["generate"]);
    assert!(out.status.success(), "{out:?}");
    let body = fs::read_to_string(EnvLock::lockfile_path(dir.path())).unwrap();
    assert!(body.contains("skill-origins/local/demo"));
    assert!(!body.contains("CANARY_LOCAL_SOURCE"));
    install("today");
    assert!(
        lock(dir.path(), &["verify", "--fail-on-drift"])
            .status
            .success()
    );
    fs::remove_file(manifest).unwrap();
    let missing = lock(dir.path(), &["generate"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("demo"));
    assert_eq!(
        body,
        fs::read_to_string(EnvLock::lockfile_path(dir.path())).unwrap()
    );
}

#[test]
fn lock_migration_is_explicit_and_unpinned_sources_are_never_printed() {
    let dir = fixture();
    let path = EnvLock::lockfile_path(dir.path());
    let old = r#"{"schema_version":1,"entries":{},"total":0}"#;
    fs::write(&path, old).unwrap();
    let output = lock(dir.path(), &["verify"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("lock generate"));
    assert_eq!(fs::read_to_string(&path).unwrap(), old);
    let skills = dir.path().join(".agents/skills");
    fs::create_dir_all(skills.join("remote")).unwrap();
    fs::write(skills.join("remote/SKILL.md"), "# remote").unwrap();
    fs::write(skills.join("registry.json"), r#"{"schemaVersion":1,"skills":{"remote":{"source":"https://example.invalid/path?token=CANARY_REMOTE"}}}"#).unwrap();
    let generate = lock(dir.path(), &["generate"]);
    assert!(!generate.status.success());
    assert!(String::from_utf8_lossy(&generate.stderr).contains("unpinned remote skill"));
    for stream in [&generate.stdout, &generate.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains("CANARY_REMOTE"));
    }
    assert_eq!(fs::read_to_string(path).unwrap(), old);
}
