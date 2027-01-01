use agentsync::apm::export;
use serde_json::json;
use std::fs;

#[test]
fn no_equivalent_targets_has_no_manifest_or_write_fingerprint() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("agentsync.toml"),
        "[agents.all]\n[agents.claude-code]\n[agents.codex]\nenabled=false",
    )
    .unwrap();
    let preview = export::run(dir.path(), None).unwrap();
    assert_eq!(
        serde_json::to_value(preview).unwrap(),
        json!({
            "schema_version": 1, "manifest": null, "mappings": [],
            "omissions": [
                {"field":"agents[0]","state":"lossy"},
                {"field":"agents[1]","state":"unsupported"},
                {"field":"agents[2].excluded","target":"codex","state":"lossy"}
            ],
            "review_sha256": null, "written": false
        })
    );
    assert!(export::run(dir.path(), Some("")).is_err());
    assert!(!dir.path().join("apm.yml").exists());
}

#[test]
fn preview_depends_only_on_portable_output_and_redacted_losses() {
    let dir = tempfile::tempdir().unwrap();
    let preview = |raw| {
        fs::write(dir.path().join("agentsync.toml"), raw).unwrap();
        serde_json::to_value(export::run(dir.path(), None).unwrap()).unwrap()
    };
    let first = preview("[agents.codex]\ndescription='CANARY'\n[agents.claude]");
    let second = preview("[agents.claude]\n[agents.codex]\ndescription='different'");
    assert_eq!(first, second);
    assert_eq!(first["review_sha256"].as_str().unwrap().len(), 64);
    assert_eq!(
        first["omissions"],
        json!([{"field":"agents[1].description","state":"unsupported","target":"codex"}])
    );
}
