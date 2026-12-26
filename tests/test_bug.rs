use agentsync::config::McpServerConfig;
use agentsync::mcp::{ClaudeCodeFormatter, McpFormatter};
use anyhow::Result;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

fn agentsync_bin() -> &'static str {
    env!("CARGO_BIN_EXE_agentsync")
}

fn run_agentsync(project_root: &Path, data_root: &Path, args: &[&str]) -> Output {
    Command::new(agentsync_bin())
        .current_dir(project_root)
        // These tests run concurrently. Keep the ownership journal and its
        // permission hardening out of the runner's shared local data directory.
        .env("AGENTSYNC_DATA_DIR", data_root)
        .env("AGENTSYNC_NO_UPDATE_CHECK", "1")
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("failed to run agentsync {args:?}: {error}"))
}

fn assert_success(output: &Output, context: &str) {
    assert!(
        output.status.success(),
        "{context} failed: status={:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn assert_private_ownership_store(data_root: &Path) {
    let projects = fs::read_dir(data_root.join("agentsync/mcp-ownership")).unwrap();
    assert_eq!(
        projects.count(),
        1,
        "expected only this test's ownership journal"
    );
}

fn write_apply_fixture(project_root: &Path, gitignore_enabled: bool, marker: &str) {
    fs::create_dir_all(project_root.join(".agents/claude")).unwrap();
    fs::write(project_root.join(".agents/claude/AGENTS.md"), "# Agent\n").unwrap();
    fs::write(
        project_root.join(".agents/agentsync.toml"),
        format!(
            r#"source_dir = "claude"

[gitignore]
enabled = {gitignore_enabled}
marker = "{marker}"

[agents.claude]
enabled = true

[agents.claude.targets.instructions]
source = "AGENTS.md"
destination = "AGENTS.md"
type = "symlink"
"#
        ),
    )
    .unwrap();
}

fn stale_block(marker: &str) -> String {
    format!(
        "node_modules/\n# START {marker}\n/AGENTS.md\n/AGENTS.md.bak\n/.mcp.json\n# END {marker}\ndist/\n"
    )
}

fn create_test_server() -> McpServerConfig {
    McpServerConfig {
        command: Some("new-cmd".to_string()),
        args: vec![],
        env: std::collections::BTreeMap::new(),
        url: None,
        headers: std::collections::BTreeMap::new(),
        transport_type: None,
        disabled: false,
    }
}

// Simple test to reproduce the cleanup bug
#[test]
fn test_merge_cleanup_bug() -> Result<()> {
    let temp_dir = TempDir::new().unwrap();

    // Create existing config with server1
    let existing = r#"{
        "mcpServers": {
            "server1": {
                "command": "old-cmd"
            },
            "server2": {
                "command": "old-cmd"
            }
        }
    }"#;
    fs::write(temp_dir.path().join(".mcp.json"), existing).unwrap();

    // New config only has server3 (server1 and server2 should be REMOVED)
    let new_servers = BTreeMap::from([("server3".to_string(), create_test_server())]);

    let formatter = ClaudeCodeFormatter;

    // This should call cleanup and remove server1 and server2
    let refs = new_servers.iter().map(|(k, v)| (k.as_str(), v)).collect();
    let result = formatter.cleanup_removed_servers(existing, &refs).unwrap();

    // Parse result and verify
    let parsed: serde_json::Value = serde_json::from_str(&result).unwrap();
    let mcp_servers = parsed.get("mcpServers").unwrap().as_object().unwrap();

    // server1 and server2 should be GONE, server3 should exist
    assert!(mcp_servers.get("server1").is_none());
    assert!(mcp_servers.get("server2").is_none());
    assert!(mcp_servers.get("server3").is_some());

    Ok(())
}

#[test]
fn test_apply_removes_stale_gitignore_block_when_disabled() {
    let temp_dir = TempDir::new().unwrap();
    let project_root = temp_dir.path();
    let data_dir = TempDir::new().unwrap();
    write_apply_fixture(project_root, false, "AI Agent Symlinks");
    fs::write(
        project_root.join(".gitignore"),
        stale_block("AI Agent Symlinks"),
    )
    .unwrap();

    let output = run_agentsync(project_root, data_dir.path(), &["apply"]);
    assert_success(&output, "agentsync apply");
    assert_private_ownership_store(data_dir.path());

    let gitignore = fs::read_to_string(project_root.join(".gitignore")).unwrap();
    assert_eq!(gitignore, "node_modules/\ndist/\n");
}

#[test]
fn test_apply_cleanup_is_idempotent_when_disabled() {
    let temp_dir = TempDir::new().unwrap();
    let project_root = temp_dir.path();
    let data_dir = TempDir::new().unwrap();
    write_apply_fixture(project_root, false, "AI Agent Symlinks");
    fs::write(
        project_root.join(".gitignore"),
        stale_block("AI Agent Symlinks"),
    )
    .unwrap();

    let first = run_agentsync(project_root, data_dir.path(), &["apply"]);
    assert_success(&first, "initial agentsync apply");
    assert_private_ownership_store(data_dir.path());
    let cleaned = fs::read_to_string(project_root.join(".gitignore")).unwrap();

    std::thread::sleep(std::time::Duration::from_millis(20));
    let mtime_before = fs::metadata(project_root.join(".gitignore"))
        .unwrap()
        .modified()
        .unwrap();
    let second = run_agentsync(project_root, data_dir.path(), &["apply"]);
    assert_success(&second, "repeat agentsync apply");
    assert_private_ownership_store(data_dir.path());
    let mtime_after = fs::metadata(project_root.join(".gitignore"))
        .unwrap()
        .modified()
        .unwrap();
    let current = fs::read_to_string(project_root.join(".gitignore")).unwrap();

    assert_eq!(current, cleaned);
    assert_eq!(mtime_before, mtime_after);
}

#[test]
fn test_apply_disabled_gitignore_dry_run_and_no_gitignore_variants() {
    let temp_dir = TempDir::new().unwrap();
    let project_root = temp_dir.path();
    let data_dir = TempDir::new().unwrap();
    write_apply_fixture(project_root, false, "Custom Marker");
    let original = "target/\n# START Other Marker\nkeep\n# END Other Marker\n# START Custom Marker\nremove\n# END Custom Marker\n".to_string();
    fs::write(project_root.join(".gitignore"), &original).unwrap();

    let dry_run = run_agentsync(project_root, data_dir.path(), &["apply", "--dry-run"]);
    assert_success(&dry_run, "agentsync apply --dry-run");
    assert_eq!(fs::read_dir(data_dir.path()).unwrap().count(), 0);
    let dry_run_stdout = String::from_utf8_lossy(&dry_run.stdout);
    assert!(dry_run_stdout.contains("Would remove managed .gitignore section"));
    assert_eq!(
        fs::read_to_string(project_root.join(".gitignore")).unwrap(),
        original
    );

    let no_gitignore = run_agentsync(project_root, data_dir.path(), &["apply", "--no-gitignore"]);
    assert_success(&no_gitignore, "agentsync apply --no-gitignore");
    assert_private_ownership_store(data_dir.path());
    assert_eq!(
        fs::read_to_string(project_root.join(".gitignore")).unwrap(),
        original
    );

    let dry_run_no_gitignore = run_agentsync(
        project_root,
        data_dir.path(),
        &["apply", "--dry-run", "--no-gitignore"],
    );
    assert_success(
        &dry_run_no_gitignore,
        "agentsync apply --dry-run --no-gitignore",
    );
    let dry_run_no_gitignore_stdout = String::from_utf8_lossy(&dry_run_no_gitignore.stdout);
    assert!(!dry_run_no_gitignore_stdout.contains("Would remove managed .gitignore section"));
    assert_eq!(
        fs::read_to_string(project_root.join(".gitignore")).unwrap(),
        original
    );
}

#[test]
fn test_apply_disabled_gitignore_dry_run_without_matching_block_is_silent_noop() {
    let temp_dir = TempDir::new().unwrap();
    let project_root = temp_dir.path();
    let data_dir = TempDir::new().unwrap();
    write_apply_fixture(project_root, false, "Custom Marker");
    let original = "target/\n# START Other Marker\nkeep\n# END Other Marker\n";
    fs::write(project_root.join(".gitignore"), original).unwrap();

    let output = run_agentsync(project_root, data_dir.path(), &["apply", "--dry-run"]);
    assert_success(&output, "agentsync apply --dry-run without matching block");
    assert_eq!(fs::read_dir(data_dir.path()).unwrap().count(), 0);

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("Would remove managed .gitignore section"));
    assert_eq!(
        fs::read_to_string(project_root.join(".gitignore")).unwrap(),
        original
    );
}

#[test]
fn codex_merge_preserves_unmanaged_servers_across_apply_and_rebase() -> Result<()> {
    for count in 0..=3 {
        let project = TempDir::new()?;
        let data = TempDir::new()?;
        let root = project.path();
        let run = |args: &[&str]| run_agentsync(root, data.path(), args);
        fs::create_dir_all(root.join(".agents/skills"))?;
        fs::create_dir(root.join(".codex"))?;
        let config = root.join(".agents/agentsync.toml");
        let native = root.join(".codex/config.toml");
        let base = r#"source_dir = "."
[gitignore]
enabled = false
[mcp]
enabled = true
merge_strategy = "merge"
[agents.codex]
enabled = true
[agents.codex.targets.skills]
source = "skills"
destination = ".codex/skills"
type = "symlink"
"#;
        fs::write(
            &config,
            format!("{base}[mcp_servers.shared]\ncommand = \"echo\"\n"),
        )?;
        let mut original = String::from("model = 'local'\n");
        for name in ["a", "b", "c"].iter().take(count) {
            original.push_str(&format!("[mcp_servers.{name}]\ncommand = 'echo'\n"));
        }
        fs::write(&native, &original)?;
        let inspect = run(&["inspect", "--agent", "codex"]);
        assert_success(&inspect, "inspect");
        assert_eq!(
            String::from_utf8_lossy(&inspect.stdout)
                .matches("ExistingMcpServer")
                .count(),
            count
        );
        assert_success(&run(&["apply", "--dry-run"]), "dry run");
        assert_eq!(fs::read_to_string(&native)?, original);
        assert_success(&run(&["apply"]), "first apply");
        let first = fs::read_to_string(&native)?;
        let expected = format!("{original}[mcp_servers.shared]\ncommand = 'echo'\n");
        assert_eq!(
            first.parse::<toml::Table>()?,
            expected.parse::<toml::Table>()?
        );
        assert_success(&run(&["apply"]), "repeat apply");
        assert_eq!(fs::read_to_string(&native)?, first);

        let edited = format!("{first}\n[mcp_servers.restored]\ncommand = 'manual'\n");
        fs::write(&native, &edited)?;
        let blocked = run(&["apply"]);
        assert!(!blocked.status.success());
        assert!(String::from_utf8_lossy(&blocked.stderr).contains("ownership journal"));
        assert_success(
            &run(&[
                "apply",
                "--agents",
                "codex",
                "--dry-run",
                "--rebase-mcp-journal",
            ]),
            "preview rebase",
        );
        assert_eq!(fs::read_to_string(&native)?, edited);
        assert_success(
            &run(&["apply", "--agents", "codex", "--rebase-mcp-journal"]),
            "rebase",
        );
        assert_eq!(
            fs::read_to_string(&native)?.parse::<toml::Table>()?,
            edited.parse::<toml::Table>()?
        );
        fs::write(
            &config,
            format!("{base}[mcp_servers.next]\ncommand = 'new'\n"),
        )?;
        assert_success(&run(&["apply"]), "replace managed server");
        let after = fs::read_to_string(&native)?.parse::<toml::Table>()?;
        assert_eq!(after["mcp_servers"].as_table().unwrap().len(), count + 2);
        assert_eq!(
            after["mcp_servers"]["restored"]["command"].as_str(),
            Some("manual")
        );
        assert!(after["mcp_servers"].get("shared").is_none());
        assert_eq!(
            after["mcp_servers"]["next"]["command"].as_str(),
            Some("new")
        );

        fs::write(
            &config,
            base.replace(
                "merge_strategy = \"merge\"",
                "merge_strategy = \"overwrite\"",
            ) + "[mcp_servers.next]\ncommand = 'new'\n",
        )?;
        assert_success(&run(&["apply"]), "overwrite");
        let overwritten = fs::read_to_string(&native)?.parse::<toml::Table>()?;
        assert_eq!(overwritten["model"].as_str(), Some("local"));
        assert_eq!(overwritten["mcp_servers"].as_table().unwrap().len(), 1);
        assert!(overwritten["mcp_servers"].get("next").is_some());
    }
    Ok(())
}
