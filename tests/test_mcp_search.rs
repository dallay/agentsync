use std::process::Command;

#[test]
fn short_query_fails_without_exposing_input_or_touching_project() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(dir.path())
        .args(["mcp", "search", "ZX", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["schema_version"], 1);
    assert!(report["error"].as_str().unwrap().contains("three"));
    assert!(!format!("{out:?}").contains("ZX"));
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
}

#[test]
fn search_rejects_excessive_page_counts() {
    let out = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .args(["mcp", "search", "github", "--pages", "6"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}
