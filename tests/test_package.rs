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
    run_with_json(root, args, true)
}

fn run_human(root: &Path, args: &[&str]) -> Output {
    run_with_json(root, args, false)
}

fn run_with_json(root: &Path, args: &[&str], json: bool) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_agentsync"));
    command
        .args(["package"])
        .args(args)
        .arg("--project-root")
        .arg(root);
    if json {
        command.arg("--json");
    }
    let out = command.output().unwrap();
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
fn projects_apm_edges_only_between_retained_packages() {
    let dir = tempdir().unwrap();
    apm(dir.path());
    let lock = dir.path().join("apm.lock.yaml");
    let contents = fs::read_to_string(&lock).unwrap();
    fs::write(
        &lock,
        contents
            .replace("resolved_by: example/tools", "resolved_by: example/omitted")
            .replace(
                "mcp_servers:",
                "  - repo_url: example/omitted\n    depth: 0\nmcp_servers:",
            ),
    )
    .unwrap();

    let report = json(run(dir.path(), &["inspect", "--apm"]));
    let ids = report["packages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|package| package["id"].as_str().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    for edge in report["edges"].as_array().unwrap() {
        assert!(ids.contains(edge["parent"].as_str().unwrap()));
        assert!(ids.contains(edge["child"].as_str().unwrap()));
    }
}

#[test]
fn human_package_inspect_redacts_private_strings() {
    let dir = tempdir().unwrap();
    apm(dir.path());

    let out = run_human(dir.path(), &["inspect", "--apm"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!out.stdout.is_empty());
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

#[test]
fn native_inspection_without_selected_plugins_does_not_require_plugin_lock() {
    let dir = tempdir().unwrap();
    fs::create_dir(dir.path().join(".agents")).unwrap();
    EnvLock::default().save(dir.path()).unwrap();

    let report = json(run(dir.path(), &["inspect"]));
    assert_eq!(report["packages"], serde_json::json!([]));
}

#[test]
fn native_inspection_with_selected_plugin_requires_plugin_lock() {
    let dir = tempdir().unwrap();
    native(dir.path());
    fs::remove_file(dir.path().join(".agents/plugins.lock.toml")).unwrap();

    let out = run(dir.path(), &["inspect"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
}

#[test]
fn apm_package_ids_distinguish_development_dependencies() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("apm.yml"),
        "name: demo\nversion: '1.0.0'\ndependencies:\n  apm:\n    - git: example/tools\n      ref: main\ndevDependencies:\n  apm:\n    - git: example/tools\n      ref: main\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("apm.lock.yaml"),
        "lockfile_version: '4'\ndependencies:\n  - repo_url: example/tools\n    resolved_ref: main\n    resolved_commit: '1111111111111111111111111111111111111111'\n    depth: 1\n  - repo_url: example/tools\n    resolved_ref: main\n    resolved_commit: '1111111111111111111111111111111111111111'\n    depth: 1\n    is_dev: true\n",
    )
    .unwrap();

    let report = json(run(dir.path(), &["inspect", "--apm"]));
    let packages = report["packages"].as_array().unwrap();
    assert_eq!(packages.len(), 2);
    assert_ne!(packages[0]["id"], packages[1]["id"]);
}

#[test]
fn plans_shared_dependencies_once_before_both_parents() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("apm.yml"),
        "name: demo\nversion: '1.0.0'\ndependencies: {apm: [example/a, example/b]}\n",
    )
    .unwrap();
    let rows = [
        "- {repo_url: example/a, resolved_commit: '1111111111111111111111111111111111111111'}",
        "- {repo_url: example/b, resolved_commit: '2222222222222222222222222222222222222222'}",
        "- {repo_url: example/shared, resolved_commit: '3333333333333333333333333333333333333333', depth: 2, resolved_by: example/a}",
        "- {repo_url: example/shared, resolved_commit: '3333333333333333333333333333333333333333', depth: 2, resolved_by: example/b}",
    ];
    let lock = root.join("apm.lock.yaml");
    let write = |entries: &[&str]| {
        fs::write(
            &lock,
            format!(
                "lockfile_version: '1'\ndependencies:\n{}\n",
                entries.join("\n")
            ),
        )
        .unwrap()
    };
    write(&rows);
    let args = ["plan", "--apm"];
    let first = run(root, &args);
    let reversed = [rows[3], rows[2], rows[1], rows[0]];
    write(&reversed);
    assert_eq!(first.stdout, run(root, &args).stdout);
    let plan = json(first);
    assert_eq!(plan["order"].as_array().unwrap().len(), 3);
    let inventory = json(run(root, &["inspect", "--apm"]));
    for edge in inventory["edges"].as_array().unwrap() {
        assert_eq!(edge["child"], plan["order"][0]);
    }
    let bad = rows[3].replace('3', "4");
    write(&[rows[0], rows[1], rows[2], &bad]);
    let rejected = run(root, &args);
    assert_eq!(rejected.status.code(), Some(1));
    assert!(rejected.stdout.is_empty());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("Conflicting"));
}

#[test]
fn offline_plan_never_fills_missing_receipts() {
    let dir = tempdir().unwrap();
    native(dir.path());
    assert_eq!(
        json(run(dir.path(), &["plan"]))["order"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    fs::remove_file(dir.path().join(".agents/plugins.lock.toml")).unwrap();
    assert_eq!(run(dir.path(), &["plan"]).status.code(), Some(1));
    assert!(!dir.path().join(".agents/plugins.lock.toml").exists());
}

#[test]
fn rejects_incompatible_or_unsupported_locked_constraints_without_leaking_input() {
    let dir = tempdir().unwrap();
    apm(dir.path());
    let path = dir.path().join("apm.lock.yaml");
    let original = fs::read_to_string(&path).unwrap();
    for (req, ok) in [
        ("^1.0.0", true),
        ("1.2.0", true),
        ("1.1.0", false),
        ("~2.0", false),
        ("CANARY", false),
    ] {
        fs::write(
            &path,
            original.replace(
                "depth: 2",
                &format!("depth: 2\n    version: '1.2.0'\n    constraint: '{req}'"),
            ),
        )
        .unwrap();
        let out = run(dir.path(), &["plan", "--apm"]);
        assert_eq!(out.status.success(), ok);
        if !ok {
            assert!(out.stdout.is_empty());
        }
    }
}
