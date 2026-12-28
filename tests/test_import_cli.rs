use agentsync::config::Config;
use serde_json::Value;
use std::fs;
use std::process::Command;
use tempfile::TempDir;

fn agentsync_cmd(project_root: &std::path::Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_agentsync"));
    cmd.current_dir(project_root)
        .args(["--log-level", "off", "import", "--project-root"])
        .arg(project_root);
    cmd
}

fn write_file(root: &std::path::Path, rel: &str, content: &str) {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

#[test]
fn import_dry_run_and_default_preview_do_not_write_to_disk() {
    let temp = TempDir::new().unwrap();
    write_file(
        temp.path(),
        ".mcp.json",
        r#"{"mcpServers":{"claude-srv":{"command":"npx","args":["-y","claude-mcp"]}}}"#,
    );
    write_file(
        temp.path(),
        ".vscode/mcp.json",
        r#"{"mcpServers":{"vscode-srv":{"command":"node","args":["v.js"]}}}"#,
    );
    write_file(
        temp.path(),
        ".cursor/mcp.json",
        r#"{"mcpServers":{"cursor-srv":{"command":"python","args":["c.py"]}}}"#,
    );
    write_file(
        temp.path(),
        ".codex/config.toml",
        r#"
[mcp_servers.codex-remote]
url = "https://codex.example.com/mcp"
[mcp_servers.codex-remote.http_headers]
Authorization = "Bearer ${CODEX_TOKEN}"
"#,
    );
    write_file(
        temp.path(),
        ".gemini/settings.json",
        r#"{"theme":"dark","mcpServers":{"gemini-srv":{"command":"gemini-mcp","trust":true}}}"#,
    );
    write_file(
        temp.path(),
        "opencode.json",
        r#"{"mcp":{"opencode-srv":{"type":"local","command":["uvx","oc-mcp"],"environment":{"MODE":"dev"},"enabled":true}}}"#,
    );

    // Default (no --apply) and explicit --dry-run must both be non-destructive
    for extra_args in [&[][..], &["--dry-run"][..]] {
        let output = agentsync_cmd(temp.path())
            .args(extra_args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        for expected in [
            "claude-srv",
            "vscode-srv",
            "cursor-srv",
            "codex-remote",
            "gemini-srv",
            "opencode-srv",
        ] {
            assert!(
                stdout.contains(expected),
                "expected '{expected}' in output:\n{stdout}"
            );
        }
        assert!(
            !temp.path().join(".agents/agentsync.toml").exists(),
            "dry-run must not create agentsync.toml"
        );
    }
}

#[test]
fn import_apply_preserves_toml_comments_and_roundtrips_config_load() {
    let temp = TempDir::new().unwrap();
    let initial_toml = r#"# Custom repo header comment
source_dir = "."

# Keep this agent comment intact
[agents.claude]
enabled = true

[agents.claude.targets.instructions]
source = "AGENTS.md"
destination = "CLAUDE.md"
type = "symlink"
"#;
    write_file(temp.path(), ".agents/agentsync.toml", initial_toml);
    write_file(temp.path(), ".agents/AGENTS.md", "# Instructions\n");
    write_file(
        temp.path(),
        ".mcp.json",
        r#"{
  "mcpServers": {
    "github": {
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-github"],
      "env": {
        "GITHUB_TOKEN": "PLAINTEXT_GH_TOKEN_CANARY"
      }
    }
  }
}"#,
    );
    write_file(
        temp.path(),
        ".codex/config.toml",
        r#"
[mcp_servers.remote]
url = "https://mcp.example.com/sse"
[mcp_servers.remote.http_headers]
Authorization = "Bearer PLAINTEXT_BEARER_CANARY"
"#,
    );

    let output = agentsync_cmd(temp.path()).arg("--apply").output().unwrap();
    assert!(output.status.success(), "{output:?}");

    let config_path = temp.path().join(".agents/agentsync.toml");
    let updated_toml = fs::read_to_string(&config_path).unwrap();

    // Comments and existing sections preserved
    assert!(updated_toml.contains("# Custom repo header comment"));
    assert!(updated_toml.contains("# Keep this agent comment intact"));
    assert!(updated_toml.contains("[agents.claude]"));

    // Plaintext secrets redacted to ${ENV_VAR} placeholders by default
    assert!(!updated_toml.contains("PLAINTEXT_GH_TOKEN_CANARY"));
    assert!(!updated_toml.contains("PLAINTEXT_BEARER_CANARY"));
    assert!(updated_toml.contains("${GITHUB_TOKEN}"));
    assert!(updated_toml.contains("Bearer ${AUTHORIZATION}"));

    // Config::load succeeds
    let loaded = Config::load(&config_path).unwrap();
    assert_eq!(loaded.mcp_servers.len(), 2);
    assert_eq!(loaded.mcp_servers["github"].command.as_deref(), Some("npx"));
    assert_eq!(
        loaded.mcp_servers["remote"].url.as_deref(),
        Some("https://mcp.example.com/sse")
    );

    // Source native MCP files must remain untouched
    assert!(temp.path().join(".mcp.json").is_file());
    assert!(temp.path().join(".codex/config.toml").is_file());

    // Subsequent `agentsync apply --dry-run --offline` succeeds
    let apply_out = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(temp.path())
        .args([
            "--log-level",
            "off",
            "apply",
            "--dry-run",
            "--offline",
            "--no-gitignore",
            "--project-root",
        ])
        .arg(temp.path())
        .output()
        .unwrap();
    assert!(apply_out.status.success(), "{apply_out:?}");
}

#[test]
fn import_dry_run_json_redacts_all_secret_canaries() {
    let temp = TempDir::new().unwrap();
    write_file(
        temp.path(),
        ".mcp.json",
        r#"{
  "mcpServers": {
    "secret-srv": {
      "command": "secret-mcp",
      "args": ["--api-key", "CANARY_ARG_SECRET_111"],
      "url": "https://user:CANARY_URL_PASS_222@mcp.example.com/sse?token=CANARY_QUERY_333",
      "env": {
        "MY_API_KEY": "CANARY_ENV_SECRET_444",
        "REF_TOKEN": "${CANARY_REF_NAME_555}"
      },
      "headers": {
        "Authorization": "Bearer CANARY_HEADER_SECRET_666"
      }
    }
  }
}"#,
    );

    let output = agentsync_cmd(temp.path())
        .args(["--dry-run", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");

    let stdout = String::from_utf8_lossy(&output.stdout);
    for canary in [
        "CANARY_ARG_SECRET_111",
        "CANARY_URL_PASS_222",
        "CANARY_QUERY_333",
        "CANARY_ENV_SECRET_444",
        "CANARY_REF_NAME_555",
        "CANARY_HEADER_SECRET_666",
    ] {
        assert!(
            !stdout.contains(canary),
            "JSON leaked canary {canary}:\n{stdout}"
        );
    }

    let parsed: Value = serde_json::from_str(&stdout).expect("valid JSON");
    assert_eq!(parsed["dry_run"], Value::Bool(true));
    assert_eq!(parsed["applied"], Value::Bool(false));
    assert_eq!(parsed["agents"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["agents"][0]["agent"], "claude");
    assert_eq!(parsed["agents"][0]["discovered"], 1);
    assert_eq!(parsed["agents"][0]["added"], 1);
    assert_eq!(parsed["added"].as_array().unwrap().len(), 1);
    assert!(!parsed["secret_warnings"].as_array().unwrap().is_empty());
}

#[test]
fn import_reports_cross_agent_collisions_and_respects_on_conflict() {
    for (strategy, expected_args) in [
        ("keep", Some(vec!["from-claude.js"])),
        ("overwrite", Some(vec!["from-cursor.js"])),
        ("skip", None),
    ] {
        let temp = TempDir::new().unwrap();
        write_file(
            temp.path(),
            ".mcp.json",
            r#"{"mcpServers":{"shared":{"command":"node","args":["from-claude.js"]}}}"#,
        );
        write_file(
            temp.path(),
            ".cursor/mcp.json",
            r#"{"mcpServers":{"shared":{"command":"node","args":["from-cursor.js"]}}}"#,
        );

        let output = agentsync_cmd(temp.path())
            .args([
                "--apply",
                "--targets",
                "claude,cursor",
                "--on-conflict",
                strategy,
                "--json",
            ])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");

        let parsed: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(parsed["collisions"].as_array().unwrap().len(), 1);
        assert_eq!(parsed["collisions"][0]["name"], "shared");

        let config_path = temp.path().join(".agents/agentsync.toml");
        match expected_args {
            Some(args) => {
                let loaded = Config::load(&config_path).unwrap();
                assert_eq!(loaded.mcp_servers["shared"].args, args);
            }
            None => {
                assert!(!config_path.exists());
            }
        }
    }
}

#[test]
fn import_targets_filter_and_unknown_target_error() {
    let temp = TempDir::new().unwrap();
    write_file(
        temp.path(),
        ".mcp.json",
        r#"{"mcpServers":{"from-claude":{"command":"node"}}}"#,
    );
    write_file(
        temp.path(),
        ".cursor/mcp.json",
        r#"{"mcpServers":{"from-cursor":{"command":"python"}}}"#,
    );

    let output = agentsync_cmd(temp.path())
        .args(["--targets", "cursor", "--dry-run", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let parsed: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(parsed["agents"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["agents"][0]["agent"], "cursor");
    assert_eq!(parsed["added"][0]["name"], "from-cursor");

    let bad = agentsync_cmd(temp.path())
        .args(["--targets", "nonexistent-agent"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
}
