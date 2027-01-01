//! Explicit, initialization-only diagnostics. Never forward raw transport errors.
use agentsync::config::{Config, McpServerConfig};
use anyhow::{Result, bail};
use clap::Args;
use futures_util::future::join_all;
use serde::Serialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio::time::timeout;

const VERSION: &str = "2025-11-25";
const LIMIT: usize = 65536;

#[derive(Debug, Args)]
pub struct Options {
    /// Exact project server name.
    #[arg(required_unless_present = "all", conflicts_with = "all")]
    name: Option<String>,
    /// Select up to 16 enabled project servers, in name order.
    #[arg(long)]
    all: bool,
    /// Permit direct requests to configured URLs, including private networks and localhost.
    #[arg(long)]
    allow_http: bool,
    /// Execute configured programs and arguments as your user (Linux/macOS).
    #[arg(long)]
    allow_spawn: bool,
    /// Per-server deadline in seconds.
    #[arg(long,default_value_t=5,value_parser=clap::value_parser!(u64).range(1..=15))]
    timeout: u64,
    /// Emit a versioned report without configuration values.
    #[arg(long)]
    json: bool,
}

#[derive(Serialize)]
struct Row {
    index: usize,
    transport: &'static str,
    state: &'static str,
    elapsed_ms: u128,
}

pub fn run(opts: Options) -> Result<()> {
    let result = check(&opts);
    let (rows, error) = match result {
        Ok(rows) => (rows, None),
        Err(message) => (vec![], Some(message)),
    };
    if opts.json {
        println!(
            "{}",
            json!({"schema_version":1,"protocol_version":VERSION,"servers":rows,"error":error})
        );
    } else {
        for row in &rows {
            println!(
                "#{} {} {} ({} ms)",
                row.index, row.transport, row.state, row.elapsed_ms
            );
        }
    }
    if let Some(message) = error {
        bail!("{message}")
    }
    if rows.iter().any(|row| row.state != "healthy") {
        bail!("MCP initialization did not succeed for every selected server")
    }
    Ok(())
}

type Outcome<T> = Result<T, &'static str>;

fn check(opts: &Options) -> Outcome<Vec<Row>> {
    let invalid = "Cannot load project configuration";
    let root = std::env::current_dir().map_err(|_| invalid)?;
    // Never implicitly execute a parent project's commands.
    let path = Config::find_config(&root).map_err(|_| invalid)?;
    if path != root.join(".agents/agentsync.toml") && path != root.join("agentsync.toml") {
        return Err(invalid);
    }
    let config = agentsync::profile::resolve_project_config(&path)
        .map_err(|_| invalid)?
        .config;
    let selected: Vec<_> = config
        .mcp_servers
        .iter()
        .filter(|(name, s)| {
            if opts.all {
                !s.disabled
            } else {
                Some(*name) == opts.name.as_ref()
            }
        })
        .collect();
    if !config.mcp.enabled || selected.is_empty() || selected.len() > 16 {
        return Err("Expected 1 to 16 project servers with MCP enabled");
    }
    let needs_http = selected.iter().any(|(_, s)| {
        transport(s) == "http"
            && !s.disabled
            && opts.allow_http
            && !config.mcp.secret_mode.requires_native_binding(s)
    });
    let client = if needs_http {
        http_client()
    } else {
        Err("client_error")
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "Cannot start diagnostics")?;
    let secret_mode = &config.mcp.secret_mode;
    let rows = rt.block_on(join_all(selected.into_iter().enumerate().map(
        |(i, (_, s))| {
            let client = &client;
            async move {
                let transport = transport(s);
                let start = Instant::now();
                let outcome = timeout(Duration::from_secs(opts.timeout), async {
                    match transport {
                        _ if s.disabled => Err("disabled"),
                        "http" if !opts.allow_http => Err("http_consent_required"),
                        "stdio" if !opts.allow_spawn => Err("spawn_consent_required"),
                        _ if secret_mode.requires_native_binding(s) => {
                            Err("native_secret_binding_required")
                        }
                        "http" => http(s, client).await,
                        "stdio" => stdio(s).await,
                        _ => Err("unsupported_transport"),
                    }
                })
                .await
                .unwrap_or(Err("timeout"));
                Row {
                    index: i + 1,
                    transport,
                    state: outcome.err().unwrap_or("healthy"),
                    elapsed_ms: start.elapsed().as_millis(),
                }
            }
        },
    )));
    // A stalled system DNS lookup must not extend the last request deadline.
    rt.shutdown_background();
    Ok(rows)
}

fn transport(s: &McpServerConfig) -> &'static str {
    match (s.transport_type.as_deref(), &s.command, &s.url) {
        (None | Some("stdio"), Some(_), None) => "stdio",
        (None | Some("http"), None, Some(_)) => "http",
        _ => "unsupported",
    }
}

fn http_client() -> Outcome<reqwest::Client> {
    reqwest::Client::builder()
        .no_proxy()
        .no_gzip()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .map_err(|_| "client_error")
}

fn initialize() -> Value {
    json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":VERSION,"capabilities":{},"clientInfo":{"name":"agentsync","version":env!("CARGO_PKG_VERSION")}}})
}
fn initialized() -> Value {
    json!({"jsonrpc":"2.0","method":"notifications/initialized"})
}

fn validate(bytes: &[u8]) -> Outcome<()> {
    let reply: Value = serde_json::from_slice(bytes).map_err(|_| "handshake_failed")?;
    let result = &reply["result"];
    if reply["jsonrpc"] != "2.0"
        || reply["id"] != 1
        || reply.get("error").is_some()
        || reply.get("method").is_some()
        || !result["protocolVersion"].is_string()
        || !result["capabilities"].is_object()
        || !result["serverInfo"]["name"].is_string()
        || !result["serverInfo"]["version"].is_string()
    {
        return Err("handshake_failed");
    }
    if result["protocolVersion"] != VERSION {
        return Err("protocol_mismatch");
    }
    Ok(())
}

fn status(response: &reqwest::Response, expected: u16) -> Outcome<()> {
    match response.status().as_u16() {
        401 | 403 => Err("auth_denied"),
        n if n == expected => Ok(()),
        _ => Err("http_error"),
    }
}

async fn http(s: &McpServerConfig, client: &Outcome<reqwest::Client>) -> Outcome<()> {
    let url = url::Url::parse(s.url.as_deref().ok_or("invalid_url")?).map_err(|_| "invalid_url")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("invalid_url");
    }
    let client = client.as_ref().map_err(|e| *e)?;
    let post = |body: Value| {
        client
            .post(url.clone())
            .header("Accept", "application/json, text/event-stream")
            .json(&body)
    };
    let mut response = post(initialize()).send().await.map_err(|_| "unreachable")?;
    status(&response, 200)?;
    let mime = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(';').next())
        .unwrap_or_default()
        .trim();
    if !mime.eq_ignore_ascii_case("application/json") {
        return Err("unsupported_response");
    }
    let mut next = post(initialized()).header("MCP-Protocol-Version", VERSION);
    if let Some(session) = response.headers().get("mcp-session-id") {
        if session.as_bytes().is_empty() || !session.as_bytes().iter().all(u8::is_ascii_graphic) {
            return Err("handshake_failed");
        }
        next = next.header("Mcp-Session-Id", session);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "handshake_failed")? {
        if bytes.len() + chunk.len() > LIMIT {
            return Err("response_too_large");
        }
        bytes.extend_from_slice(&chunk);
    }
    validate(&bytes)?;
    let response = next.send().await.map_err(|_| "unreachable")?;
    status(&response, 202)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
async fn stdio(_: &McpServerConfig) -> Outcome<()> {
    Err("unsupported_platform")
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
async fn stdio(s: &McpServerConfig) -> Outcome<()> {
    use rustix::process::{Pid, Signal, kill_process_group};
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    // Drop runs on timeout too. Kill the group before the direct child can be reaped.
    struct Group(Pid);
    impl Drop for Group {
        fn drop(&mut self) {
            let _ = kill_process_group(self.0, Signal::KILL);
        }
    }
    let mut child = tokio::process::Command::new(s.command.as_ref().ok_or("invalid_command")?)
        .args(&s.args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .envs(&s.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "executable_not_found"
            } else {
                "spawn_failed"
            }
        })?;
    let failed = "handshake_failed";
    let _group = Group(
        child
            .id()
            .and_then(|id| Pid::from_raw(id as i32))
            .ok_or(failed)?,
    );
    let mut input = child.stdin.take().ok_or(failed)?;
    let output = child.stdout.take().ok_or(failed)?;
    input
        .write_all(format!("{}\n", initialize()).as_bytes())
        .await
        .map_err(|_| failed)?;
    let mut output = BufReader::new(output).take(LIMIT as u64 + 1);
    let mut total_bytes = 0;
    loop {
        let mut bytes = Vec::new();
        let read = output
            .read_until(b'\n', &mut bytes)
            .await
            .map_err(|_| failed)?;
        if read == 0 {
            return Err(failed);
        }
        total_bytes += read;
        if total_bytes > LIMIT {
            return Err("response_too_large");
        }
        if !bytes.ends_with(b"\n") {
            return Err(failed);
        }
        let message: Value = serde_json::from_slice(&bytes).map_err(|_| failed)?;
        if message.get("method").is_some() {
            if message.get("id").is_none() {
                continue;
            }
            if message["method"] == "ping" {
                let reply = json!({"jsonrpc":"2.0","id":message["id"].clone(),"result":{}});
                input
                    .write_all(format!("{reply}\n").as_bytes())
                    .await
                    .map_err(|_| failed)?;
                continue;
            }
            return Err(failed);
        }
        if message["id"] != 1 {
            return Err(failed);
        }
        validate(&bytes)?;
        break;
    }
    input
        .write_all(format!("{}\n", initialized()).as_bytes())
        .await
        .map_err(|_| failed)?;
    Ok(())
}
