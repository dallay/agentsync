use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::time::Duration;

const OK: &str = r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{},"serverInfo":{"name":"CANARY","version":"1"}}}"#;

fn run(config: &str, args: &[&str], code: i32) -> Value {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agentsync.toml");
    std::fs::write(&path, config).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_agentsync"))
        .current_dir(dir.path())
        .env("RUST_LOG", "trace")
        .args(["mcp", "test", "--json"])
        .args(args)
        .output()
        .unwrap();
    assert!(!format!("{out:?}").contains("CANARY"));
    assert_eq!(out.status.code(), Some(code), "{out:?}");
    assert_eq!(std::fs::read_to_string(path).unwrap(), config);
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["protocol_version"], "2025-11-25");
    json["servers"].clone()
}

#[test]
fn permissions_and_disabled_entries() {
    let config = r#"
[mcp_servers.a]
url="http://127.0.0.1/CANARY"
[mcp_servers.b]
command="CANARY"
[mcp_servers.c]
command="CANARY"
disabled=true
[mcp_servers.d]
type="sse"
url="https://example.invalid"
"#;
    let rows = run(config, &["--all"], 1);
    assert_eq!(rows.as_array().unwrap().len(), 3);
    assert_eq!(rows[0]["state"], "http_consent_required");
    assert_eq!(rows[1]["state"], "spawn_consent_required");
    assert_eq!(rows[2]["state"], "unsupported_transport");
    assert_eq!(
        run(config, &["c", "--allow-spawn"], 1)[0]["state"],
        "disabled"
    );
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn stdio_handshake_errors_and_deadline() {
    let config = format!(
        r#"
[mcp_servers.a]
command="/bin/sh"
args=["-c",'''read request; echo CANARY >&2; echo '{{"jsonrpc":"2.0","method":"notifications/message","params":{{"level":"info","data":"ready"}}}}'; echo '{{"jsonrpc":"2.0","id":2,"method":"ping"}}'; read ping_response; case "$ping_response" in *'"id":2'*'"result":{{}}'*) ;; *) exit 1 ;; esac; echo '{OK}'; read notification''']
[mcp_servers.b]
command="/not/here/CANARY"
[mcp_servers.c]
command="/bin/sh"
args=["-c","sleep 30 & wait"]
[mcp_servers.d]
command="/bin/sh"
args=["-c","echo CANARY"]
"#
    );
    let start = std::time::Instant::now();
    let rows = run(&config, &["--all", "--allow-spawn", "--timeout", "1"], 1);
    assert!(start.elapsed() < Duration::from_secs(10));
    assert_eq!(rows[0]["state"], "healthy");
    assert_eq!(rows[1]["state"], "executable_not_found");
    assert_eq!(rows[2]["state"], "timeout");
    assert!(rows[2]["elapsed_ms"].as_u64().unwrap() >= 900);
    assert_eq!(rows[3]["state"], "handshake_failed");
}

fn http(status: u16, body: String, expected: &str) {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let config = format!(
        "[mcp_servers.demo]\nurl='http://{}/CANARY'\nheaders={{Authorization='CANARY'}}",
        socket.local_addr().unwrap()
    );
    let healthy = expected == "healthy";
    let server = std::thread::spawn(move || {
        for i in 0..=usize::from(healthy) {
            let (mut client, _) = socket.accept().unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(4)))
                .unwrap();
            let mut reader = BufReader::new(&client);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert!(reader.read_line(&mut headers).unwrap() > 0)
            }
            let headers = headers.to_ascii_lowercase();
            assert!(!headers.contains("authorization:"));
            let size = headers
                .lines()
                .find_map(|l| l.strip_prefix("content-length: "))
                .unwrap()
                .parse()
                .unwrap();
            let mut bytes = vec![0; size];
            reader.read_exact(&mut bytes).unwrap();
            let msg: Value = serde_json::from_slice(&bytes).unwrap();
            if i == 0 {
                assert_eq!(msg["method"], "initialize");
                assert_eq!(msg["params"]["protocolVersion"], "2025-11-25");
                write!(client,"HTTP/1.1 {status} Fixture\r\nConnection: close\r\nContent-Type: application/json\r\nMcp-Session-Id: CANARY\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
            } else {
                assert!(headers.contains("mcp-session-id: canary"));
                assert!(headers.contains("mcp-protocol-version: 2025-11-25"));
                assert_eq!(msg["method"], "notifications/initialized");
                write!(client, "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\n\r\n").unwrap();
            }
        }
    });
    let rows = run(
        &config,
        &["demo", "--allow-http"],
        if healthy { 0 } else { 1 },
    );
    assert_eq!(rows[0]["state"], expected, "{rows}");
    server.join().unwrap();
}

#[test]
fn http_negotiation_and_errors() {
    http(200, OK.into(), "healthy");
    http(401, "CANARY".into(), "auth_denied");
    http(
        200,
        OK.replace("2025-11-25", "2024-11-05"),
        "protocol_mismatch",
    );
    http(200, "x".repeat(65537), "response_too_large");
    let rows = run(
        "[mcp_servers.demo]\nurl='http://127.0.0.1:0/'",
        &["demo", "--allow-http"],
        1,
    );
    assert_eq!(rows[0]["state"], "unreachable");
}

#[test]
fn passive_commands_do_not_contact_configured_servers() {
    let dir = tempfile::tempdir().unwrap();
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    std::fs::create_dir(dir.path().join(".agents")).unwrap();
    std::fs::write(
        dir.path().join("agentsync.toml"),
        format!(
            r#"
[agents.codex]
enabled=true
[mcp_servers.remote]
url="http://{}/"
[mcp_servers.local]
command="sh"
args=["-c","touch launched"]
"#,
            socket.local_addr().unwrap()
        ),
    )
    .unwrap();
    for args in [
        &["doctor"][..],
        &["status"],
        &["inspect", "--agent", "codex"],
        &["apply", "--dry-run"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_agentsync"))
            .current_dir(dir.path())
            .args(args)
            .output()
            .unwrap();
        assert_ne!(out.status.code(), Some(2), "{args:?} {out:?}");
        assert!(!dir.path().join("launched").exists());
        assert_eq!(
            socket.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}

#[test]
fn http_deadline_and_url_credentials() {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let config = format!(
        "[mcp_servers.a]\nurl='http://{0}/'\n[mcp_servers.b]\nurl='http://CANARY@{0}/'",
        socket.local_addr().unwrap()
    );
    let rows = run(&config, &["--all", "--allow-http", "--timeout", "1"], 1);
    assert_eq!(rows[0]["state"], "timeout");
    assert_eq!(rows[1]["state"], "invalid_url");
}

#[test]
fn http_probes_run_concurrently() {
    let sockets: Vec<_> = (0..4)
        .map(|_| TcpListener::bind("127.0.0.1:0").unwrap())
        .collect();
    let mut config = String::new();
    for (i, socket) in sockets.iter().enumerate() {
        config.push_str(&format!(
            "[mcp_servers.s{}]\nurl='http://{}/'\n",
            i + 1,
            socket.local_addr().unwrap()
        ));
    }
    let start = std::time::Instant::now();
    let rows = run(&config, &["--all", "--allow-http", "--timeout", "1"], 1);
    let wall = start.elapsed();
    assert!(
        wall < Duration::from_millis(2500),
        "expected concurrent probes to finish under 2500ms, took {wall:?}"
    );
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 4);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row["index"], i + 1);
        assert_eq!(row["transport"], "http");
        assert_eq!(row["state"], "timeout");
        assert!(
            row["elapsed_ms"].as_u64().unwrap() >= 900,
            "row {} elapsed_ms was {}",
            i + 1,
            row["elapsed_ms"]
        );
    }
}
