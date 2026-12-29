//! Integration tests for per-agent MCP overrides, apply CLI flags (`--no-mcp`, `--mcp-overwrite`),
//! shared-path conflict detection, plugin collision checks, and ownership journal compatibility.

use agentsync::config::{Config, McpServerConfig};
use agentsync::{Linker, McpSyncOptions};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use tempfile::TempDir;

struct ProjectFixture(TempDir);

impl ProjectFixture {
    fn path(&self) -> PathBuf {
        self.0.path().join("project")
    }

    fn data_root(&self) -> PathBuf {
        self.0.path().join("local-data")
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_agentsync"));
        // Each fixture owns its journal and lock directories, outside the project root.
        command.env("AGENTSYNC_DATA_DIR", self.data_root());
        command
    }
}

fn setup_project(config_toml: &str) -> ProjectFixture {
    let temp = ProjectFixture(TempDir::new().unwrap());
    let agents_dir = temp.path().join(".agents");
    fs::create_dir_all(&agents_dir).unwrap();
    fs::write(agents_dir.join("AGENTS.md"), "# Agent Instructions\n").unwrap();
    fs::write(agents_dir.join("agentsync.toml"), config_toml).unwrap();
    temp
}

#[test]
fn per_agent_mcp_disabled_skips_only_that_agent() {
    let temp = setup_project(
        r#"
source_dir = "."

[mcp]
enabled = true

[mcp_servers.github]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github"]

[agents.cursor]
enabled = true
[agents.cursor.mcp]
enabled = false
[agents.cursor.targets.instructions]
source = "AGENTS.md"
destination = "CURSOR.md"
type = "symlink"

[agents.claude]
enabled = true
[agents.claude.targets.instructions]
source = "AGENTS.md"
destination = "CLAUDE.md"
type = "symlink"
"#,
    );

    let output = temp
        .command()
        .args(["apply", "--path"])
        .arg(temp.path())
        .arg("--no-gitignore")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "apply failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    // Cursor symlink was synced, but .cursor/mcp.json was skipped
    assert!(temp.path().join("CURSOR.md").exists());
    assert!(!temp.path().join(".cursor/mcp.json").exists());

    // Claude symlink and .mcp.json were generated
    assert!(temp.path().join("CLAUDE.md").exists());
    let claude_mcp: Value =
        serde_json::from_str(&fs::read_to_string(temp.path().join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(claude_mcp["mcpServers"]["github"]["command"], "npx");
}

#[test]
fn per_agent_mcp_enabled_works_when_global_mcp_disabled() {
    let temp = setup_project(
        r#"
source_dir = "."

[mcp]
enabled = false

[mcp_servers.github]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github"]

[agents.claude]
enabled = true
[agents.claude.mcp]
enabled = true

[agents.codex]
enabled = true
"#,
    );

    let output = temp
        .command()
        .args(["apply", "--path"])
        .arg(temp.path())
        .arg("--no-gitignore")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "apply failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    assert!(temp.path().join(".mcp.json").exists());
    assert!(!temp.path().join(".codex/config.toml").exists());
}

#[test]
fn per_agent_server_overrides_and_agent_only_servers_are_isolated() {
    let temp = setup_project(
        r#"
source_dir = "."

[mcp]
enabled = true

[mcp_servers.github]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github"]
env = { BASE = "from-global", OVERRIDE_ME = "global" }

[mcp_servers.filesystem]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-filesystem", "."]

[agents.codex]
enabled = true
[agents.codex.mcp_servers.github]
disabled = true

[agents.claude]
enabled = true
[agents.claude.mcp_servers.github]
args = ["-y", "@modelcontextprotocol/server-github", "--read-only"]
env = { OVERRIDE_ME = "claude", EXTRA = "claude-only" }

[agents.claude.mcp_servers.claude_only]
url = "https://mcp.example.com/sse"
type = "sse"
headers = { X-Agent = "claude" }
"#,
    );

    let output = temp
        .command()
        .args(["apply", "--path"])
        .arg(temp.path())
        .arg("--no-gitignore")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "apply failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    // Codex should have filesystem, NOT github and NOT claude_only
    let codex_toml = fs::read_to_string(temp.path().join(".codex/config.toml")).unwrap();
    let codex_doc: toml::Value = toml::from_str(&codex_toml).unwrap();
    let codex_servers = codex_doc["mcp_servers"].as_table().unwrap();
    assert!(!codex_servers.contains_key("github"));
    assert!(!codex_servers.contains_key("claude_only"));
    assert!(codex_servers.contains_key("filesystem"));

    // Claude should have customized github (args replaced, env merged) + filesystem + claude_only
    let claude_json: Value =
        serde_json::from_str(&fs::read_to_string(temp.path().join(".mcp.json")).unwrap()).unwrap();
    let claude_github = &claude_json["mcpServers"]["github"];
    assert_eq!(claude_github["command"], "npx");
    assert_eq!(
        claude_github["args"],
        serde_json::json!(["-y", "@modelcontextprotocol/server-github", "--read-only"])
    );
    assert_eq!(claude_github["env"]["BASE"], "from-global");
    assert_eq!(claude_github["env"]["OVERRIDE_ME"], "claude");
    assert_eq!(claude_github["env"]["EXTRA"], "claude-only");
    assert!(claude_json["mcpServers"]["filesystem"].is_object());
    assert_eq!(
        claude_json["mcpServers"]["claude_only"]["url"],
        "https://mcp.example.com/sse"
    );
    assert_eq!(
        claude_json["mcpServers"]["claude_only"]["headers"]["X-Agent"],
        "claude"
    );
}

#[test]
fn cli_no_mcp_skips_all_mcp_writes() {
    let temp = setup_project(
        r#"
source_dir = "."

[mcp]
enabled = true

[mcp_servers.github]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github"]

[agents.claude]
enabled = true
[agents.claude.mcp]
enabled = true
[agents.claude.targets.instructions]
source = "AGENTS.md"
destination = "CLAUDE.md"
type = "symlink"
"#,
    );

    let output = temp
        .command()
        .args(["apply", "--path"])
        .arg(temp.path())
        .args(["--no-gitignore", "--no-mcp"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "apply --no-mcp failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    assert!(temp.path().join("CLAUDE.md").exists());
    assert!(!temp.path().join(".mcp.json").exists());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !stdout.contains("MCP"),
        "expected no MCP phase output with --no-mcp, got:\n{stdout}"
    );
}

#[test]
fn cli_mcp_overwrite_replaces_unmanaged_servers_despite_merge_config() {
    let temp = setup_project(
        r#"
source_dir = "."

[mcp]
enabled = true
merge_strategy = "merge"

[mcp_servers.github]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github"]

[agents.claude]
enabled = true
[agents.claude.mcp]
merge_strategy = "merge"
"#,
    );

    // Pre-existing unmanaged server in .mcp.json
    fs::write(
        temp.path().join(".mcp.json"),
        r#"{
  "mcpServers": {
    "unmanaged_local": {
      "command": "local-tool"
    }
  }
}
"#,
    )
    .unwrap();

    let output = temp
        .command()
        .args(["apply", "--path"])
        .arg(temp.path())
        .args(["--no-gitignore", "--mcp-overwrite"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "apply --mcp-overwrite failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let claude_json: Value =
        serde_json::from_str(&fs::read_to_string(temp.path().join(".mcp.json")).unwrap()).unwrap();
    assert!(claude_json["mcpServers"]["github"].is_object());
    assert!(
        claude_json["mcpServers"].get("unmanaged_local").is_none(),
        "unmanaged server should be overwritten with --mcp-overwrite: {claude_json}"
    );
}

#[test]
fn cli_rejects_no_mcp_combined_with_mcp_overwrite() {
    let temp = setup_project(
        r#"
source_dir = "."
"#,
    );

    let output = temp
        .command()
        .args(["apply", "--path"])
        .arg(temp.path())
        .args(["--no-mcp", "--mcp-overwrite"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--no-mcp") && stderr.contains("--mcp-overwrite"),
        "expected clap conflict error, got: {stderr}"
    );
}

#[test]
fn shared_path_conflict_claude_and_commandcode_fails_before_writing() {
    let temp = setup_project(
        r#"
source_dir = "."

[mcp]
enabled = true

[mcp_servers.github]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github"]

[agents.codex]
enabled = true

[agents.claude]
enabled = true
[agents.claude.mcp_servers.github]
args = ["--claude"]

[agents.commandcode]
enabled = true
[agents.commandcode.mcp_servers.github]
args = ["--commandcode"]
"#,
    );

    let output = temp
        .command()
        .args(["apply", "--path"])
        .arg(temp.path())
        .arg("--no-gitignore")
        .output()
        .unwrap();
    assert!(
        !output.status.success(),
        "expected failure on conflicting shared path"
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("claude") && stderr.contains("commandcode") && stderr.contains(".mcp.json"),
        "error should name both agents and .mcp.json, got:\n{stderr}"
    );
    // Neither .mcp.json nor .codex/config.toml should have been written
    assert!(!temp.path().join(".mcp.json").exists());
    assert!(!temp.path().join(".codex/config.toml").exists());
}

#[test]
fn shared_path_conflict_copilot_and_vscode_merge_strategy_fails_before_writing() {
    let temp = setup_project(
        r#"
source_dir = "."

[mcp]
enabled = true
merge_strategy = "merge"

[mcp_servers.github]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github"]

[agents.copilot]
enabled = true
[agents.copilot.mcp]
merge_strategy = "overwrite"

[agents.vscode]
enabled = true
[agents.vscode.mcp]
merge_strategy = "merge"
"#,
    );

    let output = temp
        .command()
        .args(["apply", "--path"])
        .arg(temp.path())
        .arg("--no-gitignore")
        .output()
        .unwrap();
    assert!(!output.status.success());

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("copilot")
            && stderr.contains("vscode")
            && stderr.contains(".vscode/mcp.json"),
        "error should name copilot, vscode, and .vscode/mcp.json, got:\n{stderr}"
    );
    assert!(!temp.path().join(".vscode/mcp.json").exists());
}

#[test]
fn shared_path_identical_effective_overrides_succeeds() {
    let temp = setup_project(
        r#"
source_dir = "."

[mcp]
enabled = true

[mcp_servers.github]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github"]

[agents.claude]
enabled = true
[agents.claude.mcp_servers.github]
args = ["--shared"]

[agents.commandcode]
enabled = true
[agents.commandcode.mcp_servers.github]
args = ["--shared"]
"#,
    );

    let output = temp
        .command()
        .args(["apply", "--path"])
        .arg(temp.path())
        .arg("--no-gitignore")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "identical overrides on shared path should succeed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let claude_json: Value =
        serde_json::from_str(&fs::read_to_string(temp.path().join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(
        claude_json["mcpServers"]["github"]["args"],
        serde_json::json!(["--shared"])
    );
}

#[test]
fn plugin_collision_check_runs_on_per_agent_effective_servers() {
    let temp = setup_project(
        r#"
source_dir = "."

[mcp]
enabled = true

[agents.claude]
enabled = true
[agents.claude.mcp_servers.plugin_srv]
command = "node"
args = ["agent-version.js"]
"#,
    );

    let config_path = temp.path().join(".agents/agentsync.toml");
    let config = Config::load(&config_path).unwrap();
    let linker = Linker::new(config, config_path);

    let plugin_servers = BTreeMap::from([(
        "plugin_srv".to_string(),
        McpServerConfig {
            command: Some("node".to_string()),
            args: vec!["plugin-version.js".to_string()],
            env: BTreeMap::new(),
            url: None,
            headers: BTreeMap::new(),
            transport_type: None,
            disabled: false,
        },
    )]);

    let err = linker
        .sync_mcp_with_options(McpSyncOptions::default(), None, &plugin_servers)
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("MCP server collision between project configuration and plugin: plugin_srv"),
        "expected plugin collision error, got: {err}"
    );
}

#[test]
fn per_agent_mcp_apply_and_revert_preserve_ownership_journal() {
    let temp = setup_project(
        r#"
source_dir = "."

[mcp]
enabled = true
merge_strategy = "merge"

[mcp_servers.github]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github"]

[agents.claude]
enabled = true
[agents.claude.mcp_servers.github]
args = ["--claude-arg"]
"#,
    );

    let pre_existing =
        "{\n  \"mcpServers\": {\n    \"custom\": {\n      \"command\": \"echo\"\n    }\n  }\n}\n";
    fs::write(temp.path().join(".mcp.json"), pre_existing).unwrap();

    let apply_out = temp
        .command()
        .args(["apply", "--path"])
        .arg(temp.path())
        .arg("--no-gitignore")
        .output()
        .unwrap();
    assert!(
        apply_out.status.success(),
        "apply failed: {}",
        String::from_utf8_lossy(&apply_out.stderr)
    );

    let after_apply: Value =
        serde_json::from_str(&fs::read_to_string(temp.path().join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(
        after_apply["mcpServers"]["github"]["args"],
        serde_json::json!(["--claude-arg"])
    );
    assert!(after_apply["mcpServers"]["custom"].is_object());

    let ownership_root = temp.data_root().join("agentsync/mcp-ownership");
    let states = fs::read_dir(ownership_root)
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(states.len(), 1);
    assert!(states[0].path().join("ownership.json").is_file());

    let revert_out = temp
        .command()
        .args(["revert", "--path"])
        .arg(temp.path())
        .output()
        .unwrap();
    assert!(
        revert_out.status.success(),
        "revert failed: {}",
        String::from_utf8_lossy(&revert_out.stderr)
    );

    assert_eq!(
        fs::read_to_string(temp.path().join(".mcp.json")).unwrap(),
        pre_existing
    );
}
