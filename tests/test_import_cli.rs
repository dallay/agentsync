use agentsync::config::Config;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

fn write_file(root: &Path, rel: &str, content: &str) {
    let full = root.join(rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(full, content).unwrap();
}

fn run_agentsync(root: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(root)
        .arg("--log-level")
        .arg("off")
        .args(args)
        .output()
        .expect("failed to execute agentsync binary")
}

#[test]
fn test_import_dry_run_and_default_preview_do_not_write_disk() {
    let temp = TempDir::new().unwrap();
    write_file(
        temp.path(),
        ".mcp.json",
        r#"{"mcpServers":{"claude_fs":{"command":"npx","args":["-y","@mcp/fs"]}}}"#,
    );
    write_file(
        temp.path(),
        ".vscode/mcp.json",
        r#"{"mcpServers":{"vscode_srv":{"command":"node","args":["srv.js"]}}}"#,
    );
    write_file(
        temp.path(),
        ".cursor/mcp.json",
        r#"{"mcpServers":{"cursor_srv":{"command":"python","args":["-m","mcp"]}}}"#,
    );
    write_file(
        temp.path(),
        ".codex/config.toml",
        r#"
[mcp_servers.codex_http]
url = "https://codex.example.com/mcp"
[mcp_servers.codex_http.http_headers]
Authorization = "Bearer ${CODEX_TOKEN}"
"#,
    );
    write_file(
        temp.path(),
        ".gemini/settings.json",
        r#"{"theme":"dark","mcpServers":{"gemini_srv":{"command":"gemini-mcp","trust":true}}}"#,
    );
    write_file(
        temp.path(),
        "opencode.json",
        r#"{"mcp":{"opencode_srv":{"type":"local","command":["uvx","oc-mcp"],"environment":{"MODE":"dev"},"enabled":true}}}"#,
    );

    // Default (no --apply) and explicit --dry-run must both be non-destructive
    for args in [
        vec!["import", "--project-root"],
        vec!["import", "--dry-run", "--project-root"],
    ] {
        let mut full_args: Vec<&str> = args;
        let root_str = temp.path().to_str().unwrap();
        full_args.push(root_str);

        let output = run_agentsync(temp.path(), &full_args);
        assert!(
            output.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        for expected in [
            "claude_fs",
            "vscode_srv",
            "cursor_srv",
            "codex_http",
            "gemini_srv",
            "opencode_srv",
        ] {
            assert!(
                stdout.contains(expected),
                "Expected '{expected}' in stdout:\n{stdout}"
            );
        }
        assert!(
            !temp.path().join(".agents/agentsync.toml").exists(),
            "Preview/dry-run must not create .agents/agentsync.toml"
        );
    }
}

#[test]
fn test_import_dry_run_json_emits_counts_and_zero_secret_canaries() {
    let temp = TempDir::new().unwrap();
    write_file(
        temp.path(),
        ".mcp.json",
        r#"{
  "mcpServers": {
    "secret_stdio": {
      "command": "mcp-runner",
      "args": ["--api-key", "CLI_ARG_SECRET_CANARY_111"],
      "env": {
        "API_TOKEN": "CLI_ENV_SECRET_CANARY_222",
        "REF_TOKEN": "${CLI_ENV_REF_CANARY_333}"
      }
    }
  }
}"#,
    );
    write_file(
        temp.path(),
        ".codex/config.toml",
        r#"
[mcp_servers.secret_http]
url = "https://user:CLI_URL_PASS_CANARY_444@api.example.com/mcp?api_key=CLI_QUERY_CANARY_555"
[mcp_servers.secret_http.http_headers]
Authorization = "Bearer CLI_HEADER_CANARY_666"
"#,
    );

    let output = run_agentsync(
        temp.path(),
        &[
            "import",
            "--dry-run",
            "--json",
            "--project-root",
            temp.path().to_str().unwrap(),
        ],
    );
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    for canary in [
        "CLI_ARG_SECRET_CANARY_111",
        "CLI_ENV_SECRET_CANARY_222",
        "CLI_ENV_REF_CANARY_333",
        "CLI_URL_PASS_CANARY_444",
        "CLI_QUERY_CANARY_555",
        "CLI_HEADER_CANARY_666",
    ] {
        assert!(
            !stdout.contains(canary),
            "JSON output leaked canary {canary}:\n{stdout}"
        );
    }

    let parsed: Value = serde_json::from_str(&stdout).expect("stdout must be valid JSON");
    assert_eq!(parsed["dry_run"], true);
    let agents = parsed["agents"].as_array().expect("agents array");
    assert_eq!(agents.len(), 2);
    assert!(
        agents
            .iter()
            .any(|a| a["agent"] == "claude" && a["servers_discovered"] == 1)
    );
    assert!(
        agents
            .iter()
            .any(|a| a["agent"] == "codex" && a["servers_discovered"] == 1)
    );
    assert!(!temp.path().join(".agents/agentsync.toml").exists());
}

#[test]
fn test_import_apply_preserves_toml_comments_and_leaves_sources_untouched() {
    let temp = TempDir::new().unwrap();
    let original_toml = r#"# Repository AgentSync config
source_dir = "."

# Keep this agent block intact
[agents.claude]
enabled = true

[mcp_servers.already_here]
# Existing server comment
command = "keep-me"
"#;
    write_file(temp.path(), ".agents/agentsync.toml", original_toml);

    let mcp_json = r#"{
  "mcpServers": {
    "already_here": {
      "command": "different-cmd"
    },
    "newly_imported": {
      "command": "npx",
      "args": ["-y", "@mcp/git"],
      "env": {
        "GITHUB_TOKEN": "PLAINTEXT_TOKEN_CANARY_777"
      }
    }
  }
}"#;
    write_file(temp.path(), ".mcp.json", mcp_json);

    let output = run_agentsync(
        temp.path(),
        &[
            "import",
            "--apply",
            "--project-root",
            temp.path().to_str().unwrap(),
        ],
    );
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let config_path = temp.path().join(".agents/agentsync.toml");
    let updated = fs::read_to_string(&config_path).unwrap();
    assert!(updated.contains("# Repository AgentSync config"));
    assert!(updated.contains("# Keep this agent block intact"));
    assert!(updated.contains("# Existing server comment"));
    assert!(!updated.contains("PLAINTEXT_TOKEN_CANARY_777"));

    // Verify Config::load succeeds and honors default --on-conflict keep
    let cfg = Config::load(&config_path).unwrap();
    assert_eq!(
        cfg.mcp_servers["already_here"].command.as_deref(),
        Some("keep-me")
    );
    assert_eq!(
        cfg.mcp_servers["newly_imported"].command.as_deref(),
        Some("npx")
    );
    assert_eq!(
        cfg.mcp_servers["newly_imported"]
            .env
            .get("GITHUB_TOKEN")
            .map(String::as_str),
        Some("${GITHUB_TOKEN}")
    );

    // Source native file must never be modified or deleted
    assert_eq!(
        fs::read_to_string(temp.path().join(".mcp.json")).unwrap(),
        mcp_json
    );
}

#[test]
fn test_import_conflict_policies_with_cross_agent_collision() {
    let temp = TempDir::new().unwrap();
    write_file(
        temp.path(),
        ".mcp.json",
        r#"{"mcpServers":{"shared":{"command":"cmd-from-claude"}}}"#,
    );
    write_file(
        temp.path(),
        ".cursor/mcp.json",
        r#"{"mcpServers":{"shared":{"command":"cmd-from-cursor"}}}"#,
    );

    // 1. --on-conflict skip should not write the colliding server
    let skip_out = run_agentsync(
        temp.path(),
        &[
            "import",
            "--apply",
            "--targets",
            "claude,cursor",
            "--on-conflict",
            "skip",
            "--project-root",
            temp.path().to_str().unwrap(),
        ],
    );
    assert!(skip_out.status.success());
    let skip_stdout = String::from_utf8_lossy(&skip_out.stdout);
    assert!(skip_stdout.contains("Collisions (1)"));
    assert!(!temp.path().join(".agents/agentsync.toml").exists());

    // 2. --on-conflict keep keeps first agent (claude)
    let keep_out = run_agentsync(
        temp.path(),
        &[
            "import",
            "--apply",
            "--targets",
            "claude,cursor",
            "--on-conflict",
            "keep",
            "--project-root",
            temp.path().to_str().unwrap(),
        ],
    );
    assert!(keep_out.status.success());
    let cfg_keep = Config::load(&temp.path().join(".agents/agentsync.toml")).unwrap();
    assert_eq!(
        cfg_keep.mcp_servers["shared"].command.as_deref(),
        Some("cmd-from-claude")
    );

    // 3. --on-conflict overwrite overwrites with later agent (cursor)
    let overwrite_out = run_agentsync(
        temp.path(),
        &[
            "import",
            "--apply",
            "--targets",
            "claude,cursor",
            "--on-conflict",
            "overwrite",
            "--project-root",
            temp.path().to_str().unwrap(),
        ],
    );
    assert!(overwrite_out.status.success());
    let cfg_overwrite = Config::load(&temp.path().join(".agents/agentsync.toml")).unwrap();
    assert_eq!(
        cfg_overwrite.mcp_servers["shared"].command.as_deref(),
        Some("cmd-from-cursor")
    );
}
