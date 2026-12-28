//! Safe import of native agent/MCP configuration.
//!
//! Parses native MCP configuration files across all supported `McpAgent` formats,
//! normalizes vendor-specific fields into canonical `McpServerConfig` entries,
//! generates reviewable redacted diffs, detects cross-agent collisions, and
//! writes merged `[mcp_servers.<name>]` sections into `agentsync.toml` using
//! `toml_edit` without disturbing existing comments or formatting.
//!
//! Import is strictly offline and never resolves host environment variables
//! (never calls `secrets::resolve_secret_reference`).

use anyhow::{Context, Result};
use colored::Colorize;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, Value as TomlEditValue, value};

use crate::config::{Config, McpServerConfig};
use crate::mcp::McpAgent;
use crate::secrets;

/// Strategy for resolving conflicts with existing `agentsync.toml` entries
/// and cross-agent server name collisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum ConflictStrategy {
    /// Keep the existing `agentsync.toml` entry (or the first discovered agent on collision).
    #[default]
    Keep,
    /// Overwrite the existing `agentsync.toml` entry (or use the later agent on collision).
    Overwrite,
    /// Skip any conflicting or colliding server without writing it.
    Skip,
}

impl fmt::Display for ConflictStrategy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Keep => f.write_str("keep"),
            Self::Overwrite => f.write_str("overwrite"),
            Self::Skip => f.write_str("skip"),
        }
    }
}

/// A parsed MCP server configuration from a native agent.
///
/// Both `Debug` and `Serialize` redact all sensitive fields (command, args,
/// env, url, headers) so diffs, logs, and JSON reports never leak secrets.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NativeMcpServer {
    /// Server name.
    pub name: String,
    /// Command to run the server (for stdio transport).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(serialize_with = "serialize_import_command_opt")]
    pub command: Option<String>,
    /// Arguments for the command.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[serde(serialize_with = "serialize_import_args")]
    pub args: Vec<String>,
    /// Environment variables.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[serde(serialize_with = "serialize_import_env")]
    pub env: BTreeMap<String, String>,
    /// URL for HTTP/SSE transport.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(serialize_with = "serialize_import_url_opt")]
    pub url: Option<String>,
    /// HTTP headers (for remote servers).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[serde(serialize_with = "serialize_import_headers")]
    pub headers: BTreeMap<String, String>,
    /// Transport type (`stdio`, `http`, `sse`).
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub transport_type: Option<String>,
    /// Whether the server is disabled.
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl NativeMcpServer {
    /// Convert this native server into canonical `McpServerConfig`.
    pub fn to_mcp_server_config(&self) -> McpServerConfig {
        McpServerConfig {
            command: self.command.clone(),
            args: self.args.clone(),
            env: self.env.clone(),
            url: self.url.clone(),
            headers: self.headers.clone(),
            transport_type: self.transport_type.clone(),
            disabled: self.disabled,
        }
    }

    /// Construct a `NativeMcpServer` from a canonical `McpServerConfig`.
    pub fn from_mcp_server_config(name: String, config: &McpServerConfig) -> Self {
        Self {
            name,
            command: config.command.clone(),
            args: config.args.clone(),
            env: config.env.clone(),
            url: config.url.clone(),
            headers: config.headers.clone(),
            transport_type: config.transport_type.clone(),
            disabled: config.disabled,
        }
    }
}

impl fmt::Debug for NativeMcpServer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("NativeMcpServer")
            .field("name", &self.name)
            .field(
                "command",
                &self.command.as_deref().map(redact_import_command),
            )
            .field("args", &secrets::redact_args(&self.args))
            .field("env", &redact_import_env(&self.env))
            .field("url", &self.url.as_deref().map(secrets::redact_url))
            .field("headers", &redact_import_headers(&self.headers))
            .field("transport_type", &self.transport_type)
            .field("disabled", &self.disabled)
            .finish()
    }
}

fn redact_import_command(command: &str) -> String {
    secrets::redact_args(&[command.to_string()])
        .into_iter()
        .next()
        .unwrap_or_default()
}

fn redact_import_env(env: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    env.iter()
        .enumerate()
        .map(|(index, (_, value))| {
            let classification = if secrets::is_environment_reference(value) {
                "environment-reference"
            } else {
                "<redacted>"
            };
            (format!("entry_{}", index + 1), classification.to_string())
        })
        .collect()
}

fn redact_import_headers(headers: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    headers
        .iter()
        .enumerate()
        .map(|(index, (_, value))| {
            let classification = if secrets::is_header_environment_reference(value) {
                "environment-reference"
            } else {
                "<redacted>"
            };
            (format!("entry_{}", index + 1), classification.to_string())
        })
        .collect()
}

fn serialize_import_command_opt<S>(
    command: &Option<String>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    match command {
        Some(cmd) => serializer.serialize_some(&redact_import_command(cmd)),
        None => serializer.serialize_none(),
    }
}

fn serialize_import_url_opt<S>(
    url: &Option<String>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    match url {
        Some(u) => serializer.serialize_some(&secrets::redact_url(u)),
        None => serializer.serialize_none(),
    }
}

fn serialize_import_args<S>(args: &[String], serializer: S) -> std::result::Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    secrets::redact_args(args).serialize(serializer)
}

fn serialize_import_env<S>(
    env: &BTreeMap<String, String>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    redact_import_env(env).serialize(serializer)
}

fn serialize_import_headers<S>(
    headers: &BTreeMap<String, String>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    redact_import_headers(headers).serialize(serializer)
}

/// A parsed instruction file from a native agent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NativeInstruction {
    /// Agent ID.
    pub agent: String,
    /// File path relative to project root.
    pub path: String,
    /// Content of the instruction file.
    pub content: String,
}

/// Result of parsing a native configuration.
#[derive(Debug, Clone, Serialize)]
pub struct NativeConfig {
    /// Agent ID.
    pub agent: String,
    /// MCP servers found.
    pub mcp_servers: Vec<NativeMcpServer>,
    /// Instruction files found.
    pub instructions: Vec<NativeInstruction>,
    /// Source files parsed.
    pub source_files: Vec<String>,
}

/// A cross-agent collision where two native MCP config files define the same
/// server name with different normalized configurations.
#[derive(Debug, Clone, Serialize)]
pub struct McpCollision {
    /// Colliding server name.
    pub name: String,
    /// Agents that defined this server differently.
    pub agents: Vec<String>,
    /// Redacted definitions by agent ID.
    pub definitions: Vec<(String, NativeMcpServer)>,
    /// Human-readable description of how `--on-conflict` resolved the collision.
    pub resolution: String,
}

/// A diff between imported and existing configuration.
#[derive(Debug, Clone, Serialize)]
pub struct ImportDiff {
    /// Agent ID.
    pub agent: String,
    /// MCP servers that would be added.
    pub mcp_added: Vec<NativeMcpServer>,
    /// MCP servers that would be modified (`name`, `incoming`, `existing`).
    pub mcp_modified: Vec<(String, NativeMcpServer, NativeMcpServer)>,
    /// Instructions that would be added.
    pub instructions_added: Vec<NativeInstruction>,
    /// Instructions that would be modified.
    pub instructions_modified: Vec<(String, NativeInstruction, NativeInstruction)>,
}

impl ImportDiff {
    /// Check if there are no changes.
    pub fn is_empty(&self) -> bool {
        self.mcp_added.is_empty()
            && self.mcp_modified.is_empty()
            && self.instructions_added.is_empty()
            && self.instructions_modified.is_empty()
    }

    /// Get the total number of changes.
    pub fn change_count(&self) -> usize {
        self.mcp_added.len()
            + self.mcp_modified.len()
            + self.instructions_added.len()
            + self.instructions_modified.len()
    }
}

/// Result of an import operation.
#[derive(Debug, Clone, Serialize)]
pub struct ImportResult {
    /// Agent ID.
    pub agent: String,
    /// Configuration diff.
    pub diff: ImportDiff,
    /// Warnings during import.
    pub warnings: Vec<String>,
    /// Whether the import was successful.
    pub success: bool,
}

/// Per-agent import count summary (used in CLI and JSON reports).
#[derive(Debug, Clone, Serialize)]
pub struct AgentImportSummary {
    /// Canonical MCP agent ID.
    pub agent: String,
    /// Source file path (relative to project root when inside the repository).
    pub source_file: String,
    /// Total servers discovered in this file.
    pub discovered: usize,
    /// Servers added relative to existing `agentsync.toml`.
    pub added: usize,
    /// Servers differing from existing `agentsync.toml`.
    pub modified: usize,
    /// Servers identical to existing `agentsync.toml`.
    pub unchanged: usize,
    /// Servers skipped due to conflict policy or collision.
    pub skipped: usize,
    /// Non-fatal parse/normalization warnings for this agent.
    pub warnings: Vec<String>,
}

/// Complete multi-agent MCP import plan.
///
/// Raw `McpServerConfig` values in `servers_to_write` are skipped during
/// serialization so JSON output is guaranteed to contain only redacted views.
#[derive(Debug, Clone, Serialize)]
pub struct McpImportPlan {
    /// Per-agent summaries.
    pub agents: Vec<AgentImportSummary>,
    /// Servers that will be newly added (redacted).
    pub added: Vec<NativeMcpServer>,
    /// Servers that differ from existing config: `(name, incoming, existing)` (redacted).
    pub modified: Vec<(String, NativeMcpServer, NativeMcpServer)>,
    /// Cross-agent server name collisions.
    pub collisions: Vec<McpCollision>,
    /// General warnings (e.g. unsupported vendor fields).
    pub warnings: Vec<String>,
    /// Plaintext secret warnings.
    pub secret_warnings: Vec<String>,
    /// Number of secret values replaced with `${ENV_VAR}` placeholders.
    pub redacted_secret_count: usize,
    /// Conflict strategy applied when constructing this plan.
    pub on_conflict: ConflictStrategy,
    /// Final server definitions ready to write into `agentsync.toml` (never serialized).
    #[serde(skip)]
    pub servers_to_write: BTreeMap<String, McpServerConfig>,
}

impl McpImportPlan {
    /// Returns true if no servers would be written to `agentsync.toml`.
    pub fn is_empty(&self) -> bool {
        self.servers_to_write.is_empty()
    }
}

/// Discover all project-level `McpAgent` config files present under `project_root`.
///
/// Global user-level configs (such as `McpAgent::ClaudeDesktop`) are excluded.
/// Shared config paths (for example `.mcp.json` shared by Claude Code, Command Code,
/// and MiniMax, or `.vscode/mcp.json` shared by Copilot and VS Code) are deduplicated
/// so each physical file is parsed only once.
pub fn discover_project_mcp_agents(project_root: &Path) -> Vec<(McpAgent, PathBuf)> {
    let mut discovered = Vec::new();
    let mut seen_paths = BTreeSet::new();

    for &agent in McpAgent::all() {
        if agent.is_global() {
            continue;
        }
        let Some(path) = agent.resolved_config_path(project_root) else {
            continue;
        };
        if !path.is_file() {
            continue;
        }
        let dedup_key = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if seen_paths.insert(dedup_key) {
            discovered.push((agent, path));
        }
    }

    discovered
}

/// Resolve target agents from an optional `--targets` list, or auto-discover
/// all project-level MCP configs when `targets` is `None` or empty.
///
/// Global agents like `claude-desktop` are only included when explicitly
/// requested in `targets`.
pub fn resolve_target_agents(
    project_root: &Path,
    targets: Option<&[String]>,
) -> Result<Vec<(McpAgent, PathBuf)>> {
    let Some(target_ids) = targets.filter(|list| !list.is_empty()) else {
        return Ok(discover_project_mcp_agents(project_root));
    };

    let mut resolved = Vec::new();
    let mut seen_agents = BTreeSet::new();

    for raw_id in target_ids {
        let trimmed = raw_id.trim();
        if trimmed.is_empty() {
            continue;
        }
        let agent = McpAgent::from_id(trimmed).ok_or_else(|| {
            let valid: Vec<&str> = McpAgent::all().iter().map(McpAgent::id).collect();
            anyhow::anyhow!(
                "Unknown MCP target agent '{trimmed}'. Supported targets: {}",
                valid.join(", ")
            )
        })?;
        if !seen_agents.insert(agent.id()) {
            continue;
        }
        let Some(path) = agent.resolved_config_path(project_root) else {
            anyhow::bail!(
                "Cannot resolve MCP configuration path for target '{}'",
                agent.id()
            );
        };
        if path.is_file() {
            resolved.push((agent, path));
        }
    }

    Ok(resolved)
}

/// Parse and normalize all MCP servers from a specific agent's native config file
/// by reusing its `McpFormatter::parse_existing` implementation.
pub fn parse_agent_mcp_file(
    agent: McpAgent,
    config_path: &Path,
) -> Result<(Vec<NativeMcpServer>, Vec<String>)> {
    if !config_path.exists() {
        return Ok((Vec::new(), Vec::new()));
    }

    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- config_path is resolved from McpAgent::resolved_config_path
    let content = fs::read_to_string(config_path)
        .with_context(|| format!("Failed to read {}", config_path.display()))?;

    parse_agent_mcp_content(agent, &content)
        .with_context(|| format!("Failed to parse {}", config_path.display()))
}

/// Parse and normalize MCP servers from raw file content for a given `McpAgent`.
pub fn parse_agent_mcp_content(
    agent: McpAgent,
    content: &str,
) -> Result<(Vec<NativeMcpServer>, Vec<String>)> {
    let formatter = agent.formatter();
    let raw_servers = formatter.parse_existing(content)?;
    let mut servers = Vec::with_capacity(raw_servers.len());
    let mut warnings = Vec::new();

    for (name, raw_value) in raw_servers {
        let (config, mut server_warnings) = normalize_server_value(agent, &name, &raw_value)?;
        warnings.append(&mut server_warnings);
        servers.push(NativeMcpServer::from_mcp_server_config(name, &config));
    }

    Ok((servers, warnings))
}

/// Normalize a raw JSON `Value` produced by `McpFormatter::parse_existing` into
/// a canonical `McpServerConfig`, handling all agent-specific field mappings.
pub fn normalize_server_value(
    agent: McpAgent,
    server_name: &str,
    raw: &Value,
) -> Result<(McpServerConfig, Vec<String>)> {
    let obj = raw.as_object().ok_or_else(|| {
        anyhow::anyhow!(
            "MCP server '{server_name}' in {} config must be an object",
            agent.id()
        )
    })?;

    let mut warnings = Vec::new();
    let mut command: Option<String> = None;
    let mut args: Vec<String> = Vec::new();
    let mut env: BTreeMap<String, String> = BTreeMap::new();
    let mut url: Option<String> = None;
    let mut headers: BTreeMap<String, String> = BTreeMap::new();
    let mut transport_type: Option<String> = None;
    let mut disabled = false;
    let mut explicit_disabled = false;

    let is_opencode_style = matches!(agent, McpAgent::OpenCode | McpAgent::KiloCode);

    // Command & args (supports both standard string+args and OpenCode/KiloCode command array)
    if let Some(cmd_val) = obj.get("command") {
        match cmd_val {
            Value::String(s) => {
                command = Some(s.clone());
            }
            Value::Array(parts) => {
                let mut iter = parts.iter().filter_map(Value::as_str);
                if let Some(first) = iter.next() {
                    command = Some(first.to_string());
                    args.extend(iter.map(str::to_string));
                }
            }
            _ => {
                warnings.push(format!(
                    "Server '{server_name}' in {} has non-string/non-array 'command' field (ignored)",
                    agent.id()
                ));
            }
        }
    }

    if let Some(args_val) = obj.get("args") {
        if let Some(arr) = args_val.as_array() {
            for item in arr {
                if let Some(s) = item.as_str() {
                    args.push(s.to_string());
                } else {
                    args.push(item.to_string());
                }
            }
        } else {
            warnings.push(format!(
                "Server '{server_name}' in {} has non-array 'args' field (ignored)",
                agent.id()
            ));
        }
    }

    // Environment variables: `env` (standard) and `environment` (OpenCode / KiloCode)
    if let Some(env_obj) = obj.get("env").and_then(Value::as_object) {
        insert_string_map(&mut env, env_obj);
    }
    if let Some(env_obj) = obj.get("environment").and_then(Value::as_object) {
        insert_string_map(&mut env, env_obj);
    }

    // URL: `url` (standard) and `serverUrl` (Antigravity)
    if let Some(u) = obj.get("url").and_then(Value::as_str) {
        url = Some(u.to_string());
    } else if let Some(u) = obj.get("serverUrl").and_then(Value::as_str) {
        url = Some(u.to_string());
    }

    // Headers: `headers` (standard) and `http_headers` (Codex)
    if let Some(headers_obj) = obj.get("headers").and_then(Value::as_object) {
        insert_string_map(&mut headers, headers_obj);
    }
    if let Some(headers_obj) = obj.get("http_headers").and_then(Value::as_object) {
        insert_string_map(&mut headers, headers_obj);
    }

    // Transport type: `type` (standard) and `transport` (Kimi: `transport: "sse"`)
    if let Some(t) = obj.get("type").and_then(Value::as_str) {
        if is_opencode_style && matches!(t, "local" | "remote") {
            // OpenCode/KiloCode use `"local"` / `"remote"` wrappers; canonical config infers this from command vs url.
        } else {
            transport_type = Some(t.to_string());
        }
    }
    if transport_type.is_none()
        && let Some(t) = obj.get("transport").and_then(Value::as_str)
    {
        transport_type = Some(t.to_string());
    }

    // Disabled flag: `disabled` (standard / Kiro) or `enabled` (OpenCode / KiloCode)
    if let Some(d) = obj.get("disabled").and_then(Value::as_bool) {
        disabled = d;
        explicit_disabled = true;
    }
    if !explicit_disabled && let Some(e) = obj.get("enabled").and_then(Value::as_bool) {
        disabled = !e;
    }

    // Report unknown / vendor-only fields without discarding them silently
    // (Gemini's `trust` field is intentionally stripped per format specification.)
    for key in obj.keys() {
        let is_known = matches!(
            key.as_str(),
            "command"
                | "args"
                | "env"
                | "environment"
                | "url"
                | "serverUrl"
                | "headers"
                | "http_headers"
                | "type"
                | "transport"
                | "disabled"
                | "enabled"
        ) || (agent == McpAgent::GeminiCli && key == "trust");

        if !is_known {
            warnings.push(format!(
                "Server '{server_name}' in {} has unsupported vendor field '{key}' (not imported)",
                agent.id()
            ));
        }
    }

    Ok((
        McpServerConfig {
            command,
            args,
            env,
            url,
            headers,
            transport_type,
            disabled,
        },
        warnings,
    ))
}

fn insert_string_map(
    target: &mut BTreeMap<String, String>,
    source: &serde_json::Map<String, Value>,
) {
    for (key, val) in source {
        let string_val = match val {
            Value::String(s) => s.clone(),
            Value::Null => continue,
            other => other.to_string(),
        };
        target.insert(key.clone(), string_val);
    }
}

/// Detect plaintext secrets across all fields of an `McpServerConfig`
/// (`env`, `headers`, `args`, `url`). Never includes secret values in warnings.
pub fn detect_server_plaintext_secrets(server_name: &str, server: &McpServerConfig) -> Vec<String> {
    let mut warnings = Vec::new();

    for warning in secrets::detect_plaintext_secrets(&server.env, &server.headers) {
        warnings.push(format!("Server '{server_name}': {warning}"));
    }

    if secrets::has_opaque_sensitive_argument(&server.args) {
        warnings.push(format!(
            "Server '{server_name}': Command arguments contain a plaintext sensitive value; replace it with an environment reference."
        ));
    }

    if let Some(ref url) = server.url
        && secrets::has_opaque_sensitive_url_value(url)
    {
        warnings.push(format!(
            "Server '{server_name}': URL contains a plaintext credential or sensitive query parameter; replace it with an environment reference."
        ));
    }

    warnings
}

/// Convert an arbitrary key or flag name into a valid uppercase `${ENV_VAR}` identifier.
fn sanitize_env_var_name(raw: &str, fallback: &str) -> String {
    let mut out = String::new();
    let mut prev_underscore = false;

    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_uppercase());
            prev_underscore = false;
        } else if !prev_underscore && !out.is_empty() {
            out.push('_');
            prev_underscore = true;
        }
    }

    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() {
        fallback.to_string()
    } else if trimmed.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("SECRET_{trimmed}")
    } else {
        trimmed
    }
}

/// Replace opaque sensitive literal values in an `McpServerConfig` with
/// `${ENV_VAR}` placeholders so written configs never persist plaintext secrets.
/// Existing environment references (`${VAR}`, `$VAR`, `Bearer ${VAR}`) are preserved.
pub fn redact_server_secrets_for_write(server: &McpServerConfig) -> (McpServerConfig, usize) {
    let mut sanitized = server.clone();
    let mut replaced = 0usize;

    // 1. Environment variables
    for (key, val) in &mut sanitized.env {
        if secrets::is_sensitive_key(key) && !secrets::is_environment_reference(val) {
            let placeholder = sanitize_env_var_name(key, "SECRET_VALUE");
            *val = format!("${{{placeholder}}}");
            replaced += 1;
        }
    }

    // 2. HTTP headers
    for (key, val) in &mut sanitized.headers {
        if secrets::is_sensitive_key(key) && !secrets::is_header_environment_reference(val) {
            let placeholder = sanitize_env_var_name(key, "HEADER_SECRET");
            if val.trim_start().starts_with("Bearer ") {
                *val = format!("Bearer ${{{placeholder}}}");
            } else {
                *val = format!("${{{placeholder}}}");
            }
            replaced += 1;
        }
    }

    // 3. Command arguments
    let (new_args, args_replaced) = redact_args_to_placeholders(&sanitized.args);
    sanitized.args = new_args;
    replaced += args_replaced;

    // 4. URL credentials and sensitive query parameters
    if let Some(ref url) = sanitized.url {
        let (new_url, url_replaced) = redact_url_to_placeholders(url);
        sanitized.url = Some(new_url);
        replaced += url_replaced;
    }

    (sanitized, replaced)
}

fn redact_args_to_placeholders(args: &[String]) -> (Vec<String>, usize) {
    let mut out = Vec::with_capacity(args.len());
    let mut replaced = 0usize;
    let mut pending_flag_env: Option<String> = None;

    for arg in args {
        if let Some(env_name) = pending_flag_env.take() {
            if !arg.trim().is_empty() && !secrets::is_header_environment_reference(arg) {
                out.push(format!("${{{env_name}}}"));
                replaced += 1;
            } else {
                out.push(arg.clone());
            }
            continue;
        }

        // Single-dash short sensitive flags like `-k`, `-p`, `-t`, `-sig`
        if let Some(short) = arg.strip_prefix('-')
            && !short.starts_with('-')
        {
            let norm = short.to_ascii_lowercase().replace(['-', '.'], "_");
            if matches!(norm.as_str(), "k" | "p" | "t" | "sig") || secrets::is_sensitive_key(&norm)
            {
                let env_name = match norm.as_str() {
                    "k" => "API_KEY".to_string(),
                    "p" => "PASSWORD".to_string(),
                    "t" => "TOKEN".to_string(),
                    "sig" => "SIGNATURE".to_string(),
                    _ => sanitize_env_var_name(&norm, "SECRET_ARG"),
                };
                pending_flag_env = Some(env_name);
                out.push(arg.clone());
                continue;
            }
            // Attached short flag value like `-tSECRET`
            if let Some(first_ch) = short.chars().next() {
                let first_len = first_ch.len_utf8();
                let (opt, val) = short.split_at(first_len);
                if !val.is_empty()
                    && !val.starts_with(['=', ':'])
                    && matches!(opt.to_ascii_lowercase().as_str(), "k" | "p" | "t")
                {
                    if !secrets::is_header_environment_reference(val) {
                        let env_name = match opt.to_ascii_lowercase().as_str() {
                            "k" => "API_KEY",
                            "p" => "PASSWORD",
                            _ => "TOKEN",
                        };
                        out.push(format!("-{opt}${{{env_name}}}"));
                        replaced += 1;
                    } else {
                        out.push(arg.clone());
                    }
                    continue;
                }
            }
        }

        // `--flag=value`, `--flag:value`, or `--flag` followed by next arg
        if arg.starts_with('-') {
            let trimmed = arg.trim_start_matches('-');
            let prefix = &arg[..arg.len() - trimmed.len()];
            if let Some((key, sep, val)) = split_operand(trimmed) {
                if is_sensitive_arg_name(key) {
                    if !val.trim().is_empty() && !secrets::is_header_environment_reference(val) {
                        let env_name = sanitize_env_var_name(key, "SECRET_ARG");
                        out.push(format!("{prefix}{key}{sep}${{{env_name}}}"));
                        replaced += 1;
                    } else {
                        out.push(arg.clone());
                    }
                    continue;
                }
                if val.contains("://") || val.starts_with("//") {
                    let (new_url, count) = redact_url_to_placeholders(val);
                    if count > 0 {
                        out.push(format!("{prefix}{key}{sep}{new_url}"));
                        replaced += count;
                        continue;
                    }
                }
                out.push(arg.clone());
                continue;
            }
            if is_sensitive_arg_name(trimmed) {
                pending_flag_env = Some(sanitize_env_var_name(trimmed, "SECRET_ARG"));
                out.push(arg.clone());
                continue;
            }
            out.push(arg.clone());
            continue;
        }

        // Positional URL argument
        if arg.contains("://") || arg.starts_with("//") {
            let (new_url, count) = redact_url_to_placeholders(arg);
            out.push(new_url);
            replaced += count;
            continue;
        }

        // Inline `key=value` or `key:value`
        if let Some((key, sep, val)) = split_operand(arg)
            && secrets::is_sensitive_key(key.trim().trim_start_matches('-'))
            && !val.trim().is_empty()
            && !secrets::is_header_environment_reference(val.trim())
        {
            let env_name = sanitize_env_var_name(key, "SECRET_VALUE");
            out.push(format!("{key}{sep}${{{env_name}}}"));
            replaced += 1;
            continue;
        }

        out.push(arg.clone());
    }

    (out, replaced)
}

fn is_sensitive_arg_name(key: &str) -> bool {
    secrets::is_sensitive_key(key) || matches!(key.to_ascii_lowercase().as_str(), "k" | "p" | "t")
}

fn split_operand(value: &str) -> Option<(&str, char, &str)> {
    let equals = value.find('=');
    let colon = value.find(':');
    let (offset, sep) = match (equals, colon) {
        (Some(e), Some(c)) if c < e => (c, ':'),
        (Some(e), _) => (e, '='),
        (None, Some(c)) => (c, ':'),
        (None, None) => return None,
    };
    Some((&value[..offset], sep, &value[offset + 1..]))
}

fn redact_url_to_placeholders(url: &str) -> (String, usize) {
    let mut replaced = 0usize;
    let (scheme_prefix, rest) = if let Some((scheme, after)) = url.split_once("://") {
        (format!("{scheme}://"), after)
    } else if let Some(after) = url.strip_prefix("//") {
        ("//".to_string(), after)
    } else {
        (String::new(), url)
    };

    let (without_fragment, fragment) = match rest.split_once('#') {
        Some((before, frag)) => (before, Some(frag)),
        None => (rest, None),
    };

    let authority_end = without_fragment
        .find(['/', '?'])
        .unwrap_or(without_fragment.len());
    let (authority, path_query) = without_fragment.split_at(authority_end);

    let new_authority = if let Some((userinfo, host)) = authority.rsplit_once('@') {
        let new_userinfo = if let Some((user, pass)) = userinfo.split_once(':') {
            let new_pass = if !pass.is_empty() && !secrets::is_environment_reference(pass) {
                replaced += 1;
                "${URL_PASSWORD}".to_string()
            } else {
                pass.to_string()
            };
            format!("{user}:{new_pass}")
        } else if !userinfo.is_empty() && !secrets::is_environment_reference(userinfo) {
            replaced += 1;
            "${URL_CREDENTIALS}".to_string()
        } else {
            userinfo.to_string()
        };
        format!("{new_userinfo}@{host}")
    } else {
        authority.to_string()
    };

    let (path, query) = match path_query.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (path_query, None),
    };

    let new_query = query.map(|q| {
        q.split_inclusive(['&', ';'])
            .map(|part| {
                let (param, sep) = match part.as_bytes().last() {
                    Some(b'&' | b';') => part.split_at(part.len() - 1),
                    _ => (part, ""),
                };
                if let Some((key, val)) = param.split_once('=')
                    && secrets::is_sensitive_url_query_key(key)
                    && !val.is_empty()
                    && !secrets::is_environment_reference(val)
                {
                    replaced += 1;
                    let env_name = sanitize_env_var_name(key, "URL_SECRET");
                    return format!("{key}=${{{env_name}}}{sep}");
                }
                part.to_string()
            })
            .collect::<String>()
    });

    let mut result = format!("{scheme_prefix}{new_authority}{path}");
    if let Some(q) = new_query {
        result.push('?');
        result.push_str(&q);
    }
    if let Some(f) = fragment {
        result.push('#');
        result.push_str(f);
    }

    (result, replaced)
}

/// Build a full multi-agent MCP import plan from discovered or selected agents.
pub fn plan_mcp_import_for_agents(
    project_root: &Path,
    agent_paths: &[(McpAgent, PathBuf)],
    existing_config: &Config,
    on_conflict: ConflictStrategy,
    redact_secrets: bool,
) -> Result<McpImportPlan> {
    let mut agent_summaries = Vec::new();
    let mut warnings = Vec::new();
    let mut secret_warnings = Vec::new();

    // Track per-server definitions across all parsed agents:
    // server_name -> Vec<(agent_id, McpServerConfig)>
    let mut discovered_by_server: BTreeMap<String, Vec<(String, McpServerConfig)>> =
        BTreeMap::new();
    // Track which servers came from which agent summary index
    let mut agent_server_names: Vec<(usize, Vec<String>)> = Vec::new();

    for (agent, path) in agent_paths {
        let rel_path = path
            .strip_prefix(project_root)
            .unwrap_or(path)
            .display()
            .to_string();
        let (parsed_servers, agent_warnings) = parse_agent_mcp_file(*agent, path)?;
        warnings.extend(agent_warnings.iter().cloned());

        let mut names = Vec::with_capacity(parsed_servers.len());
        for native in parsed_servers {
            let cfg = native.to_mcp_server_config();
            names.push(native.name.clone());
            discovered_by_server
                .entry(native.name)
                .or_default()
                .push((agent.id().to_string(), cfg));
        }

        let summary_idx = agent_summaries.len();
        agent_summaries.push(AgentImportSummary {
            agent: agent.id().to_string(),
            source_file: rel_path,
            discovered: names.len(),
            added: 0,
            modified: 0,
            unchanged: 0,
            skipped: 0,
            warnings: agent_warnings,
        });
        agent_server_names.push((summary_idx, names));
    }

    // Resolve cross-agent collisions and build the merged incoming server map
    let mut collisions = Vec::new();
    let mut resolved_incoming: BTreeMap<String, McpServerConfig> = BTreeMap::new();
    let mut skipped_servers: BTreeSet<String> = BTreeSet::new();

    for (name, entries) in discovered_by_server {
        // Deduplicate identical definitions across agents
        let mut distinct: Vec<(String, McpServerConfig)> = Vec::new();
        for (agent_id, cfg) in &entries {
            if !distinct.iter().any(|(_, existing)| existing == cfg) {
                distinct.push((agent_id.clone(), cfg.clone()));
            }
        }

        if distinct.len() <= 1 {
            if let Some((_, cfg)) = distinct.into_iter().next() {
                resolved_incoming.insert(name, cfg);
            }
        } else {
            let involved_agents: Vec<String> = entries.iter().map(|(id, _)| id.clone()).collect();
            let redacted_defs: Vec<(String, NativeMcpServer)> = entries
                .iter()
                .map(|(id, cfg)| {
                    (
                        id.clone(),
                        NativeMcpServer::from_mcp_server_config(name.clone(), cfg),
                    )
                })
                .collect();

            let resolution = match on_conflict {
                ConflictStrategy::Keep => {
                    let (winner_agent, winner_cfg) = entries[0].clone();
                    resolved_incoming.insert(name.clone(), winner_cfg);
                    format!("kept definition from '{winner_agent}'")
                }
                ConflictStrategy::Overwrite => {
                    let (winner_agent, winner_cfg) = entries.last().cloned().unwrap();
                    resolved_incoming.insert(name.clone(), winner_cfg);
                    format!("overwritten with definition from '{winner_agent}'")
                }
                ConflictStrategy::Skip => {
                    skipped_servers.insert(name.clone());
                    "skipped due to --on-conflict=skip".to_string()
                }
            };

            collisions.push(McpCollision {
                name,
                agents: involved_agents,
                definitions: redacted_defs,
                resolution,
            });
        }
    }

    // Detect plaintext secrets, optionally redact to ${ENV_VAR} placeholders,
    // and compare against existing_config.mcp_servers
    let mut added = Vec::new();
    let mut modified = Vec::new();
    let mut servers_to_write = BTreeMap::new();
    let mut redacted_secret_count = 0usize;

    let mut added_names = BTreeSet::new();
    let mut modified_names = BTreeSet::new();
    let mut unchanged_names = BTreeSet::new();

    for (name, raw_cfg) in resolved_incoming {
        let server_secret_warnings = detect_server_plaintext_secrets(&name, &raw_cfg);
        secret_warnings.extend(server_secret_warnings);

        let final_cfg = if redact_secrets {
            let (sanitized, count) = redact_server_secrets_for_write(&raw_cfg);
            redacted_secret_count += count;
            sanitized
        } else {
            raw_cfg
        };

        let incoming_native = NativeMcpServer::from_mcp_server_config(name.clone(), &final_cfg);

        match existing_config.mcp_servers.get(&name) {
            None => {
                added_names.insert(name.clone());
                added.push(incoming_native);
                servers_to_write.insert(name, final_cfg);
            }
            Some(existing_cfg) => {
                if existing_cfg != &final_cfg {
                    let existing_native =
                        NativeMcpServer::from_mcp_server_config(name.clone(), existing_cfg);
                    modified.push((name.clone(), incoming_native, existing_native));
                    match on_conflict {
                        ConflictStrategy::Overwrite => {
                            modified_names.insert(name.clone());
                            servers_to_write.insert(name, final_cfg);
                        }
                        ConflictStrategy::Keep | ConflictStrategy::Skip => {
                            skipped_servers.insert(name);
                        }
                    }
                } else {
                    unchanged_names.insert(name);
                }
            }
        }
    }

    // Populate per-agent counts
    for (idx, names) in agent_server_names {
        let summary = &mut agent_summaries[idx];
        for name in names {
            if added_names.contains(&name) {
                summary.added += 1;
            } else if modified_names.contains(&name) {
                summary.modified += 1;
            } else if skipped_servers.contains(&name) {
                summary.skipped += 1;
            } else if unchanged_names.contains(&name) {
                summary.unchanged += 1;
            }
        }
    }

    Ok(McpImportPlan {
        agents: agent_summaries,
        added,
        modified,
        collisions,
        warnings,
        secret_warnings,
        redacted_secret_count,
        on_conflict,
        servers_to_write,
    })
}

/// Merge `[mcp_servers.<name>]` entries into an existing TOML string using `toml_edit`,
/// preserving existing comments, formatting, key order, and unrelated sections.
pub fn merge_mcp_servers_into_toml(
    existing_toml: &str,
    servers: &BTreeMap<String, McpServerConfig>,
    conflict: ConflictStrategy,
) -> Result<String> {
    if servers.is_empty() {
        return Ok(existing_toml.to_string());
    }

    let mut doc = existing_toml
        .parse::<DocumentMut>()
        .context("Failed to parse existing agentsync.toml for editing")?;

    let mcp_servers_item = doc.entry("mcp_servers").or_insert_with(|| {
        let mut table = Table::new();
        table.set_implicit(true);
        Item::Table(table)
    });

    let mcp_servers_table = mcp_servers_item
        .as_table_mut()
        .context("'mcp_servers' in agentsync.toml must be a TOML table")?;

    for (name, server) in servers {
        if mcp_servers_table.contains_key(name) && conflict != ConflictStrategy::Overwrite {
            continue;
        }
        mcp_servers_table.insert(name, Item::Table(mcp_server_to_toml_table(server)));
    }

    Ok(doc.to_string())
}

fn mcp_server_to_toml_table(server: &McpServerConfig) -> Table {
    let mut table = Table::new();

    if let Some(ref cmd) = server.command {
        table.insert("command", value(cmd.as_str()));
    }

    if !server.args.is_empty() {
        let mut arr = Array::new();
        for arg in &server.args {
            arr.push(arg.as_str());
        }
        table.insert("args", value(arr));
    }

    if let Some(ref url) = server.url {
        table.insert("url", value(url.as_str()));
    }

    if let Some(ref transport_type) = server.transport_type {
        table.insert("type", value(transport_type.as_str()));
    }

    if !server.env.is_empty() {
        let mut inline = InlineTable::new();
        for (k, v) in &server.env {
            inline.insert(k, TomlEditValue::from(v.as_str()));
        }
        table.insert("env", value(inline));
    }

    if !server.headers.is_empty() {
        let mut inline = InlineTable::new();
        for (k, v) in &server.headers {
            inline.insert(k, TomlEditValue::from(v.as_str()));
        }
        table.insert("headers", value(inline));
    }

    if server.disabled {
        table.insert("disabled", value(true));
    }

    table
}

/// Write merged `[mcp_servers.<name>]` entries into `config_path`, preserving
/// existing comments and formatting, and verify the updated TOML loads cleanly.
pub fn write_mcp_import_to_config(
    config_path: &Path,
    servers: &BTreeMap<String, McpServerConfig>,
    conflict: ConflictStrategy,
) -> Result<()> {
    if servers.is_empty() {
        return Ok(());
    }

    if let Some(parent) = config_path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create directory {}", parent.display()))?;
    }

    let existing_content = if config_path.exists() {
        // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- config_path is the discovered project config
        fs::read_to_string(config_path)
            .with_context(|| format!("Failed to read {}", config_path.display()))?
    } else {
        String::new()
    };

    let updated = merge_mcp_servers_into_toml(&existing_content, servers, conflict)?;

    // Validate before writing to disk
    let _: Config = toml::from_str(&updated)
        .context("Generated agentsync.toml failed validation after MCP import")?;

    fs::write(config_path, updated)
        .with_context(|| format!("Failed to write {}", config_path.display()))?;

    Ok(())
}

/// Render a redacted human-readable preview of an `McpImportPlan`.
///
/// Safe for both CLI dry-run output and `agentsync init --wizard` previews:
/// never prints raw secret values or raw environment/header keys.
pub fn render_mcp_import_preview(plan: &McpImportPlan, use_color: bool) -> Vec<String> {
    let mut lines = Vec::new();

    if plan.agents.is_empty() {
        lines.push("No native MCP configuration files found.".to_string());
        return lines;
    }

    lines.push(if use_color {
        "Discovered native MCP configs:".bold().to_string()
    } else {
        "Discovered native MCP configs:".to_string()
    });
    for agent in &plan.agents {
        lines.push(format!(
            "  • {} ({}) — {} server(s) found ({} new, {} modified, {} unchanged, {} skipped)",
            agent.agent,
            agent.source_file,
            agent.discovered,
            agent.added,
            agent.modified,
            agent.unchanged,
            agent.skipped
        ));
    }

    if !plan.added.is_empty() {
        lines.push(String::new());
        lines.push(if use_color {
            "MCP servers to add:".green().bold().to_string()
        } else {
            "MCP servers to add:".to_string()
        });
        for server in &plan.added {
            lines.push(format!("  + {}", format_redacted_server_summary(server)));
        }
    }

    if !plan.modified.is_empty() {
        lines.push(String::new());
        lines.push(if use_color {
            "MCP servers with existing definitions:"
                .yellow()
                .bold()
                .to_string()
        } else {
            "MCP servers with existing definitions:".to_string()
        });
        for (name, incoming, existing) in &plan.modified {
            let action = match plan.on_conflict {
                ConflictStrategy::Overwrite => "overwrite",
                ConflictStrategy::Keep => "keep existing",
                ConflictStrategy::Skip => "skip",
            };
            lines.push(format!("  ~ {name} ({action})"));
            lines.push(format!(
                "      existing: {}",
                format_redacted_server_summary(existing)
            ));
            lines.push(format!(
                "      incoming: {}",
                format_redacted_server_summary(incoming)
            ));
        }
    }

    if !plan.collisions.is_empty() {
        lines.push(String::new());
        lines.push(if use_color {
            "Cross-agent MCP server collisions:"
                .red()
                .bold()
                .to_string()
        } else {
            "Cross-agent MCP server collisions:".to_string()
        });
        for collision in &plan.collisions {
            lines.push(format!(
                "  ! '{}' defined differently in [{}] -> {}",
                collision.name,
                collision.agents.join(", "),
                collision.resolution
            ));
        }
    }

    if !plan.secret_warnings.is_empty() {
        lines.push(String::new());
        lines.push(if use_color {
            "Secret warnings:".yellow().bold().to_string()
        } else {
            "Secret warnings:".to_string()
        });
        for warning in &plan.secret_warnings {
            lines.push(format!("  ⚠ {warning}"));
        }
        if plan.redacted_secret_count > 0 {
            lines.push(format!(
                "  ℹ {} plaintext secret value(s) will be replaced with ${{ENV_VAR}} placeholders when writing.",
                plan.redacted_secret_count
            ));
        }
    }

    if !plan.warnings.is_empty() {
        lines.push(String::new());
        lines.push(if use_color {
            "Warnings:".yellow().bold().to_string()
        } else {
            "Warnings:".to_string()
        });
        for warning in &plan.warnings {
            lines.push(format!("  ! {warning}"));
        }
    }

    lines
}

fn format_redacted_server_summary(server: &NativeMcpServer) -> String {
    let mut parts = Vec::new();
    if let Some(ref cmd) = server.command {
        let mut cmd_str = redact_import_command(cmd);
        let redacted_args = secrets::redact_args(&server.args);
        if !redacted_args.is_empty() {
            cmd_str.push(' ');
            cmd_str.push_str(&redacted_args.join(" "));
        }
        parts.push(format!("cmd={cmd_str}"));
    }
    if let Some(ref url) = server.url {
        parts.push(format!("url={}", secrets::redact_url(url)));
    }
    if let Some(ref transport) = server.transport_type {
        parts.push(format!("type={transport}"));
    }
    if !server.env.is_empty() {
        parts.push(format!("env=<redacted: {} entries>", server.env.len()));
    }
    if !server.headers.is_empty() {
        parts.push(format!(
            "headers=<redacted: {} entries>",
            server.headers.len()
        ));
    }
    if server.disabled {
        parts.push("disabled=true".to_string());
    }
    format!("{} ({})", server.name, parts.join(", "))
}

// =============================================================================
// Legacy / Convenience Single-Agent Helpers (preserved & upgraded)
// =============================================================================

/// Parse MCP servers from Claude's `.mcp.json`.
pub fn parse_claud_mcp(project_root: &Path) -> Result<Vec<NativeMcpServer>> {
    let mcp_path = project_root.join(".mcp.json");
    let (servers, _) = parse_agent_mcp_file(McpAgent::ClaudeCode, &mcp_path)?;
    Ok(servers)
}

/// Parse MCP servers from VS Code's `.vscode/mcp.json`.
pub fn parse_vscode_mcp(project_root: &Path) -> Result<Vec<NativeMcpServer>> {
    let mcp_path = project_root.join(".vscode/mcp.json");
    let (servers, _) = parse_agent_mcp_file(McpAgent::VsCode, &mcp_path)?;
    Ok(servers)
}

/// Parse MCP servers from Cursor's `.cursor/mcp.json`.
pub fn parse_cursor_mcp(project_root: &Path) -> Result<Vec<NativeMcpServer>> {
    let mcp_path = project_root.join(".cursor/mcp.json");
    let (servers, _) = parse_agent_mcp_file(McpAgent::Cursor, &mcp_path)?;
    Ok(servers)
}

/// Parse instruction files from an agent.
pub fn parse_instructions(project_root: &Path, agent: &str) -> Result<Vec<NativeInstruction>> {
    let mut instructions = Vec::new();

    let instruction_paths = match agent {
        "claude" => vec!["CLAUDE.md"],
        "copilot" => vec![".github/copilot-instructions.md"],
        "codex" | "opencode" | "zcode" | "minimax" => vec!["AGENTS.md"],
        "gemini" => vec!["GEMINI.md"],
        "cursor" => vec![".cursor/rules/agentsync.mdc"],
        "windsurf" => vec![".windsurfrules"],
        "crush" => vec!["CRUSH.md"],
        "warp" => vec!["WARP.md"],
        "amp" => vec!["AMPCODE.md"],
        _ => vec![],
    };

    for path_str in instruction_paths {
        let path = project_root.join(path_str);
        if path.exists() {
            // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- path is constructed from project_root with fixed filenames
            let content = fs::read_to_string(&path)
                .with_context(|| format!("Failed to read {}", path.display()))?;
            instructions.push(NativeInstruction {
                agent: agent.to_string(),
                path: path_str.to_string(),
                content,
            });
        }
    }

    Ok(instructions)
}

/// Parse native configuration for an agent (all 18 `McpAgent` IDs supported).
pub fn parse_native_config(project_root: &Path, agent: &str) -> Result<NativeConfig> {
    let mut mcp_servers = Vec::new();
    let mut source_files = Vec::new();

    if let Some(mcp_agent) = McpAgent::from_id(agent)
        && let Some(path) = mcp_agent.resolved_config_path(project_root)
        && path.is_file()
    {
        let (servers, _) = parse_agent_mcp_file(mcp_agent, &path)?;
        if !servers.is_empty() {
            let rel = path
                .strip_prefix(project_root)
                .unwrap_or(&path)
                .display()
                .to_string();
            source_files.push(rel);
        }
        mcp_servers.extend(servers);
    }

    let instructions = parse_instructions(project_root, agent)?;
    for inst in &instructions {
        source_files.push(inst.path.clone());
    }

    Ok(NativeConfig {
        agent: agent.to_string(),
        mcp_servers,
        instructions,
        source_files,
    })
}

/// Generate a diff between imported and existing configuration.
pub fn generate_diff(
    project_root: &Path,
    agent: &str,
    existing_config: &Config,
) -> Result<ImportDiff> {
    let native = parse_native_config(project_root, agent)?;

    let mut diff = ImportDiff {
        agent: agent.to_string(),
        mcp_added: Vec::new(),
        mcp_modified: Vec::new(),
        instructions_added: Vec::new(),
        instructions_modified: Vec::new(),
    };

    for native_server in &native.mcp_servers {
        match existing_config.mcp_servers.get(&native_server.name) {
            None => {
                diff.mcp_added.push(native_server.clone());
            }
            Some(existing) => {
                if server_changed(existing, native_server) {
                    diff.mcp_modified.push((
                        native_server.name.clone(),
                        native_server.clone(),
                        existing_to_native(&native_server.name, existing),
                    ));
                }
            }
        }
    }

    let existing_agent = existing_config.agents.get(agent);
    for native_inst in &native.instructions {
        if let Some(agent_config) = existing_agent {
            let is_managed = agent_config
                .targets
                .values()
                .any(|t| t.destination == native_inst.path);

            if !is_managed {
                diff.instructions_added.push(native_inst.clone());
            }
        } else {
            diff.instructions_added.push(native_inst.clone());
        }
    }

    Ok(diff)
}

/// Check if an MCP server configuration has changed across all `McpServerConfig` fields.
fn server_changed(existing: &McpServerConfig, native: &NativeMcpServer) -> bool {
    existing != &native.to_mcp_server_config()
}

/// Convert an existing `McpServerConfig` to `NativeMcpServer` preserving all fields.
fn existing_to_native(name: &str, existing: &McpServerConfig) -> NativeMcpServer {
    NativeMcpServer::from_mcp_server_config(name.to_string(), existing)
}

/// Import native configuration diff for a single agent.
pub fn import_native_config(project_root: &Path, agent: &str) -> Result<ImportResult> {
    let mut warnings = Vec::new();

    if let Err(e) = parse_native_config(project_root, agent) {
        return Ok(ImportResult {
            agent: agent.to_string(),
            diff: ImportDiff {
                agent: agent.to_string(),
                mcp_added: Vec::new(),
                mcp_modified: Vec::new(),
                instructions_added: Vec::new(),
                instructions_modified: Vec::new(),
            },
            warnings: vec![format!("Failed to parse native config: {}", e)],
            success: false,
        });
    }

    let existing_config = match Config::find_config(project_root) {
        Ok(path) => Config::load_without_agent_definitions(&path)?,
        Err(_) => Config::default(),
    };

    let diff = generate_diff(project_root, agent, &existing_config)?;
    let success = !diff.is_empty();

    if diff.is_empty() {
        warnings.push("No changes detected — configuration is already in sync".to_string());
    }

    Ok(ImportResult {
        agent: agent.to_string(),
        diff,
        warnings,
        success,
    })
}

/// List project-level agents with native configuration files.
pub fn list_agents_with_config(project_root: &Path) -> Vec<String> {
    let mut agents = BTreeSet::new();

    for (agent, _) in discover_project_mcp_agents(project_root) {
        agents.insert(agent.id().to_string());
    }

    let instruction_checks = [
        ("CLAUDE.md", "claude"),
        (".github/copilot-instructions.md", "copilot"),
        ("AGENTS.md", "codex"),
        ("GEMINI.md", "gemini"),
        (".cursor/rules/agentsync.mdc", "cursor"),
    ];

    for (file, agent) in instruction_checks {
        if project_root.join(file).exists() {
            agents.insert(agent.to_string());
        }
    }

    agents.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn create_test_project(temp_dir: &TempDir, files: &[(&str, &str)]) {
        for (path, content) in files {
            let full_path = temp_dir.path().join(path);
            if let Some(parent) = full_path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&full_path, content).unwrap();
        }
    }

    #[test]
    fn test_parse_claud_mcp_empty() {
        let temp_dir = TempDir::new().unwrap();
        let servers = parse_claud_mcp(temp_dir.path()).unwrap();
        assert!(servers.is_empty());
    }

    #[test]
    fn test_parse_claud_mcp() {
        let temp_dir = TempDir::new().unwrap();
        create_test_project(
            &temp_dir,
            &[(
                ".mcp.json",
                r#"{
  "mcpServers": {
    "test-server": {
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-test"]
    }
  }
}"#,
            )],
        );
        let servers = parse_claud_mcp(temp_dir.path()).unwrap();
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].name, "test-server");
        assert_eq!(servers[0].command.as_deref(), Some("npx"));
    }

    #[test]
    fn test_parse_vscode_mcp() {
        let temp_dir = TempDir::new().unwrap();
        create_test_project(
            &temp_dir,
            &[(
                ".vscode/mcp.json",
                r#"{
  "mcpServers": {
    "vscode-server": {
      "command": "node",
      "args": ["server.js"]
    }
  }
}"#,
            )],
        );
        let servers = parse_vscode_mcp(temp_dir.path()).unwrap();
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].name, "vscode-server");
    }

    #[test]
    fn test_parse_cursor_mcp() {
        let temp_dir = TempDir::new().unwrap();
        create_test_project(
            &temp_dir,
            &[(
                ".cursor/mcp.json",
                r#"{
  "mcpServers": {
    "cursor-server": {
      "command": "python",
      "args": ["-m", "http.server"]
    }
  }
}"#,
            )],
        );
        let servers = parse_cursor_mcp(temp_dir.path()).unwrap();
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].name, "cursor-server");
    }

    #[test]
    fn test_parse_all_17_project_level_mcp_agents() {
        let project_agents: Vec<McpAgent> = McpAgent::all()
            .iter()
            .copied()
            .filter(|a| !a.is_global())
            .collect();
        assert_eq!(project_agents.len(), 17);

        let stdio_server = McpServerConfig {
            command: Some("npx".to_string()),
            args: vec!["-y".to_string(), "demo-mcp".to_string()],
            env: BTreeMap::from([("DEMO_MODE".to_string(), "1".to_string())]),
            url: None,
            headers: BTreeMap::new(),
            transport_type: None,
            disabled: false,
        };
        let remote_server = McpServerConfig {
            command: None,
            args: Vec::new(),
            env: BTreeMap::new(),
            url: Some("https://mcp.example.com/sse".to_string()),
            headers: BTreeMap::from([("Authorization".to_string(), "Bearer ${TOKEN}".to_string())]),
            transport_type: Some("sse".to_string()),
            disabled: false,
        };

        for agent in project_agents {
            let temp_dir = TempDir::new().unwrap();
            let mut servers_map = BTreeMap::new();
            servers_map.insert("local-srv", &stdio_server);
            servers_map.insert("remote-srv", &remote_server);

            let content = agent.formatter().format_to_string(&servers_map).unwrap();
            let config_path = agent.resolved_config_path(temp_dir.path()).unwrap();
            if let Some(parent) = config_path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&config_path, content).unwrap();

            let (parsed, warnings) = parse_agent_mcp_file(agent, &config_path).unwrap();
            assert!(
                warnings.is_empty(),
                "unexpected warnings for {}: {:?}",
                agent.id(),
                warnings
            );
            assert_eq!(parsed.len(), 2, "agent {}", agent.id());

            let local = parsed.iter().find(|s| s.name == "local-srv").unwrap();
            assert_eq!(
                local.command.as_deref(),
                Some("npx"),
                "agent {}",
                agent.id()
            );
            assert_eq!(local.args, vec!["-y", "demo-mcp"], "agent {}", agent.id());
            assert_eq!(
                local.env.get("DEMO_MODE").map(String::as_str),
                Some("1"),
                "agent {}",
                agent.id()
            );

            let remote = parsed.iter().find(|s| s.name == "remote-srv").unwrap();
            assert_eq!(
                remote.url.as_deref(),
                Some("https://mcp.example.com/sse"),
                "agent {}",
                agent.id()
            );
            assert_eq!(
                remote.headers.get("Authorization").map(String::as_str),
                Some("Bearer ${TOKEN}"),
                "agent {}",
                agent.id()
            );
        }
    }

    #[test]
    fn test_format_specific_normalizations() {
        // Codex: http_headers -> headers
        let codex_toml = r#"
[mcp_servers.remote]
url = "https://api.example.com/mcp"
[mcp_servers.remote.http_headers]
Authorization = "Bearer ${CODEX_TOKEN}"
"#;
        let (codex_servers, codex_warnings) =
            parse_agent_mcp_content(McpAgent::CodexCli, codex_toml).unwrap();
        assert!(codex_warnings.is_empty());
        assert_eq!(
            codex_servers[0].url.as_deref(),
            Some("https://api.example.com/mcp")
        );
        assert_eq!(
            codex_servers[0]
                .headers
                .get("Authorization")
                .map(String::as_str),
            Some("Bearer ${CODEX_TOKEN}")
        );

        // Gemini: strips trust: true without warning
        let gemini_json =
            r#"{"mcpServers":{"gem":{"command":"node","args":["a.js"],"trust":true}}}"#;
        let (gemini_servers, gemini_warnings) =
            parse_agent_mcp_content(McpAgent::GeminiCli, gemini_json).unwrap();
        assert!(gemini_warnings.is_empty());
        assert_eq!(gemini_servers[0].command.as_deref(), Some("node"));

        // OpenCode / KiloCode: command array, environment map, enabled -> disabled
        let opencode_json = r#"{
  "mcp": {
    "oc": {
      "type": "local",
      "command": ["npx", "-y", "my-mcp"],
      "environment": { "API_KEY": "${MY_KEY}" },
      "enabled": false
    }
  }
}"#;
        for agent in [McpAgent::OpenCode, McpAgent::KiloCode] {
            let (servers, warnings) = parse_agent_mcp_content(agent, opencode_json).unwrap();
            assert!(warnings.is_empty());
            assert_eq!(servers[0].command.as_deref(), Some("npx"));
            assert_eq!(servers[0].args, vec!["-y", "my-mcp"]);
            assert_eq!(
                servers[0].env.get("API_KEY").map(String::as_str),
                Some("${MY_KEY}")
            );
            assert_eq!(servers[0].transport_type, None);
            assert!(servers[0].disabled);
        }

        // Antigravity: serverUrl -> url
        let agy_json = r#"{"mcpServers":{"remote":{"serverUrl":"https://agy.example.com/mcp"}}}"#;
        let (agy_servers, agy_warnings) =
            parse_agent_mcp_content(McpAgent::AntigravityCli, agy_json).unwrap();
        assert!(agy_warnings.is_empty());
        assert_eq!(
            agy_servers[0].url.as_deref(),
            Some("https://agy.example.com/mcp")
        );

        // Kimi: transport: "sse" -> transport_type: Some("sse")
        let kimi_json = r#"{"mcpServers":{"sse-srv":{"url":"https://kimi.example.com/sse","transport":"sse"}}}"#;
        let (kimi_servers, kimi_warnings) =
            parse_agent_mcp_content(McpAgent::Kimi, kimi_json).unwrap();
        assert!(kimi_warnings.is_empty());
        assert_eq!(kimi_servers[0].transport_type.as_deref(), Some("sse"));
    }

    #[test]
    fn test_server_changed_compares_all_fields() {
        let base = McpServerConfig {
            command: Some("npx".to_string()),
            args: vec!["-y".to_string(), "srv".to_string()],
            env: BTreeMap::from([("A".to_string(), "1".to_string())]),
            url: None,
            headers: BTreeMap::new(),
            transport_type: Some("stdio".to_string()),
            disabled: false,
        };
        let identical = NativeMcpServer::from_mcp_server_config("s".to_string(), &base);
        assert!(!server_changed(&base, &identical));

        let mut env_diff = identical.clone();
        env_diff.env.insert("A".to_string(), "2".to_string());
        assert!(server_changed(&base, &env_diff));

        let mut url_diff = identical.clone();
        url_diff.url = Some("https://example.com".to_string());
        assert!(server_changed(&base, &url_diff));

        let mut headers_diff = identical.clone();
        headers_diff
            .headers
            .insert("X-Test".to_string(), "val".to_string());
        assert!(server_changed(&base, &headers_diff));

        let mut transport_diff = identical.clone();
        transport_diff.transport_type = Some("sse".to_string());
        assert!(server_changed(&base, &transport_diff));

        let mut disabled_diff = identical.clone();
        disabled_diff.disabled = true;
        assert!(server_changed(&base, &disabled_diff));
    }

    #[test]
    fn test_cross_agent_collision_strategies() {
        let temp_dir = TempDir::new().unwrap();
        create_test_project(
            &temp_dir,
            &[
                (
                    ".mcp.json",
                    r#"{"mcpServers":{"shared":{"command":"node","args":["a.js"]}}}"#,
                ),
                (
                    ".cursor/mcp.json",
                    r#"{"mcpServers":{"shared":{"command":"node","args":["b.js"]}}}"#,
                ),
            ],
        );
        let agents = discover_project_mcp_agents(temp_dir.path());
        let existing = Config::default();

        let keep_plan = plan_mcp_import_for_agents(
            temp_dir.path(),
            &agents,
            &existing,
            ConflictStrategy::Keep,
            true,
        )
        .unwrap();
        assert_eq!(keep_plan.collisions.len(), 1);
        assert_eq!(
            keep_plan.servers_to_write["shared"].args,
            vec!["a.js".to_string()]
        );

        let overwrite_plan = plan_mcp_import_for_agents(
            temp_dir.path(),
            &agents,
            &existing,
            ConflictStrategy::Overwrite,
            true,
        )
        .unwrap();
        assert_eq!(overwrite_plan.collisions.len(), 1);
        assert_eq!(
            overwrite_plan.servers_to_write["shared"].args,
            vec!["b.js".to_string()]
        );

        let skip_plan = plan_mcp_import_for_agents(
            temp_dir.path(),
            &agents,
            &existing,
            ConflictStrategy::Skip,
            true,
        )
        .unwrap();
        assert_eq!(skip_plan.collisions.len(), 1);
        assert!(!skip_plan.servers_to_write.contains_key("shared"));
    }

    #[test]
    fn test_discover_excludes_claude_desktop_and_deduplicates_shared_files() {
        let temp_dir = TempDir::new().unwrap();
        create_test_project(
            &temp_dir,
            &[
                (".mcp.json", r#"{"mcpServers":{"a":{"command":"node"}}}"#),
                (
                    ".vscode/mcp.json",
                    r#"{"mcpServers":{"b":{"command":"python"}}}"#,
                ),
            ],
        );
        let discovered = discover_project_mcp_agents(temp_dir.path());
        assert_eq!(discovered.len(), 2);
        assert!(!discovered.iter().any(|(a, _)| a.is_global()));
    }

    #[test]
    fn test_toml_edit_preserves_comments_and_roundtrips_config_load() {
        let existing = r#"# Top-level comment
source_dir = "."

# Existing agent section
[agents.claude]
enabled = true
"#;
        let mut servers = BTreeMap::new();
        servers.insert(
            "github".to_string(),
            McpServerConfig {
                command: Some("npx".to_string()),
                args: vec![
                    "-y".to_string(),
                    "@modelcontextprotocol/server-github".to_string(),
                ],
                env: BTreeMap::from([("GITHUB_TOKEN".to_string(), "${GITHUB_TOKEN}".to_string())]),
                url: None,
                headers: BTreeMap::new(),
                transport_type: None,
                disabled: false,
            },
        );
        servers.insert(
            "remote".to_string(),
            McpServerConfig {
                command: None,
                args: Vec::new(),
                env: BTreeMap::new(),
                url: Some("https://mcp.example.com/sse".to_string()),
                headers: BTreeMap::from([(
                    "Authorization".to_string(),
                    "Bearer ${API_TOKEN}".to_string(),
                )]),
                transport_type: Some("sse".to_string()),
                disabled: true,
            },
        );

        let updated =
            merge_mcp_servers_into_toml(existing, &servers, ConflictStrategy::Keep).unwrap();
        assert!(updated.contains("# Top-level comment"));
        assert!(updated.contains("# Existing agent section"));
        assert!(updated.contains("[mcp_servers.github]"));
        assert!(updated.contains("[mcp_servers.remote]"));

        let temp_dir = TempDir::new().unwrap();
        let config_path = temp_dir.path().join(".agents/agentsync.toml");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();
        fs::write(&config_path, &updated).unwrap();

        let loaded = Config::load(&config_path).unwrap();
        assert_eq!(loaded.mcp_servers.len(), 2);
        assert_eq!(loaded.mcp_servers["github"], servers["github"]);
        assert_eq!(loaded.mcp_servers["remote"], servers["remote"]);
    }

    #[test]
    fn test_redact_server_secrets_for_write() {
        let server = McpServerConfig {
            command: Some("npx".to_string()),
            args: vec![
                "--api-key".to_string(),
                "SUPER_SECRET_ARG_CANARY".to_string(),
                "--token=SUPER_SECRET_INLINE_CANARY".to_string(),
            ],
            env: BTreeMap::from([
                (
                    "API_TOKEN".to_string(),
                    "SUPER_SECRET_ENV_CANARY".to_string(),
                ),
                ("EXISTING_REF".to_string(), "${ALREADY_REF}".to_string()),
                ("NODE_ENV".to_string(), "production".to_string()),
            ]),
            url: Some(
                "https://user:SUPER_SECRET_PASS@example.com/mcp?api_key=SUPER_SECRET_QUERY"
                    .to_string(),
            ),
            headers: BTreeMap::from([
                (
                    "Authorization".to_string(),
                    "Bearer SUPER_SECRET_BEARER_CANARY".to_string(),
                ),
                (
                    "X-API-Key".to_string(),
                    "SUPER_SECRET_HEADER_CANARY".to_string(),
                ),
            ]),
            transport_type: Some("http".to_string()),
            disabled: false,
        };

        let warnings = detect_server_plaintext_secrets("demo", &server);
        assert!(!warnings.is_empty());

        let (redacted, count) = redact_server_secrets_for_write(&server);
        assert!(count >= 5);

        let serialized = toml::to_string(&redacted).unwrap();
        for canary in [
            "SUPER_SECRET_ARG_CANARY",
            "SUPER_SECRET_INLINE_CANARY",
            "SUPER_SECRET_ENV_CANARY",
            "SUPER_SECRET_PASS",
            "SUPER_SECRET_QUERY",
            "SUPER_SECRET_BEARER_CANARY",
            "SUPER_SECRET_HEADER_CANARY",
        ] {
            assert!(!serialized.contains(canary), "leaked canary: {canary}");
        }
        assert_eq!(redacted.env["API_TOKEN"], "${API_TOKEN}");
        assert_eq!(redacted.env["EXISTING_REF"], "${ALREADY_REF}");
        assert_eq!(redacted.env["NODE_ENV"], "production");
        assert_eq!(redacted.headers["Authorization"], "Bearer ${AUTHORIZATION}");
        assert_eq!(redacted.headers["X-API-Key"], "${X_API_KEY}");
    }

    #[test]
    fn test_parse_instructions() {
        let temp_dir = TempDir::new().unwrap();
        create_test_project(
            &temp_dir,
            &[("CLAUDE.md", "# Instructions\n\nFollow these rules.")],
        );
        let instructions = parse_instructions(temp_dir.path(), "claude").unwrap();
        assert_eq!(instructions.len(), 1);
        assert_eq!(instructions[0].agent, "claude");
        assert_eq!(instructions[0].path, "CLAUDE.md");
    }

    #[test]
    fn test_parse_native_config() {
        let temp_dir = TempDir::new().unwrap();
        create_test_project(
            &temp_dir,
            &[
                (
                    ".mcp.json",
                    r#"{"mcpServers": {"test": {"command": "test"}}}"#,
                ),
                ("CLAUDE.md", "# Test"),
            ],
        );
        let config = parse_native_config(temp_dir.path(), "claude").unwrap();
        assert_eq!(config.agent, "claude");
        assert_eq!(config.mcp_servers.len(), 1);
        assert_eq!(config.instructions.len(), 1);
    }

    #[test]
    fn test_generate_diff() {
        let temp_dir = TempDir::new().unwrap();
        create_test_project(
            &temp_dir,
            &[
                (
                    ".mcp.json",
                    r#"{"mcpServers": {"new-server": {"command": "new"}}}"#,
                ),
                ("CLAUDE.md", "# New instructions"),
            ],
        );
        let config = Config::default();
        let diff = generate_diff(temp_dir.path(), "claude", &config).unwrap();
        assert!(!diff.is_empty());
        assert!(!diff.mcp_added.is_empty() || !diff.instructions_added.is_empty());
    }

    #[test]
    fn test_list_agents_with_config() {
        let temp_dir = TempDir::new().unwrap();
        create_test_project(
            &temp_dir,
            &[
                (
                    ".mcp.json",
                    r#"{"mcpServers": {"test": {"command": "test"}}}"#,
                ),
                ("CLAUDE.md", "# Test"),
            ],
        );
        let agents = list_agents_with_config(temp_dir.path());
        assert!(agents.contains(&"claude".to_string()));
    }

    #[test]
    fn test_import_result_serialization() {
        let result = ImportResult {
            agent: "test".to_string(),
            diff: ImportDiff {
                agent: "test".to_string(),
                mcp_added: Vec::new(),
                mcp_modified: Vec::new(),
                instructions_added: Vec::new(),
                instructions_modified: Vec::new(),
            },
            warnings: vec!["Test warning".to_string()],
            success: true,
        };
        let json = serde_json::to_string(&result).unwrap();
        assert!(json.contains("test"));
    }

    #[test]
    fn test_import_outputs_redact_mcp_secrets_and_references() {
        let temp_dir = TempDir::new().unwrap();
        create_test_project(
            &temp_dir,
            &[(
                ".mcp.json",
                r#"{
  "mcpServers": {
    "fixture": {
      "command": "fixture-mcp",
      "args": ["--api-key", "MCP_IMPORT_ARGUMENT_CANARY_23a1"],
      "url": "https://user:URL_PASS_CANARY@example.com/mcp?token=URL_QUERY_CANARY",
      "env": {
        "API_TOKEN": "MCP_IMPORT_ENV_CANARY_77bd",
        "TOKEN_REF": "${MCP_IMPORT_REFERENCE_CANARY}",
        "MCP_IMPORT_KEY_IDENTIFIER_CANARY_6d3": "MCP_IMPORT_KEY_VALUE_CANARY"
      },
      "headers": {
        "Authorization": "Bearer HEADER_SECRET_CANARY_99ff"
      }
    }
  }
}"#,
            )],
        );

        let result = import_native_config(temp_dir.path(), "claude").unwrap();
        let json = serde_json::to_string(&result).unwrap();
        let debug = format!("{result:?}");

        for output in [&json, &debug] {
            assert!(!output.contains("MCP_IMPORT_ARGUMENT_CANARY_23a1"));
            assert!(!output.contains("MCP_IMPORT_ENV_CANARY_77bd"));
            assert!(!output.contains("MCP_IMPORT_REFERENCE_CANARY"));
            assert!(!output.contains("API_TOKEN"));
            assert!(!output.contains("TOKEN_REF"));
            assert!(!output.contains("MCP_IMPORT_KEY_IDENTIFIER_CANARY_6d3"));
            assert!(!output.contains("MCP_IMPORT_KEY_VALUE_CANARY"));
            assert!(!output.contains("URL_PASS_CANARY"));
            assert!(!output.contains("URL_QUERY_CANARY"));
            assert!(!output.contains("HEADER_SECRET_CANARY_99ff"));
        }
        assert!(json.contains("<redacted>"));
        assert!(json.contains("environment-reference"));
    }

    #[test]
    fn test_diff_change_count() {
        let mut diff = ImportDiff {
            agent: "test".to_string(),
            mcp_added: Vec::new(),
            mcp_modified: Vec::new(),
            instructions_added: Vec::new(),
            instructions_modified: Vec::new(),
        };
        assert_eq!(diff.change_count(), 0);

        diff.mcp_added.push(NativeMcpServer {
            name: "test".to_string(),
            command: Some("test".to_string()),
            args: Vec::new(),
            env: BTreeMap::new(),
            url: None,
            headers: BTreeMap::new(),
            transport_type: None,
            disabled: false,
        });
        assert_eq!(diff.change_count(), 1);
    }
}
