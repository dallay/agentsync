use std::{
    fs,
    process::{Command, Output},
};
use tempfile::TempDir;

const TEST_MARKER: &str = "example-test-value";
const DECLARATION: &str = r#"
[mcp]
secret_mode = "onepassword"
[agents.claude]
enabled = true
[agents.codex]
enabled = true
[mcp_servers.demo]
command = "demo-server"
args = ["serve"]
env = { API_TOKEN = "op://PRIVATE_699/item/token" }
"#;
const APPLY: &[&str] = &["apply", "--offline", "--no-gitignore"];

fn fixture(config: &str) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let agents = dir.path().join("repo/.agents");
    fs::create_dir_all(&agents).unwrap();
    fs::write(agents.join("agentsync.toml"), config).unwrap();
    dir
}

fn run(dir: &TempDir, args: &[&str]) -> Output {
    let result = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(dir.path().join("repo"))
        .env("AGENTSYNC_DATA_DIR", dir.path().join("data"))
        .env("AGENTSYNC_NO_UPDATE_CHECK", "1")
        .env("RUST_LOG", "trace")
        .env("PATH", dir.path())
        .env("PRIVATE_699", TEST_MARKER)
        .args(args)
        .output()
        .unwrap();
    for stream in [&result.stdout, &result.stderr] {
        let text = String::from_utf8_lossy(stream);
        assert!(
            !text.contains(TEST_MARKER) && !text.contains("PRIVATE_699"),
            "leak for {args:?}"
        );
    }
    result
}

fn success(dir: &TempDir, args: &[&str]) -> Output {
    let out = run(dir, args);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn generated(dir: &TempDir) -> serde_json::Value {
    let bytes = fs::read(dir.path().join("repo/.mcp.json")).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains(TEST_MARKER));
    serde_json::from_slice(&bytes).unwrap()
}

#[test]
fn native_references_are_never_expanded() {
    let dir = fixture(
        r#"
[mcp]
secret_mode="references"
[agents.claude]
enabled=true
[mcp_servers.demo]
command="demo-server"
env={ API_TOKEN="${PRIVATE_699}" }
[mcp_servers.remote]
url="https://example.invalid/mcp"
headers={ Authorization="Bearer ${PRIVATE_699}" }
"#,
    );
    success(&dir, APPLY);
    let doc = generated(&dir);
    assert_eq!(
        doc["mcpServers"]["demo"]["env"]["API_TOKEN"],
        "${PRIVATE_699}"
    );
    assert_eq!(doc["mcpServers"]["remote"]["type"], "http");
    assert_eq!(
        doc["mcpServers"]["remote"]["headers"]["Authorization"],
        "Bearer ${PRIVATE_699}"
    );
    success(&dir, &["inspect", "--agent", "claude", "--json"]);
}

#[test]
fn unsupported_or_unsafe_bindings_fail_before_mcp_publication() {
    for config in [
        DECLARATION.replace("onepassword", "references"),
        DECLARATION.replace("agents.codex", "agents.cursor"),
        DECLARATION.replace("op://PRIVATE_699/item/token", "${PRIVATE_699}"),
        DECLARATION.replace("op://PRIVATE_699/item/token", TEST_MARKER),
        DECLARATION.replace("op://PRIVATE_699/item/token", "op://PRIVATE_699/item"),
        DECLARATION.replace(
            "op://PRIVATE_699/item/token",
            "op://PRIVATE_699/item/field?x=1",
        ),
        DECLARATION.replace(r#""serve""#, r#""--token=${PRIVATE_699}""#),
        DECLARATION.replace("API_TOKEN", "OP_SERVICE_ACCOUNT_TOKEN"),
        format!(
            "{DECLARATION}\n[agents.codex.mcp_servers.demo]\nenv={{API_TOKEN='{TEST_MARKER}'}}"
        ),
    ] {
        let dir = fixture(&config);
        assert_eq!(run(&dir, APPLY).status.code(), Some(1));
        assert!(!dir.path().join("repo/.mcp.json").exists());
        assert!(!dir.path().join("repo/.codex/config.toml").exists());
    }
}

#[test]
fn provider_is_delegated_only_to_the_client() {
    let dir = fixture(DECLARATION);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let op = dir.path().join("op");
        fs::write(&op, "#!/bin/sh\necho called > provider-called\nexit 77\n").unwrap();
        fs::set_permissions(op, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let repo = dir.path().join("repo");
    success(&dir, &["apply", "--offline", "--dry-run"]);
    assert!(!repo.join(".mcp.json").exists());
    success(&dir, APPLY);
    let doc = generated(&dir);
    let server = &doc["mcpServers"]["demo"];
    assert_eq!(server["command"], "op");
    assert_eq!(
        server["args"],
        serde_json::json!(["run", "--", "demo-server", "serve"])
    );
    assert_eq!(server["env"]["API_TOKEN"], "op://PRIVATE_699/item/token");
    let toml = fs::read_to_string(repo.join(".codex/config.toml")).unwrap();
    assert!(!toml.contains(TEST_MARKER));
    let codex: toml::Value = toml::from_str(&toml).unwrap();
    assert_eq!(codex["mcp_servers"]["demo"]["command"].as_str(), Some("op"));
    assert_eq!(
        codex["mcp_servers"]["demo"]["env"]["API_TOKEN"].as_str(),
        Some("op://PRIVATE_699/item/token")
    );
    success(&dir, &["inspect", "--agent", "claude", "--json"]);
    success(&dir, &["audit", "--all", "--format", "json"]);
    success(&dir, &["status", "--json"]);
    run(&dir, &["doctor"]);
    success(&dir, &["doctor", "--mcp", "--json"]);
    success(&dir, &["lock", "generate"]);
    let lock = fs::read_to_string(repo.join(".agents/agentsync.lock.json")).unwrap();
    assert!(!lock.contains(TEST_MARKER) && !lock.contains("PRIVATE_699"));
    let probe = run(&dir, &["mcp", "test", "demo", "--allow-spawn", "--json"]);
    assert!(String::from_utf8_lossy(&probe.stdout).contains("native_secret_binding_required"));
    assert!(!repo.join("provider-called").exists());
    #[cfg(unix)]
    {
        // Simulate the client executing the generated argv, never a real provider.
        let launch = || {
            Command::new(server["command"].as_str().unwrap())
                .args(
                    server["args"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|arg| arg.as_str().unwrap()),
                )
                .env_clear()
                .env("PATH", dir.path())
                .env("API_TOKEN", server["env"]["API_TOKEN"].as_str().unwrap())
                .current_dir(&repo)
                .status()
        };
        assert_eq!(launch().unwrap().code(), Some(77));
        assert!(repo.join("provider-called").exists());
        fs::remove_file(dir.path().join("op")).unwrap();
        assert_eq!(launch().unwrap_err().kind(), std::io::ErrorKind::NotFound);
    }
}

#[test]
fn profiles_cannot_retarget_provider_and_lock_tracks_identity() {
    let dir = fixture(DECLARATION);
    let agents = dir.path().join("repo/.agents");
    let config = agents.join("agentsync.toml");
    let lock = agents.join("agentsync.lock.json");
    success(&dir, &["lock", "generate"]);
    let before = fs::read(&lock).unwrap();
    fs::write(&config, DECLARATION.replace("/item/", "/other/")).unwrap();
    success(&dir, &["lock", "generate"]);
    assert_ne!(before, fs::read(&lock).unwrap());
    fs::create_dir_all(agents.join("profiles")).unwrap();
    fs::write(
        agents.join("profiles/test.toml"),
        "schema_version=1\n[mcp_servers.demo.env]\nAPI_TOKEN='op://PRIVATE_699/other/token'",
    )
    .unwrap();
    fs::write(
        config,
        format!("[profiles]\nactive=['test']\n{DECLARATION}"),
    )
    .unwrap();
    let out = run(&dir, APPLY);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("secret reference"),
        "{out:?}"
    );
    assert!(!dir.path().join("repo/.mcp.json").exists());
}

#[test]
fn probes_reject_references_outside_maps_before_transport() {
    let dir = fixture(
        r#"
[mcp]
secret_mode = "references"
[mcp_servers.command]
command = "${PRIVATE_699}"
[mcp_servers.args]
command = "demo-server"
args = ["--input=op://PRIVATE_699/item/token"]
[mcp_servers.remote]
url = "http://127.0.0.1:0/${PRIVATE_699}"
"#,
    );
    let out = run(
        &dir,
        &[
            "mcp",
            "test",
            "--all",
            "--allow-spawn",
            "--allow-http",
            "--json",
        ],
    );
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let rows = doc["servers"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    for row in rows {
        assert_eq!(row["state"], "native_secret_binding_required");
    }
}

#[test]
fn inspect_reports_agent_only_bindings_and_local_enablement() {
    for global in [true, false] {
        let dir = fixture(&format!(
            r#"
[mcp]
secret_mode = "references"
enabled = {global}
[agents.claude]
enabled = true
[agents.claude.mcp]
enabled = true
[agents.claude.mcp_servers.local]
command = "demo-server"
env = {{ API_TOKEN = "${{PRIVATE_699}}" }}
"#
        ));
        let out = success(&dir, &["inspect", "--agent", "claude", "--json"]);
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["mcp"]["servers"][0]["name"], "local");
        assert_eq!(doc["mcp"]["capability"], "managed");
        assert_eq!(doc["mcp"]["enabled"], true);
    }
}

#[test]
fn inspect_skips_strict_bindings_for_inactive_targets() {
    for target in [
        "",
        "[agents.cursor]\nenabled=false",
        "[agents.cursor]\nenabled=true\n[agents.cursor.mcp]\nenabled=false",
    ] {
        let dir = fixture(&format!("{DECLARATION}\n{target}"));
        let out = success(&dir, &["inspect", "--agent", "cursor", "--json"]);
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["mcp"]["enabled"], false);
        assert_eq!(doc["mcp"]["servers"], serde_json::json!([]));
        assert_eq!(doc["mcp"]["capability"], "not-configured");
    }
}
