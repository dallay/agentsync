use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    process::{Command, Output},
};
use tempfile::{TempDir, tempdir};

const MANIFEST: &str = include_str!("fixtures/apm/manifest.yml");
const LOCK: &str = include_str!("fixtures/apm/apm.lock.yaml");
const PIN: &str = "1111111111111111111111111111111111111111";

fn project(lock: &str) -> TempDir {
    project_with_manifest(MANIFEST, lock)
}

fn project_with_manifest(manifest: &str, lock: &str) -> TempDir {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("apm.yml"), manifest).unwrap();
    fs::write(dir.path().join("apm.lock.yaml"), lock).unwrap();
    dir
}

fn run(dir: &TempDir, args: &[&str]) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(dir.path())
        .args(["apm", "inspect"])
        .args(args)
        .output()
        .unwrap();
    for stream in [&out.stdout, &out.stderr] {
        let s = String::from_utf8_lossy(stream);
        assert!(
            !s.contains("CANARY") && !s.contains("example/tools") && !s.contains("example/shared")
        );
    }
    out
}

fn report(dir: &TempDir) -> Value {
    let out = run(dir, &["--lock", "--json"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn compares_direct_and_transitive_origins_without_writes() {
    let dir = project(LOCK);
    let value = report(&dir);
    assert_eq!(value["manifest"]["schema_version"], 1);
    assert_eq!(value["lockfile_version"], "4");
    assert_eq!(value["dependencies"][0]["origin"], "direct");
    assert_eq!(value["dependencies"][0]["commit"], PIN);
    assert_eq!(
        value["dependencies"][0]["declaration"],
        "dependencies.apm[0]"
    );
    assert_eq!(value["dependencies"][1]["origin"], "transitive");
    assert_eq!(value["dependencies"][1]["parent"], 0);
    assert_eq!(value["findings"], serde_json::json!([]));
    let out = run(&dir, &["--lock", "--json"]);
    assert_eq!(out.stdout, run(&dir, &["--lock", "--json"]).stdout);
    let human = run(&dir, &["--lock"]);
    assert!(human.status.success());
    assert!(String::from_utf8(human.stdout).unwrap().contains(PIN));
    assert_eq!(
        fs::read_to_string(dir.path().join("apm.yml")).unwrap(),
        MANIFEST
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("apm.lock.yaml")).unwrap(),
        LOCK
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn reports_missing_pins_ref_skill_and_mcp_drift_without_echoing_values() {
    let lock = LOCK
        .replace(&format!("    resolved_commit: \"{PIN}\""), "")
        .replace("main", "CANARY")
        .replace("[review]", "[CANARY]")
        .replace("io.example/review", "CANARY");
    let value = report(&project(&lock));
    for code in [
        "missing-pin",
        "ref-mismatch",
        "skill-mismatch",
        "missing-mcp",
    ] {
        assert!(
            value["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == code),
            "{code}"
        );
    }
    let renamed = report(&project(
        &LOCK.replace("github.com/example/tools", "github.com/example/other"),
    ));
    for code in [
        "missing-dependency",
        "undeclared-dependency",
        "unknown-parent",
    ] {
        assert!(
            renamed["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == code),
            "{code}"
        );
    }
}

#[test]
fn trusted_digest_detects_valid_looking_tampering() {
    let digest = Sha256::digest(LOCK.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let args = ["--lock", "--json", "--lock-sha256", &digest];
    assert!(run(&project(LOCK), &args).status.success());
    let tampered = LOCK.replace("sha256:a", "sha256:b");
    let out = run(&project(&tampered), &args);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8(out.stderr).unwrap().contains("SHA-256"));
}

#[test]
fn rejects_bad_locks_but_manifest_only_stays_independent() {
    for version in ["1", "2", "4"] {
        assert_eq!(
            report(&project(&LOCK.replace("\"4\"", &format!("\"{version}\""))))["lockfile_version"],
            version
        );
    }
    for bad in [
        LOCK.replace("\"4\"", "\"3\""),
        LOCK.replace("\"4\"", "4"),
        LOCK.replace("\"4\"", "CANARY"),
        LOCK.replace("sha256:a", "sha256:Z"),
        LOCK.replace(PIN, "CANARY"),
        format!("{LOCK}\ndependencies: []"),
        "x".repeat(262145),
    ] {
        let dir = project(&bad);
        let out = run(&dir, &["--lock", "--json"]);
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        assert!(run(&dir, &["--json"]).status.success());
    }
}

#[cfg(unix)]
#[test]
fn rejects_symlinked_lock() {
    let dir = project(LOCK);
    fs::rename(dir.path().join("apm.lock.yaml"), dir.path().join("other")).unwrap();
    std::os::unix::fs::symlink("other", dir.path().join("apm.lock.yaml")).unwrap();
    assert_eq!(run(&dir, &["--lock"]).status.code(), Some(1));
}

#[test]
fn separates_hosts_virtual_paths_dev_groups_and_immutable_refs() {
    let dir = project(
        &LOCK
            .replace("github.com/example/tools", "gitlab.com/example/tools")
            .replace(
                "resolved_by: example/tools",
                "resolved_by: gitlab.com/example/tools",
            )
            .replace(
                "resolved_ref: main",
                "virtual_path: subdir\n    is_dev: true",
            ),
    );
    let manifest = format!(
        "name: demo\nversion: '1.0.0'\ndefault_host: gitlab.com\ndevDependencies:\n  apm:\n    - git: example/tools\n      path: subdir\n      skills: [review]\n      ref: '{PIN}'\n"
    );
    let path = dir.path().join("apm.yml");
    fs::write(&path, &manifest).unwrap();
    assert_eq!(report(&dir)["findings"], serde_json::json!([]));
    for wrong in [
        manifest.replace("gitlab.com", "github.com"),
        manifest.replace("subdir", "elsewhere"),
        manifest.replace("devDependencies", "dependencies"),
        manifest.replace(PIN, &"3".repeat(40)),
    ] {
        fs::write(&path, wrong).unwrap();
        assert!(!report(&dir)["findings"].as_array().unwrap().is_empty());
    }
}

#[test]
fn matches_scp_sources_and_inline_virtual_paths() {
    for (source, lock_entry) in [
        (
            "git@gitlab.com:example/tools.git",
            "repo_url: example/tools\n    host: gitlab.com",
        ),
        (
            "github.com/example/tools/skills/review",
            "repo_url: example/tools\n    virtual_path: skills/review",
        ),
    ] {
        let manifest =
            format!("name: demo\nversion: '1.0.0'\ndependencies:\n  apm:\n    - '{source}'\n");
        let lock = format!(
            "lockfile_version: '4'\ndependencies:\n  - {lock_entry}\n    resolved_commit: '{PIN}'\n    depth: 1\n"
        );
        let dir = project_with_manifest(&manifest, &lock);
        assert_eq!(report(&dir)["findings"], serde_json::json!([]), "{source}");
    }
}

#[test]
fn reports_conflicting_inline_and_explicit_refs() {
    let manifest = "name: demo\nversion: '1.0.0'\ndependencies:\n  apm:\n    - git: example/tools#release\n      ref: main\n      skills: [review]\n";
    let value = report(&project_with_manifest(manifest, LOCK));

    assert!(
        value["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["code"] == "ref-mismatch")
    );
}

#[test]
fn accepts_uppercase_commit_selectors() {
    let commit = format!("{}abcd", "abcdef".repeat(6));
    let lock = LOCK.replace(PIN, &commit);
    let manifest = format!(
        "name: demo\nversion: '1.0.0'\ndependencies:\n  apm:\n    - git: 'example/tools#{commit}'\n      ref: '{}'\n      skills: [review]\n",
        commit.to_ascii_uppercase()
    );
    let value = report(&project_with_manifest(&manifest, &lock));

    assert_eq!(value["findings"], serde_json::json!([]));
}

#[test]
fn resolves_virtual_package_parents_by_full_key() {
    let lock = LOCK
        .replacen(
            "repo_url: https://github.com/example/tools",
            "repo_url: https://github.com/example/tools\n    virtual_path: subdir",
            1,
        )
        .replace(
            "resolved_by: example/tools",
            "resolved_by: example/tools/subdir",
        );
    let manifest = "name: demo\nversion: '1.0.0'\ndependencies:\n  apm:\n    - git: example/tools\n      path: subdir\n      ref: main\n      skills: [review]\n";
    let value = report(&project_with_manifest(manifest, &lock));

    assert_eq!(value["dependencies"][1]["parent"], 0);
    assert_eq!(value["findings"], serde_json::json!([]));
}

#[test]
fn requires_explicit_lock_opt_in_and_preserves_native_files() {
    let dir = project(LOCK);
    let agents = dir.path().join(".agents");
    fs::create_dir(&agents).unwrap();
    let locks = ["agentsync.lock.json", "plugins.lock.toml"];
    for name in locks {
        fs::write(agents.join(name), "CANARY").unwrap();
    }
    assert_eq!(
        run(&dir, &["--lock-sha256", &"0".repeat(64)]).status.code(),
        Some(2)
    );
    assert_eq!(report(&dir)["digest_checked"], false);
    fs::remove_file(dir.path().join("apm.lock.yaml")).unwrap();
    assert_eq!(run(&dir, &["--lock"]).status.code(), Some(1));
    assert!(run(&dir, &["--json"]).status.success());
    for name in locks {
        assert_eq!(fs::read_to_string(agents.join(name)).unwrap(), "CANARY");
    }
}

#[test]
fn compares_local_paths_without_visiting_them() {
    let dir = project(
        r#"lockfile_version: "4"
dependencies:
  - repo_url: _local/demo
    source: local
    local_path: ./packages/CANARY
    content_hash: sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
  - repo_url: _local/worker
    source: local
    depth: 2
    resolved_by: _local/demo
    local_path: ../CANARY
"#,
    );
    let path = dir.path().join("apm.yml");
    for spec in ["./packages/CANARY", "{path: packages/CANARY}"] {
        fs::write(
            &path,
            format!("name: demo\nversion: '1.0.0'\ndependencies:\n  apm: [{spec}]\n"),
        )
        .unwrap();
        let value = report(&dir);
        assert_eq!(value["dependencies"][0]["source"], "local");
        assert_eq!(
            value["dependencies"][0]["declaration"],
            "dependencies.apm[0]"
        );
        assert_eq!(value["dependencies"][1]["parent"], 0);
        assert_eq!(
            value["findings"],
            serde_json::json!([{"field":"dependencies[1]","code":"missing-pin"}])
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}
