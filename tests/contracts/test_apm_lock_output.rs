use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs,
    process::{Command, Output},
};
use tempfile::TempDir;

fn project() -> TempDir {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("apm.yml"),
        include_str!("../fixtures/apm/manifest.yml"),
    )
    .unwrap();
    fs::write(
        dir.path().join("apm.lock.yaml"),
        include_str!("../fixtures/apm/apm.lock.yaml").replace(
            "https://github.com/example/tools",
            "https://github.com/example/other",
        ),
    )
    .unwrap();
    dir
}

fn run(dir: &TempDir) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(dir.path())
        .args(["apm", "inspect", "--lock", "--json"])
        .output()
        .unwrap()
}

fn keys(value: &Value) -> BTreeSet<&str> {
    value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect()
}

#[test]
fn apm_lock_json_report_obeys_versioned_contract() {
    let out = run(&project());
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();

    assert_eq!(
        keys(&report),
        BTreeSet::from([
            "schema_version",
            "manifest",
            "lockfile_version",
            "digest_checked",
            "dependencies",
            "findings",
        ])
    );
    assert_eq!(report["schema_version"], 1);
    assert!(report["manifest"]["schema_version"].is_number());
    assert!(report["manifest"]["mappings"].is_array());
    assert!(report["lockfile_version"].is_string());
    assert!(report["digest_checked"].is_boolean());

    for mapping in report["manifest"]["mappings"].as_array().unwrap() {
        assert!(mapping["field"].is_string());
        assert!(mapping["state"].is_string());
        assert!(
            mapping
                .as_object()
                .unwrap()
                .keys()
                .all(|key| ["field", "state", "target"].contains(&key.as_str()))
        );
    }

    let dependencies = report["dependencies"].as_array().unwrap();
    assert_eq!(dependencies.len(), 2);
    for dependency in dependencies {
        assert_eq!(
            keys(dependency),
            BTreeSet::from([
                "source",
                "origin",
                "depth",
                "parent",
                "declaration",
                "commit",
            ])
        );
        assert!(dependency["source"].is_string());
        assert!(dependency["origin"].is_string());
        assert!(dependency["depth"].is_number());
        assert!(dependency["parent"].is_null() || dependency["parent"].is_number());
        assert!(dependency["declaration"].is_null() || dependency["declaration"].is_string());
        assert!(dependency["commit"].is_null() || dependency["commit"].is_string());
    }

    let findings = report["findings"].as_array().unwrap();
    assert!(!findings.is_empty());
    for finding in findings {
        assert_eq!(keys(finding), BTreeSet::from(["field", "code"]));
        assert!(finding["field"].is_string());
        assert!(finding["code"].is_string());
    }
}
