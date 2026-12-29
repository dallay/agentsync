use agentsync as agent_lib;
use agentsync::lock::{EnvLock, LockCategory};
#[path = "fixtures/package.rs"]
mod fixtures;
use fixtures::{apm, native};
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;

fn run(root: &Path, args: &[&str]) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .args(["package"])
        .args(args)
        .arg("--project-root")
        .arg(root)
        .arg("--json")
        .output()
        .unwrap();
    for bytes in [&out.stdout, &out.stderr] {
        let text = String::from_utf8_lossy(bytes);
        for private in [
            "CANARY",
            "example/tools",
            "example/shared",
            "io.example/review",
            "market/demo",
        ] {
            assert!(!text.contains(private));
        }
    }
    out
}

fn json(out: Output) -> Value {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn projects_apm_edges_and_selections_without_activation() {
    let dir = tempdir().unwrap();
    apm(dir.path());
    let v = json(run(dir.path(), &["inspect", "--apm"]));
    assert_eq!(v["schema_version"], 1);
    let rows = v["packages"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let direct = rows.iter().find(|r| r["direct"] == true).unwrap();
    assert_eq!(direct["skills"], 1);
    assert_eq!(direct["source"], "git");
    assert_eq!(direct["has_request"], true);
    assert_eq!(direct["pinned"], true);
    assert_eq!(v["edges"][0]["parent"], direct["id"]);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn native_requires_matching_environment_receipt() {
    let dir = tempdir().unwrap();
    native(dir.path());
    let out = json(run(dir.path(), &["inspect"]));
    assert_eq!(out["packages"][0]["skills"], 1);
    assert_eq!(out["packages"][0]["pinned"], true);
    assert!(!dir.path().join(".agents/skills").exists());
    let mut env = EnvLock::load(dir.path()).unwrap();
    env.entries.get_mut(&LockCategory::Plugin).unwrap()[0].hash = "c".repeat(64);
    env.save(dir.path()).unwrap();
    let rejected = run(dir.path(), &["inspect"]);
    assert_eq!(rejected.status.code(), Some(1));
    assert!(rejected.stdout.is_empty());
}
