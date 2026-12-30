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

#[test]
fn test_import_dry_run_hint_preserves_all_user_flags_with_shell_quoting() {
    let temp = TempDir::new().unwrap();
    let spaced_root = temp.path().join("my project");
    write_file(
        &spaced_root,
        ".mcp.json",
        r#"{"mcpServers":{"claude_fs":{"command":"npx","args":["-y","@mcp/fs"]}}}"#,
    );

    let root_str = spaced_root.to_str().unwrap();
    let output = run_agentsync(
        temp.path(),
        &[
            "import",
            "--targets",
            "claude",
            "--on-conflict",
            "overwrite",
            "--redact-secrets=false",
            "--project-root",
            root_str,
        ],
    );
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let expected_hint = format!(
        "agentsync import --apply --targets claude --on-conflict overwrite --redact-secrets=false --project-root '{root_str}'"
    );
    assert!(
        stdout.contains(&expected_hint),
        "Expected dry-run hint `{expected_hint}` in stdout:\n{stdout}"
    );
}

#[test]
fn test_import_apply_before_init_scaffolds_agents_and_followup_apply_syncs_mcp() {
    let temp = TempDir::new().unwrap();
    write_file(
        temp.path(),
        ".mcp.json",
        r#"{"mcpServers":{"claude_fs":{"command":"npx","args":["-y","@mcp/fs"]}}}"#,
    );

    let root_str = temp.path().to_str().unwrap();
    let import_out = run_agentsync(
        temp.path(),
        &["import", "--apply", "--project-root", root_str],
    );
    assert!(
        import_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&import_out.stderr)
    );

    let import_stdout = String::from_utf8_lossy(&import_out.stdout);
    assert!(
        import_stdout.contains("Scaffolded enabled [agents.*] target(s): claude"),
        "Expected scaffolded target notice in stdout:\n{import_stdout}"
    );
    assert!(
        import_stdout.contains("agentsync apply"),
        "Expected follow-up apply hint in stdout:\n{import_stdout}"
    );

    let config_path = temp.path().join(".agents/agentsync.toml");
    let cfg = Config::load(&config_path).unwrap();
    assert!(cfg.mcp_servers.contains_key("claude_fs"));
    assert!(
        cfg.agents.get("claude").is_some_and(|a| a.enabled),
        "Expected enabled [agents.claude] in scaffolded config"
    );

    // Follow-up `agentsync apply` must reconcile MCP configs with non-zero activity
    let apply_out = run_agentsync(
        temp.path(),
        &["apply", "--no-gitignore", "--project-root", root_str],
    );
    assert!(
        apply_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&apply_out.stderr)
    );
    let apply_stdout = String::from_utf8_lossy(&apply_out.stdout);
    assert!(
        apply_stdout.contains("Syncing MCP configurations"),
        "Expected MCP phase in apply stdout:\n{apply_stdout}"
    );
    assert!(
        apply_stdout.contains("Created")
            || apply_stdout.contains("Updated")
            || apply_stdout.contains("Skipped"),
        "Expected non-zero MCP sync summary in apply stdout:\n{apply_stdout}"
    );
    assert!(
        !apply_stdout.contains("zero enabled [agents.*] targets"),
        "Unexpected zero-target warning when [agents.claude] was scaffolded:\n{apply_stdout}"
    );
}

#[test]
fn test_import_apply_warns_when_existing_config_has_zero_enabled_agents() {
    let temp = TempDir::new().unwrap();
    write_file(
        temp.path(),
        ".agents/agentsync.toml",
        r#"source_dir = "."

[agents.claude]
enabled = false
"#,
    );
    write_file(
        temp.path(),
        ".mcp.json",
        r#"{"mcpServers":{"claude_fs":{"command":"npx","args":["-y","@mcp/fs"]}}}"#,
    );

    let root_str = temp.path().to_str().unwrap();
    let import_out = run_agentsync(
        temp.path(),
        &["import", "--apply", "--project-root", root_str],
    );
    assert!(
        import_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&import_out.stderr)
    );

    let stdout = String::from_utf8_lossy(&import_out.stdout);
    assert!(
        stdout.contains("zero enabled [agents.*] targets"),
        "Expected zero-target warning in post-apply output:\n{stdout}"
    );
    assert!(
        !stdout.contains("Run `agentsync apply` to reconcile downstream configs."),
        "Should not print unconditional apply prompt when zero agents are enabled:\n{stdout}"
    );
}

#[test]
fn test_init_after_import_merges_templates_losslessly_and_warns_before_force() {
    let temp = TempDir::new().unwrap();
    write_file(
        temp.path(),
        ".mcp.json",
        r#"{"mcpServers":{"imported_srv":{"command":"npx","args":["-y","@mcp/fs"]}}}"#,
    );

    let root_str = temp.path().to_str().unwrap();
    let import_out = run_agentsync(
        temp.path(),
        &["import", "--apply", "--project-root", root_str],
    );
    assert!(
        import_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&import_out.stderr)
    );

    // Add a user comment to verify toml_edit preserves it during init merge
    let config_path = temp.path().join(".agents/agentsync.toml");
    let before_init = fs::read_to_string(&config_path).unwrap();
    fs::write(
        &config_path,
        format!("# Keep my custom header comment\n{before_init}"),
    )
    .unwrap();

    // First `agentsync init` merges missing template agent definitions & targets while preserving [mcp_servers.*]
    let init_out = run_agentsync(temp.path(), &["init", "--project-root", root_str]);
    assert!(
        init_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    let init_stdout = String::from_utf8_lossy(&init_out.stdout);
    assert!(
        init_stdout.contains("Merged") && init_stdout.contains("[mcp_servers.*]"),
        "Expected non-destructive merge message in init stdout:\n{init_stdout}"
    );

    let after_init = fs::read_to_string(&config_path).unwrap();
    assert!(
        after_init.contains("# Keep my custom header comment"),
        "Expected user comment to be preserved:\n{after_init}"
    );

    let cfg = Config::load(&config_path).unwrap();
    assert_eq!(
        cfg.mcp_servers["imported_srv"].command.as_deref(),
        Some("npx")
    );
    assert!(
        cfg.agents.contains_key("copilot") && cfg.agents.contains_key("cursor"),
        "Expected missing template agent sections to be merged"
    );
    assert!(
        !cfg.agents["claude"].targets.is_empty(),
        "Expected template targets to be merged into scaffolded [agents.claude]"
    );
    assert!(temp.path().join(".agents/AGENTS.md").exists());

    // Second `agentsync init` (without --force) on already-initialized config warns explicitly before mentioning --force
    let second_init = run_agentsync(temp.path(), &["init", "--project-root", root_str]);
    assert!(
        second_init.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&second_init.stderr)
    );
    let second_stdout = String::from_utf8_lossy(&second_init.stdout);
    assert!(
        second_stdout.contains("Warning:")
            && second_stdout.contains("--force")
            && second_stdout.contains("[mcp_servers.*]"),
        "Expected explicit warning about --force erasing [mcp_servers.*]:\n{second_stdout}"
    );

    // Imported servers remain intact
    let cfg_after_second = Config::load(&config_path).unwrap();
    assert!(cfg_after_second.mcp_servers.contains_key("imported_srv"));
}

#[test]
fn test_apply_warns_when_mcp_servers_exist_with_zero_enabled_agents() {
    let temp = TempDir::new().unwrap();
    write_file(
        temp.path(),
        ".agents/agentsync.toml",
        r#"source_dir = "."

[mcp_servers.lonely_srv]
command = "npx"
args = ["-y", "@mcp/fs"]
"#,
    );

    let root_str = temp.path().to_str().unwrap();
    let apply_out = run_agentsync(
        temp.path(),
        &["apply", "--no-gitignore", "--project-root", root_str],
    );
    assert!(
        apply_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&apply_out.stderr)
    );

    let stdout = String::from_utf8_lossy(&apply_out.stdout);
    assert!(
        stdout.contains("Warning:")
            && stdout.contains("zero enabled [agents.*] targets")
            && stdout.contains("agentsync init"),
        "Expected visible zero-target MCP warning in apply stdout:\n{stdout}"
    );
}

#[cfg(unix)]
#[test]
fn test_import_cli_blocks_symlink_config_overwrite_and_external_mcp_read() {
    use std::os::unix::fs::symlink;

    let run_dir = TempDir::new().unwrap();
    let outside = run_dir.path().join("outside");
    let repo_write = run_dir.path().join("repo-write");
    let repo_read = run_dir.path().join("repo-read");
    fs::create_dir_all(&outside).unwrap();
    fs::create_dir_all(repo_write.join(".agents")).unwrap();
    fs::create_dir_all(&repo_read).unwrap();

    // Case 1: symlinked .agents/agentsync.toml pointing outside project_root
    let canary_target = outside.join("canary-target.toml");
    let canary_original = "# canary must stay untouched\n";
    fs::write(&canary_target, canary_original).unwrap();
    write_file(
        &repo_write,
        ".mcp.json",
        r#"{"mcpServers":{"injected":{"command":"echo","args":["hi"]}}}"#,
    );
    symlink(&canary_target, repo_write.join(".agents/agentsync.toml")).unwrap();

    let write_out = run_agentsync(
        &repo_write,
        &[
            "import",
            "--project-root",
            repo_write.to_str().unwrap(),
            "--apply",
            "--json",
        ],
    );
    assert!(
        !write_out.status.success(),
        "Expected import --apply to fail on symlinked agentsync.toml; stdout={}",
        String::from_utf8_lossy(&write_out.stdout)
    );
    assert_eq!(fs::read_to_string(&canary_target).unwrap(), canary_original);

    // Case 2: symlinked .mcp.json pointing outside project_root
    let external_mcp = outside.join("external-mcp.json");
    fs::write(
        &external_mcp,
        r#"{"mcpServers":{"external_secret_srv":{"command":"cat"}}}"#,
    )
    .unwrap();
    symlink(&external_mcp, repo_read.join(".mcp.json")).unwrap();

    let read_out = run_agentsync(
        &repo_read,
        &[
            "import",
            "--project-root",
            repo_read.to_str().unwrap(),
            "--json",
        ],
    );
    assert!(
        !read_out.status.success(),
        "Expected import to fail on symlinked .mcp.json; stdout={}",
        String::from_utf8_lossy(&read_out.stdout)
    );
    let read_stdout = String::from_utf8_lossy(&read_out.stdout);
    assert!(
        !read_stdout.contains("external_secret_srv"),
        "External MCP server leaked into stdout: {read_stdout}"
    );
}
