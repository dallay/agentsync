use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;

fn agentsync_bin() -> &'static str {
    env!("CARGO_BIN_EXE_agentsync")
}

fn run_agentsync(project_root: &Path, args: &[&str]) -> Output {
    let data_root = project_root.parent().unwrap().join(".local-data");
    Command::new(agentsync_bin())
        .current_dir(project_root)
        .env("AGENTSYNC_DATA_DIR", &data_root)
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("failed to run agentsync {:?}: {error}", args))
}

#[test]
fn apply_rejects_conflicting_no_mcp_and_mcp_overwrite_flags() {
    let temp_dir = TempDir::new().unwrap();
    let project_root = temp_dir.path().join("project");
    fs::create_dir_all(&project_root).unwrap();

    let output = run_agentsync(&project_root, &["apply", "--no-mcp", "--mcp-overwrite"]);
    assert!(
        !output.status.success(),
        "expected clap conflict error when combining --no-mcp and --mcp-overwrite"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--no-mcp") && stderr.contains("--mcp-overwrite"),
        "expected clap conflict message naming both flags, got:\n{stderr}"
    );
}

#[test]
fn apply_no_mcp_skips_mcp_writes_and_reports_no_mcp_changes() {
    let temp_dir = TempDir::new().unwrap();
    let project_root = temp_dir.path().join("project");
    fs::create_dir_all(project_root.join(".agents")).unwrap();
    fs::write(project_root.join(".agents/AGENTS.md"), "# rules\n").unwrap();
    fs::write(
        project_root.join(".agents/agentsync.toml"),
        r#"
source_dir = "."

[mcp]
enabled = true

[mcp_servers.github]
command = "npx"
args = ["-y", "github"]

[agents.claude]
enabled = true

[agents.claude.targets.instructions]
source = "AGENTS.md"
destination = "CLAUDE.md"
type = "symlink"
"#,
    )
    .unwrap();

    let output = run_agentsync(&project_root, &["apply", "--no-mcp", "--no-gitignore"]);
    assert!(
        output.status.success(),
        "apply --no-mcp failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(project_root.join("CLAUDE.md").exists());
    assert!(!project_root.join(".mcp.json").exists());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !stdout.contains("MCP"),
        "apply --no-mcp should not report MCP phase/changes, got:\n{stdout}"
    );
}

#[test]
fn apply_mcp_overwrite_overwrites_unmanaged_servers_despite_merge_config() {
    let temp_dir = TempDir::new().unwrap();
    let project_root = temp_dir.path().join("project");
    fs::create_dir_all(project_root.join(".agents")).unwrap();
    fs::write(
        project_root.join(".agents/agentsync.toml"),
        r#"
source_dir = "."

[mcp]
enabled = true
merge_strategy = "merge"

[mcp_servers.managed]
command = "npx"
args = ["-y", "managed"]

[agents.claude]
enabled = true
"#,
    )
    .unwrap();
    fs::write(
        project_root.join(".mcp.json"),
        r#"{"mcpServers":{"unmanaged":{"command":"echo"}}}"#,
    )
    .unwrap();

    let output = run_agentsync(
        &project_root,
        &["apply", "--mcp-overwrite", "--no-gitignore"],
    );
    assert!(
        output.status.success(),
        "apply --mcp-overwrite failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let mcp_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(project_root.join(".mcp.json")).unwrap()).unwrap();
    assert!(mcp_json["mcpServers"].get("managed").is_some());
    assert!(mcp_json["mcpServers"].get("unmanaged").is_none());

    // Verify ownership journal still allows clean revert back to original file
    let revert = run_agentsync(&project_root, &["revert"]);
    assert!(
        revert.status.success(),
        "revert failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&revert.stdout),
        String::from_utf8_lossy(&revert.stderr)
    );
    let restored: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(project_root.join(".mcp.json")).unwrap()).unwrap();
    assert!(restored["mcpServers"].get("unmanaged").is_some());
    assert!(restored["mcpServers"].get("managed").is_none());
}

#[test]
fn apply_shared_path_conflict_fails_without_writing_mcp_file() {
    let temp_dir = TempDir::new().unwrap();
    let project_root = temp_dir.path().join("project");
    fs::create_dir_all(project_root.join(".agents")).unwrap();
    fs::write(
        project_root.join(".agents/agentsync.toml"),
        r#"
source_dir = "."

[mcp]
enabled = true

[mcp_servers.github]
command = "npx"
args = ["-y", "github"]

[agents.claude]
enabled = true

[agents.claude.mcp_servers.github]
args = ["-y", "github", "--claude-only"]

[agents.commandcode]
enabled = true
"#,
    )
    .unwrap();

    let output = run_agentsync(&project_root, &["apply", "--no-gitignore"]);
    assert!(
        !output.status.success(),
        "expected apply to fail on shared .mcp.json conflict"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(".mcp.json") && stderr.contains("claude") && stderr.contains("commandcode"),
        "expected conflict error naming .mcp.json, claude, and commandcode, got:\n{stderr}"
    );
    assert!(!project_root.join(".mcp.json").exists());
}

#[test]
fn apply_per_agent_enable_when_global_mcp_disabled() {
    let temp_dir = TempDir::new().unwrap();
    let project_root = temp_dir.path().join("project");
    fs::create_dir_all(project_root.join(".agents")).unwrap();
    fs::write(
        project_root.join(".agents/agentsync.toml"),
        r#"
source_dir = "."

[mcp]
enabled = false

[agents.claude]
enabled = true

[agents.claude.mcp]
enabled = true

[agents.claude.mcp_servers.local_tool]
command = "node"
args = ["tool.js"]

[agents.cursor]
enabled = true
"#,
    )
    .unwrap();

    let output = run_agentsync(&project_root, &["apply", "--no-gitignore"]);
    assert!(
        output.status.success(),
        "apply failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(project_root.join(".mcp.json").exists());
    assert!(!project_root.join(".cursor/mcp.json").exists());
    let mcp_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(project_root.join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(mcp_json["mcpServers"]["local_tool"]["command"], "node");
}
