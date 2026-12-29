//! MCP Registry Discovery.
//!
//! Only explicitly requested metadata searches contact the official registry.
//! Results are untrusted data and never executable installation instructions.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// A discovered MCP server from a registry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveredServer {
    /// Server name/ID.
    pub name: String,
    /// Human-readable description.
    #[serde(default)]
    pub description: String,
    /// Server version.
    #[serde(default)]
    pub version: String,
    /// Installation command or URL.
    #[serde(default)]
    pub install_command: String,
    /// Source registry.
    pub source: String,
    /// Tags for categorization.
    #[serde(default)]
    pub tags: Vec<String>,
}

/// Result of a registry lookup.
#[derive(Debug, Clone, Serialize)]
pub struct RegistryResult {
    /// Whether the lookup was successful.
    pub success: bool,
    /// Discovered servers.
    pub servers: Vec<DiscoveredServer>,
    /// Warnings or errors.
    pub warnings: Vec<String>,
    /// Source registry.
    pub source: String,
}

/// Configuration for registry discovery.
#[derive(Debug, Clone)]
pub struct RegistryConfig {
    /// Whether network access is enabled (opt-in).
    pub network_enabled: bool,
    /// Timeout for network requests in seconds.
    pub timeout_seconds: u64,
    /// Registry URL to query.
    pub registry_url: String,
}

impl Default for RegistryConfig {
    fn default() -> Self {
        Self {
            network_enabled: false,
            timeout_seconds: 10,
            registry_url: REGISTRY_URL.to_string(),
        }
    }
}

/// Official discovery endpoint. The CLI has no project-controlled URL override.
pub const REGISTRY_URL: &str = "https://registry.modelcontextprotocol.io/v0.1/servers";
const NOTICE: &str = "Registry listings are not a security endorsement. Review the publisher and endpoint before use.";
const MAX_BYTES: usize = 1024 * 1024;

#[derive(Deserialize)]
struct Page {
    servers: Vec<serde_json::Value>,
    metadata: Metadata,
}

#[derive(Deserialize)]
struct Metadata {
    #[serde(rename = "nextCursor")]
    next: Option<String>,
}

/// Public metadata only. Never copy descriptions, runtime arguments or credentials.
#[derive(Debug, Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct Candidate {
    name: String,
    version: String,
    publisher: String,
    packages: Vec<Package>,
    remotes: Vec<Remote>,
}

#[derive(Debug, Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct Package {
    registry: String,
    identifier: String,
    version: Option<String>,
    transport: String,
}

#[derive(Debug, Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct Remote {
    transport: String,
    host: Option<String>,
    #[serde(skip)]
    proposal_url: Option<String>,
}

/// Redacted, deterministic results from a bounded search.
#[derive(Debug, Serialize)]
pub struct SearchReport {
    schema_version: u8,
    source: &'static str,
    notice: &'static str,
    servers: Vec<Candidate>,
    skipped: usize,
    truncated: bool,
    proposal: Option<String>,
}

fn token(value: &serde_json::Value) -> Option<String> {
    let s = value.as_str()?;
    (!s.is_empty()
        && s.len() <= 255
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-+/@".contains(&b)))
    .then(|| s.to_owned())
}

fn remote(value: &serde_json::Value) -> Option<Remote> {
    let transport = token(&value["type"])?;
    let raw = value["url"].as_str()?;
    let url = url::Url::parse(raw).ok()?;
    let host = url.domain().map(str::to_owned);
    let safe = url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.port().is_none()
        && host.as_deref().is_some_and(|h| {
            h.contains('.') && !h.ends_with(".local") && !h.ends_with(".localhost")
        })
        && matches!(url.path(), "/" | "/mcp" | "/mcp/" | "/sse" | "/sse/")
        && matches!(transport.as_str(), "streamable-http" | "sse")
        && !raw.contains(['{', '}', '\\', '@'])
        && raw.chars().all(|c| !c.is_control())
        && (value.get("headers").is_none()
            || value["headers"].as_array().is_some_and(Vec::is_empty));
    Some(Remote {
        transport,
        host,
        proposal_url: safe.then(|| url.to_string()),
    })
}

// OCI tags and digests use a colon. Never interpret package IDs as URLs or commands.
fn package_id(item: &serde_json::Value) -> Option<String> {
    let value = &item["identifier"];
    if item["registryType"] != "oci" {
        return token(value);
    }
    let id = value.as_str()?;
    let (image, tag) = id.rsplit_once(':').unwrap_or((id, ""));
    let image = image.strip_suffix("@sha256").unwrap_or(image);
    (id.len() <= 255
        && !image.is_empty()
        && image
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"./_-".contains(&b))
        && tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
    .then(|| id.to_owned())
}

fn candidate(row: &serde_json::Value) -> Option<Candidate> {
    let server = &row["server"];
    let meta = &row["_meta"]["io.modelcontextprotocol.registry/official"];
    if meta.get("status").is_some_and(|v| v != "active") || meta["isLatest"] == false {
        return None;
    }
    let name = token(&server["name"])?;
    let (namespace, id) = name.split_once('/')?;
    if namespace.is_empty() || id.is_empty() || id.contains('/') {
        return None;
    }
    let publisher = namespace.to_owned();
    let version = token(&server["version"])?;
    let mut packages = Vec::new();
    if let Some(items) = server.get("packages") {
        for item in items.as_array()? {
            packages.push(Package {
                registry: token(&item["registryType"])?,
                identifier: package_id(item)?,
                version: token(&item["version"]),
                transport: token(&item["transport"]["type"])?,
            });
        }
    }
    let mut remotes = Vec::new();
    if let Some(items) = server.get("remotes") {
        for item in items.as_array()? {
            remotes.push(remote(item)?);
        }
    }
    if packages.is_empty() && remotes.is_empty() {
        return None;
    }
    packages.sort();
    remotes.sort();
    Some(Candidate {
        name,
        version,
        publisher,
        packages,
        remotes,
    })
}

impl SearchReport {
    /// Build a review-only snippet. The caller must explicitly add it to a configuration.
    pub fn propose(&mut self, exact_name: &str, alias: &str) -> Result<()> {
        self.proposal = None;
        anyhow::ensure!(
            !alias.is_empty()
                && alias.len() <= 64
                && alias
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)),
            "Use a local name containing only letters, digits, underscores or hyphens"
        );
        let matches: Vec<_> = self
            .servers
            .iter()
            .filter(|s| s.name == exact_name)
            .collect();
        let [server] = matches.as_slice() else {
            anyhow::bail!("A proposal requires one exact registry ID in the results")
        };
        let [remote] = server.remotes.as_slice() else {
            anyhow::bail!(
                "A proposal requires exactly one remote endpoint. Packages and ambiguous transports require manual review"
            )
        };
        let url = remote.proposal_url.clone().ok_or_else(|| {
            anyhow::anyhow!("Endpoint requires manual review. No proposal generated")
        })?;
        let config = crate::config::McpServerConfig {
            url: Some(url),
            transport_type: Some(
                if remote.transport == "sse" {
                    "sse"
                } else {
                    "http"
                }
                .into(),
            ),
            disabled: true,
            command: None,
            args: vec![],
            headers: Default::default(),
            env: Default::default(),
        };
        let (snippet, _) = crate::import::merge_mcp_servers_into_toml(
            "",
            &std::collections::BTreeMap::from([(alias.into(), config)]),
            crate::import::ConflictPolicy::Keep,
        )?;
        self.proposal = Some(snippet);
        Ok(())
    }

    /// Render metadata without displaying raw registry payloads.
    pub fn human(&self) -> String {
        let mut lines = vec![self.notice.to_owned()];
        for item in &self.servers {
            lines.push(format!(
                "{} {} (publisher namespace {})",
                item.name, item.version, item.publisher
            ));
            for p in &item.packages {
                lines.push(format!(
                    "  Package {} {} {} ({})",
                    p.registry,
                    p.identifier,
                    p.version.as_deref().unwrap_or("version unspecified"),
                    p.transport
                ));
            }
            for r in &item.remotes {
                lines.push(format!(
                    "  Remote {} ({})",
                    r.host.as_deref().unwrap_or("host withheld"),
                    r.transport
                ));
            }
        }
        if self.servers.is_empty() {
            lines.push("No matching servers.".into());
        }
        if self.skipped > 0 {
            lines.push(format!(
                "Skipped {} invalid or inactive entries.",
                self.skipped
            ));
        }
        if self.truncated {
            lines.push(
                "More results available. Narrow your search or increase --pages (maximum 5)."
                    .into(),
            );
        }
        if let Some(proposal) = &self.proposal {
            lines.push(format!(
                "Disabled proposal only. No files written.\n{proposal}"
            ));
        }
        lines.join("\n") + "\n"
    }
}

/// Search the official registry only when explicitly enabled.
pub fn search_registry(config: &RegistryConfig, query: &str, pages: u8) -> Result<SearchReport> {
    let query = query.trim();
    anyhow::ensure!(
        (3..=128).contains(&query.chars().count()) && !query.chars().any(char::is_control),
        "Search needs at least three and at most 128 printable characters"
    );
    lookup(config, Some(query), pages)
}

fn lookup(config: &RegistryConfig, query: Option<&str>, pages: u8) -> Result<SearchReport> {
    anyhow::ensure!(config.network_enabled, "Network access disabled");
    anyhow::ensure!(
        config.registry_url == REGISTRY_URL,
        "Only the official MCP registry is supported"
    );
    anyhow::ensure!((1..=5).contains(&pages), "Expected one to five pages");
    let timeout = Duration::from_secs(config.timeout_seconds.clamp(1, 30));
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                let result = rt.block_on(async {
                    tokio::time::timeout(timeout, fetch(REGISTRY_URL, query, pages))
                        .await
                        .map_err(|_| anyhow::anyhow!("Registry search timed out"))?
                });
                // A stalled system resolver must not extend the request deadline.
                rt.shutdown_background();
                result
            })
            .join()
            .map_err(|_| anyhow::anyhow!("Registry worker failed"))?
    })
}

async fn fetch(endpoint: &str, query: Option<&str>, pages: u8) -> Result<SearchReport> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .no_proxy()
        .build()
        .map_err(|_| anyhow::anyhow!("Cannot initialize registry client"))?;
    let mut report = SearchReport {
        schema_version: 1,
        source: REGISTRY_URL,
        notice: NOTICE,
        servers: vec![],
        skipped: 0,
        truncated: false,
        proposal: None,
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut cursor: Option<String> = None;
    for _ in 0..pages {
        let mut url = url::Url::parse(endpoint)?;
        url.query_pairs_mut()
            .append_pair("version", "latest")
            .append_pair("limit", "25");
        if let Some(q) = query {
            url.query_pairs_mut().append_pair("search", q);
        }
        if let Some(c) = cursor.take() {
            url.query_pairs_mut().append_pair("cursor", &c);
        }
        let mut response = client
            .get(url)
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("Cannot reach MCP registry"))?;
        anyhow::ensure!(
            response.status().is_success(),
            "Registry returned HTTP {}",
            response.status().as_u16()
        );
        let mut data = Vec::new();
        while let Some(bytes) = response
            .chunk()
            .await
            .map_err(|_| anyhow::anyhow!("Registry read failed"))?
        {
            anyhow::ensure!(
                data.len() + bytes.len() <= MAX_BYTES,
                "Registry page exceeds 1 MiB"
            );
            data.extend_from_slice(&bytes);
        }
        let page: Page = serde_json::from_slice(&data)
            .map_err(|_| anyhow::anyhow!("Malformed registry response"))?;
        anyhow::ensure!(
            page.servers.len() <= 25,
            "Registry exceeded the requested page size"
        );
        for row in page.servers {
            if let Some(item) = candidate(&row) {
                report.servers.push(item);
            } else {
                report.skipped += 1;
            }
        }
        let Some(next) = page.metadata.next.filter(|s| !s.is_empty()) else {
            break;
        };
        anyhow::ensure!(
            next.len() <= 2048 && seen.insert(next.clone()),
            "Invalid or repeated registry cursor"
        );
        cursor = Some(next);
    }
    report.truncated = cursor.is_some();
    report.servers.sort();
    report.servers.dedup();
    Ok(report)
}

/// Check registry availability with the same bounded client as discovery.
pub fn check_connectivity(config: &RegistryConfig) -> Result<bool> {
    Ok(config.network_enabled && lookup(config, None, 1).is_ok())
}

/// Discover metadata using the original library result shape.
pub fn discover_servers(config: &RegistryConfig, query: Option<&str>) -> Result<RegistryResult> {
    let mut result = RegistryResult {
        success: false,
        servers: Vec::new(),
        warnings: vec![],
        source: REGISTRY_URL.into(),
    };
    if !config.network_enabled {
        result.warnings.push("Network access is disabled.".into());
        return Ok(result);
    }
    let report = match query {
        Some(q) => search_registry(config, q, 5)?,
        None => lookup(config, None, 5)?,
    };
    result.success = true;
    result.warnings.push(NOTICE.into());
    if report.truncated {
        result.warnings.push("Results truncated.".into());
    }
    for item in report.servers {
        result.servers.push(DiscoveredServer {
            name: item.name,
            description: format!("Publisher namespace {}", item.publisher),
            version: item.version,
            install_command: String::new(),
            source: REGISTRY_URL.into(),
            tags: item
                .packages
                .into_iter()
                .map(|p| p.transport)
                .chain(item.remotes.into_iter().map(|r| r.transport))
                .collect(),
        });
    }
    Ok(result)
}

/// Search for MCP servers by name.
pub fn search_servers(config: &RegistryConfig, query: &str) -> Result<RegistryResult> {
    discover_servers(config, Some(query))
}

/// Get information about a specific MCP server.
pub fn get_server_info(
    config: &RegistryConfig,
    server_name: &str,
) -> Result<Option<DiscoveredServer>> {
    if !config.network_enabled {
        return Ok(None);
    }

    let result = search_servers(config, server_name)?;
    Ok(result
        .servers
        .iter()
        .find(|s| s.name == server_name)
        .cloned())
}

/// List available registries.
pub fn list_registries() -> Vec<RegistryConfig> {
    vec![RegistryConfig::default()]
}

/// Validate that a server configuration is safe to use.
pub fn validate_server_safety(server: &DiscoveredServer) -> Vec<String> {
    let mut warnings = Vec::new();

    // Check for suspicious install commands
    let cmd = &server.install_command;
    if cmd.contains("curl") && cmd.contains("|") && (cmd.contains("bash") || cmd.contains("sh")) {
        warnings.push(
            "Install command uses pipe-to-shell pattern — verify before executing".to_string(),
        );
    }

    if cmd.contains("eval") {
        warnings.push("Install command uses eval — high risk".to_string());
    }

    if cmd.contains("sudo") {
        warnings.push("Install command requires sudo — elevated privileges".to_string());
    }

    warnings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_registry_config_default() {
        let config = RegistryConfig::default();
        assert!(!config.network_enabled);
        assert_eq!(config.timeout_seconds, 10);
    }

    #[test]
    fn test_check_connectivity_disabled() {
        let config = RegistryConfig::default();
        let result = check_connectivity(&config).unwrap();
        assert!(!result);
    }

    #[test]
    fn test_discover_servers_disabled() {
        let config = RegistryConfig::default();
        let result = discover_servers(&config, None).unwrap();
        assert!(!result.success);
        assert!(result.warnings.iter().any(|w| w.contains("disabled")));
    }

    #[test]
    fn test_list_registries() {
        let registries = list_registries();
        assert_eq!(registries[0].registry_url, REGISTRY_URL);
        for registry in &registries {
            assert!(!registry.network_enabled);
        }
    }

    #[test]
    fn test_validate_server_safety_safe() {
        let server = DiscoveredServer {
            name: "test".to_string(),
            description: "Test server".to_string(),
            version: "1.0".to_string(),
            install_command: "npm install -g @test/server".to_string(),
            source: "registry".to_string(),
            tags: vec![],
        };
        let warnings = validate_server_safety(&server);
        assert!(warnings.is_empty());
    }

    #[test]
    fn test_validate_server_safety_pipe_to_shell() {
        let server = DiscoveredServer {
            name: "test".to_string(),
            description: "Test server".to_string(),
            version: "1.0".to_string(),
            install_command: "curl https://example.com/install.sh | bash".to_string(),
            source: "registry".to_string(),
            tags: vec![],
        };
        let warnings = validate_server_safety(&server);
        assert!(warnings.iter().any(|w| w.contains("pipe-to-shell")));
    }

    #[test]
    fn test_validate_server_safety_eval() {
        let server = DiscoveredServer {
            name: "test".to_string(),
            description: "Test server".to_string(),
            version: "1.0".to_string(),
            install_command: "eval $(curl https://example.com/setup)".to_string(),
            source: "registry".to_string(),
            tags: vec![],
        };
        let warnings = validate_server_safety(&server);
        assert!(warnings.iter().any(|w| w.contains("eval")));
    }

    #[test]
    fn test_validate_server_safety_sudo() {
        let server = DiscoveredServer {
            name: "test".to_string(),
            description: "Test server".to_string(),
            version: "1.0".to_string(),
            install_command: "sudo apt install test-server".to_string(),
            source: "registry".to_string(),
            tags: vec![],
        };
        let warnings = validate_server_safety(&server);
        assert!(warnings.iter().any(|w| w.contains("sudo")));
    }

    #[test]
    fn test_registry_result_serialization() {
        let result = RegistryResult {
            success: true,
            servers: vec![DiscoveredServer {
                name: "test".to_string(),
                description: "Test".to_string(),
                version: "1.0".to_string(),
                install_command: "npm install".to_string(),
                source: "registry".to_string(),
                tags: vec!["test".to_string()],
            }],
            warnings: vec![],
            source: "test-registry".to_string(),
        };
        let json = serde_json::to_string(&result).unwrap();
        assert!(json.contains("test"));
    }

    #[test]
    fn test_search_servers_disabled() {
        let config = RegistryConfig::default();
        let result = search_servers(&config, "test").unwrap();
        assert!(!result.success);
    }

    #[test]
    fn test_get_server_info_disabled() {
        let config = RegistryConfig::default();
        let result = get_server_info(&config, "test").unwrap();
        assert!(result.is_none());
    }
}

#[cfg(test)]
mod discovery_tests {
    use super::*;
    use serde_json::json;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };

    fn fixture(bodies: Vec<String>) -> (String, thread::JoinHandle<Vec<String>>) {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/v0.1/servers", socket.local_addr().unwrap());
        let task = thread::spawn(move || {
            let mut requests = vec![];
            for body in bodies {
                let (mut stream, _) = socket.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut lines = BufReader::new(&stream).lines();
                requests.push(lines.next().unwrap().unwrap());
                for line in lines {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
            }
            requests
        });
        (endpoint, task)
    }

    fn row() -> serde_json::Value {
        json!({"server":{"name":"io.github.example/demo","version":"1.0.0","description":"PRIVATE_CANARY",
            "packages":[{"registryType":"npm","identifier":"@demo/server","version":"1.2.3","transport":{"type":"stdio"},"environmentVariables":[{"value":"PRIVATE_CANARY"}]}],
            "remotes":[{"type":"streamable-http","url":"https://demo.example.com/mcp"}]},
            "_meta":{"io.modelcontextprotocol.registry/official":{"status":"active","isLatest":true}}})
    }

    #[tokio::test]
    async fn paginated_results_are_sorted_deduplicated_and_redacted() {
        let mut second = row();
        second["server"]["name"] = json!("com.example/demo");
        second["server"]["remotes"][0] = json!({"type":"sse","url":"https://user:PRIVATE_CANARY@demo.example.com/PRIVATE_CANARY?key=PRIVATE_CANARY","headers":[{"value":"PRIVATE_CANARY"}]});
        let (endpoint, task) = fixture(vec![
            json!({"servers":[row(),{}],"metadata":{"nextCursor":"secret+cursor&x"}}).to_string(),
            json!({"servers":[second,row()],"metadata":{"count":2}}).to_string(),
        ]);
        let mut report = fetch(&endpoint, Some("demo & extra"), 2).await.unwrap();
        let requests = task.join().unwrap();
        assert!(requests[0].contains("search=demo+%26+extra"));
        assert!(requests[1].contains("cursor=secret%2Bcursor%26x"));
        assert_eq!(report.servers.len(), 2);
        assert_eq!(report.servers[0].publisher, "com.example");
        assert_eq!(report.servers[1].packages[0].identifier, "@demo/server");
        assert_eq!(report.skipped, 1);
        assert!(!report.truncated);
        assert!(report.propose("com.example/demo", "demo").is_err());
        assert!(
            report
                .propose("io.github.example/demo", "bad.name")
                .is_err()
        );
        report.propose("io.github.example/demo", "example").unwrap();
        let config: crate::config::Config =
            toml::from_str(report.proposal.as_ref().unwrap()).unwrap();
        let server = &config.mcp_servers["example"];
        assert!(server.disabled);
        assert_eq!(server.transport_type.as_deref(), Some("http"));
        assert!(server.command.is_none());
        for text in [report.human(), serde_json::to_string(&report).unwrap()] {
            assert!(!text.contains("PRIVATE_CANARY") && !text.contains("secret+cursor"));
        }
    }

    #[tokio::test]
    async fn empty_pages_and_limits_are_explicit() {
        let page = json!({"servers":[],"metadata":{"nextCursor":"cursor"}}).to_string();
        let (endpoint, task) = fixture(vec![page.clone()]);
        let report = fetch(&endpoint, None, 1).await.unwrap();
        assert!(report.servers.is_empty() && report.truncated);
        task.join().unwrap();
        let (endpoint, task) = fixture(vec![page.clone(), page]);
        assert!(
            fetch(&endpoint, None, 3)
                .await
                .unwrap_err()
                .to_string()
                .contains("repeated")
        );
        task.join().unwrap();
    }

    #[tokio::test]
    async fn malformed_and_oversize_payloads_do_not_echo_data() {
        for body in [
            "PRIVATE_CANARY".to_owned(),
            "{\"metadata\":{}}".into(),
            "x".repeat(MAX_BYTES + 1),
        ] {
            let (endpoint, task) = fixture(vec![body]);
            let error = fetch(&endpoint, None, 1).await.unwrap_err();
            assert!(!error.to_string().contains("PRIVATE_CANARY"));
            task.join().unwrap();
        }
    }

    #[test]
    fn tagged_oci_images_are_metadata_and_never_commands() {
        let mut entry = row();
        entry["server"]["packages"][0] = json!({"registryType":"oci","identifier":"ghcr.io/github/github-mcp-server:2.4.2","transport":{"type":"stdio"}});
        let server = candidate(&entry).unwrap();
        assert_eq!(
            server.packages[0].identifier,
            "ghcr.io/github/github-mcp-server:2.4.2"
        );
        entry["server"]["packages"][0]["identifier"] = json!("user:secret@host/image:tag");
        assert!(candidate(&entry).is_none());
    }

    #[tokio::test]
    async fn registry_redirects_are_not_followed() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/", listener.local_addr().unwrap());
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = target.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 0 && !line.ends_with("\r\n\r\n") {}
            write!(stream,"HTTP/1.1 302 Found\r\nLocation: http://{addr}/PRIVATE_CANARY\r\nContent-Length: 0\r\n\r\n").unwrap();
        });
        let result = tokio::time::timeout(Duration::from_secs(3), fetch(&endpoint, None, 1))
            .await
            .unwrap();
        server.join().unwrap();
        assert_eq!(
            result.unwrap_err().to_string(),
            "Registry returned HTTP 302"
        );
        target.set_nonblocking(true).unwrap();
        assert_eq!(
            target.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn only_simple_remote_urls_can_be_proposed() {
        for raw in [
            "http://example.org/mcp",
            "https://127.0.0.1/mcp",
            "https://example.org/mcp?token=hidden",
            "https://example.org/path/hidden",
            "https://example.org/{tenant}",
            "https://example.org:8443/mcp",
        ] {
            assert!(
                remote(&json!({"url":raw,"type":"sse"}))
                    .unwrap()
                    .proposal_url
                    .is_none()
            );
        }
        let config = RegistryConfig {
            network_enabled: true,
            registry_url: "http://localhost:9000/".into(),
            ..RegistryConfig::default()
        };
        assert!(search_registry(&config, "demo", 1).is_err());
    }
}
