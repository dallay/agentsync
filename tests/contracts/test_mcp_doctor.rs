use serde_json::Value;
use std::{
    fs,
    process::{Command, Output},
};
use tempfile::TempDir;

fn run(dir: &TempDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(dir.path().join("repo"))
        .env("AGENTSYNC_DATA_DIR", dir.path().join("data"))
        .args(args)
        .output()
        .unwrap()
}
fn fixture() -> TempDir {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("repo");
    fs::create_dir_all(root.join(".agents")).unwrap();
    fs::write(
        root.join("agentsync.toml"),
        r#"
[mcp]
enabled=true
merge_strategy="merge"
[mcp_servers.tool]
command="pnpm"
args=["dlx","test"]
[agents.codex]
enabled=true
[agents.cursor]
enabled=true
"#,
    )
    .unwrap();
    let first = run(&dir, &["apply", "--offline"]);
    assert!(first.status.success(), "{first:?}");
    dir
}
fn report(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{out:?}"))
}
#[test]
fn detects_all_conflicts_and_repairs_only_verified_missing_file() {
    let dir = fixture();
    let codex = dir.path().join("repo/.codex/config.toml");
    let cursor = dir.path().join("repo/.cursor/mcp.json");
    let saved = fs::read(&cursor).unwrap();
    fs::remove_file(&cursor).unwrap();
    let edit = "[mcp_servers.tool]\ncommand='CANARY_PRIVATE'\n";
    fs::write(&codex, edit).unwrap();
    let preview = run(&dir, &["apply", "--dry-run", "--offline"]);
    assert!(!preview.status.success(), "{preview:?}");
    assert!(String::from_utf8_lossy(&preview.stderr).contains("doctor --mcp"));
    let out = run(&dir, &["doctor", "--mcp", "--json"]);
    assert!(!out.status.success());
    assert!(!format!("{out:?}").contains("CANARY_PRIVATE"));
    let rows = report(&out);
    assert_eq!(rows["checks"][0]["status"], "modified");
    assert_eq!(
        rows["checks"][0]["differing_fields"],
        serde_json::json!(["args", "command"])
    );
    assert!(String::from_utf8_lossy(&preview.stderr).contains(".cursor"));
    assert_eq!(rows["checks"][1]["status"], "missing");
    assert!(!cursor.exists());
    let fix = run(&dir, &["doctor", "--mcp", "--fix", "--json"]);
    assert!(!fix.status.success());
    assert_eq!(report(&fix)["checks"][1]["status"], "repaired");
    assert_eq!(fs::read(cursor).unwrap(), saved);
    assert_eq!(fs::read_to_string(codex).unwrap(), edit);
}
#[test]
fn codex_order_only_reconciles_and_preserves_revert() {
    let dir = fixture();
    let file = dir.path().join("repo/.codex/config.toml");
    let original = fs::read(&file).unwrap();
    let reordered = "[mcp_servers.tool]\ncommand='pnpm'\nargs=['dlx','test']\n";
    fs::write(&file, reordered).unwrap();
    let out = run(&dir, &["doctor", "--mcp", "--agents", "codex", "--json"]);
    assert_eq!(report(&out)["checks"][0]["status"], "format_only");
    assert!(
        run(&dir, &["apply", "--offline", "--dry-run"])
            .status
            .success()
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), reordered);
    for _ in 0..2 {
        let out = run(&dir, &["apply", "--offline"]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(fs::read(&file).unwrap(), original);
    }
    assert!(run(&dir, &["revert", "--agents", "codex"]).status.success());
    assert!(!file.exists());
}

#[test]
fn changed_output_cannot_restore_a_missing_file() {
    let dir = fixture();
    let file = dir.path().join("repo/.cursor/mcp.json");
    fs::remove_file(&file).unwrap();
    let config = dir.path().join("repo/agentsync.toml");
    fs::write(
        &config,
        fs::read_to_string(&config)
            .unwrap()
            .replace("pnpm", "other"),
    )
    .unwrap();
    let out = run(
        &dir,
        &["doctor", "--mcp", "--agents", "cursor", "--fix", "--json"],
    );
    assert!(!out.status.success());
    assert_eq!(report(&out)["checks"][0]["status"], "missing_changed");
    assert!(!file.exists());
}

#[test]
fn comments_invalid_files_and_changed_array_order_are_retained() {
    let dir = fixture();
    let file = dir.path().join("repo/.codex/config.toml");
    let original = fs::read_to_string(&file).unwrap();
    for edit in [
        format!("# preserve\n{original}"),
        "[broken".into(),
        "[mcp_servers.tool]\ncommand='pnpm'\nargs=['test','dlx']\n".into(),
        format!("{original}\ntrust=true\n"),
    ] {
        fs::write(&file, &edit).unwrap();
        for args in [
            &["doctor", "--mcp", "--fix"][..],
            &["apply", "--offline", "--dry-run"],
            &["apply", "--offline"],
        ] {
            let out = run(&dir, args);
            assert!(!out.status.success(), "{out:?}");
            assert_eq!(fs::read_to_string(&file).unwrap(), edit);
        }
    }
}

#[test]
fn doctor_repairs_json_whitespace_but_rejects_duplicate_keys() {
    let dir = fixture();
    let file = dir.path().join("repo/.cursor/mcp.json");
    let original = fs::read_to_string(&file).unwrap();
    fs::write(&file, format!(" {original}\n")).unwrap();
    let args = ["doctor", "--mcp", "--fix", "--agents", "cursor", "--json"];
    let out = run(&dir, &args);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(report(&out)["checks"][0]["status"], "repaired");
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    let duplicate = original.replacen('{', r#"{"mcpServers":{},"#, 1);
    fs::write(&file, &duplicate).unwrap();
    assert!(!run(&dir, &args).status.success());
    assert_eq!(fs::read_to_string(&file).unwrap(), duplicate);
}

#[test]
fn doctor_leaves_fresh_project_untracked_and_rejects_unknown_selector() {
    let dir = fixture();
    let root = dir.path().join("repo");
    fs::rename(dir.path().join("data"), dir.path().join("backup")).unwrap();
    let out = run(&dir, &["doctor", "--mcp", "--json", "--fix"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(report(&out)["checks"][0]["status"], "untracked");
    assert!(!dir.path().join("data").exists());
    assert!(
        !run(&dir, &["doctor", "--mcp", "--fix", "--agents", "oops"])
            .status
            .success()
    );
    assert!(root.join(".codex/config.toml").exists());
}

#[test]
fn corrupt_journal_blocks_repairs_without_exposing_its_contents() {
    let dir = fixture();
    let journal = fs::read_dir(dir.path().join("data/agentsync/mcp-ownership"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("ownership.json");
    fs::write(&journal, "CANARY_PRIVATE").unwrap();
    let file = dir.path().join("repo/.cursor/mcp.json");
    fs::remove_file(&file).unwrap();
    let out = run(&dir, &["doctor", "--mcp", "--fix", "--json"]);
    assert!(!out.status.success());
    assert_eq!(report(&out)["checks"][1]["status"], "journal_error");
    assert!(!format!("{out:?}").contains("CANARY_PRIVATE"));
    assert!(!file.exists());
    assert_eq!(fs::read_to_string(journal).unwrap(), "CANARY_PRIVATE");
}

#[test]
fn doctor_does_not_restore_changed_missing_kilo_destination() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("repo");
    fs::create_dir_all(root.join(".agents")).unwrap();
    fs::write(
        root.join("agentsync.toml"),
        r#"
[mcp]
enabled=true
merge_strategy="merge"
[mcp_servers.tool]
command="pnpm"
args=["dlx","test"]
[agents.kilocode]
enabled=true
"#,
    )
    .unwrap();
    fs::write(root.join("kilo.json"), "{}").unwrap();
    let file = root.join("kilo.json");
    let applied = run(&dir, &["apply", "--offline"]);
    assert!(applied.status.success(), "{applied:?}");
    assert!(file.exists());
    fs::remove_file(&file).unwrap();

    let out = run(
        &dir,
        &["doctor", "--mcp", "--agents", "kilocode", "--fix", "--json"],
    );
    assert!(!out.status.success(), "{out:?}");
    assert_eq!(report(&out)["checks"][0]["path"], "kilo.json");
    assert_eq!(report(&out)["checks"][0]["status"], "missing_changed");
    assert!(!file.exists());
    assert!(!root.join(".kilo/kilo.json").exists());
}

#[test]
fn doctor_checks_modified_cursor_file_when_no_servers_are_enabled() {
    let dir = fixture();
    let file = dir.path().join("repo/.cursor/mcp.json");
    let edited = fs::read_to_string(&file)
        .unwrap()
        .replace("\"pnpm\"", "\"private-command\"");
    fs::write(&file, edited).unwrap();

    let config = dir.path().join("repo/agentsync.toml");
    let disabled = fs::read_to_string(&config)
        .unwrap()
        .replace("command=\"pnpm\"", "command=\"pnpm\"\ndisabled=true");
    fs::write(&config, disabled).unwrap();

    let out = run(&dir, &["doctor", "--mcp", "--agents", "cursor", "--json"]);
    assert!(!out.status.success(), "{out:?}");
    assert_eq!(report(&out)["checks"][0]["status"], "modified");
}

#[cfg(unix)]
#[test]
fn doctor_does_not_follow_symlinked_destination() {
    let dir = fixture();
    let file = dir.path().join("repo/.cursor/mcp.json");
    let other = dir.path().join("other.json");
    fs::rename(&file, &other).unwrap();
    let text = format!(" {}\n", fs::read_to_string(&other).unwrap());
    fs::write(&other, &text).unwrap();
    std::os::unix::fs::symlink(&other, &file).unwrap();
    let out = run(&dir, &["doctor", "--mcp", "--fix", "--json"]);
    assert!(!out.status.success());
    assert_eq!(report(&out)["checks"][1]["status"], "unverified");
    assert!(file.is_symlink());
    assert_eq!(fs::read_to_string(other).unwrap(), text);
}
