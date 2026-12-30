//! Safe import of native agent/MCP configuration.
//!
//! Parses configuration files from all supported project-level `McpAgent` targets,
//! normalizes them into canonical `McpServerConfig` definitions, detects cross-agent
//! collisions and plaintext secrets, generates reviewable redacted diffs, and merges
//! `[mcp_servers.<name>]` tables into `.agents/agentsync.toml` using `toml_edit`.

use anyhow::{Context, Result};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use tempfile::NamedTempFile;
use toml_edit::{Array, DocumentMut, Item, Table, value as toml_value};

use crate::config::{Config, McpServerConfig};
use crate::mcp::McpAgent;
use crate::secrets::{
    detect_plaintext_secrets, has_opaque_sensitive_argument, has_opaque_sensitive_url_value,
    is_environment_reference, is_header_environment_reference, is_sensitive_key,
    is_sensitive_url_query_key, redact_args, redact_url,
};

fn is_false(value: &bool) -> bool {
    !*value
}

/// Strategy for resolving conflicts with existing `agentsync.toml` entries or
/// cross-agent server name collisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConflictPolicy {
    /// Keep the existing/first server definition and report the conflict.
    #[default]
    Keep,
    /// Overwrite the existing/earlier server definition with the newer imported one.
    Overwrite,
    /// Skip importing any conflicting server definition.
    Skip,
}

impl ConflictPolicy {
    /// Lowercase string representation.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Keep => "keep",
            Self::Overwrite => "overwrite",
            Self::Skip => "skip",
        }
    }
}

/// A parsed MCP server configuration from a native agent.
///
/// Both `Debug` and `Serialize` redact sensitive values so plaintext secrets
/// never leak into CLI output, JSON reports, or logs.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NativeMcpServer {
    /// Server name.
    pub name: String,
    /// Command to run the server (for stdio transport).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(serialize_with = "serialize_import_opt_command")]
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
    #[serde(serialize_with = "serialize_import_opt_url")]
    pub url: Option<String>,
    /// HTTP headers for remote servers.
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

impl NativeMcpServer {
    /// Convert into canonical `McpServerConfig`.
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

    /// Construct from a canonical `McpServerConfig`.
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

    /// Format a single-line redacted summary suitable for CLI or wizard previews.
    pub fn redacted_summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(ref cmd) = self.command {
            let safe_cmd = redact_import_command(cmd);
            let safe_args = redact_args(&self.args);
            if safe_args.is_empty() {
                parts.push(format!("command={safe_cmd}"));
            } else {
                parts.push(format!("command={} {}", safe_cmd, safe_args.join(" ")));
            }
        }
        if let Some(ref url) = self.url {
            parts.push(format!("url={}", redact_url(url)));
        }
        if let Some(ref transport) = self.transport_type {
            parts.push(format!("type={transport}"));
        }
        if !self.env.is_empty() {
            parts.push(format!("env=<{} entries>", self.env.len()));
        }
        if !self.headers.is_empty() {
            parts.push(format!("headers=<{} entries>", self.headers.len()));
        }
        if self.disabled {
            parts.push("disabled=true".to_string());
        }
        if parts.is_empty() {
            "<empty>".to_string()
        } else {
            parts.join(", ")
        }
    }
}

impl std::fmt::Debug for NativeMcpServer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NativeMcpServer")
            .field("name", &self.name)
            .field(
                "command",
                &self.command.as_deref().map(redact_import_command),
            )
            .field("args", &redact_args(&self.args))
            .field("env", &redact_import_env(&self.env))
            .field("url", &self.url.as_deref().map(redact_url))
            .field("headers", &redact_import_headers(&self.headers))
            .field("transport_type", &self.transport_type)
            .field("disabled", &self.disabled)
            .finish()
    }
}

fn redact_import_command(command: &str) -> String {
    redact_args(&[command.to_string()])
        .into_iter()
        .next()
        .unwrap_or_default()
}

fn redact_import_env(env: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    env.iter()
        .enumerate()
        .map(|(index, (_, value))| {
            let classification = if is_environment_reference(value) {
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
            let classification = if is_header_environment_reference(value) {
                "environment-reference"
            } else {
                "<redacted>"
            };
            (format!("entry_{}", index + 1), classification.to_string())
        })
        .collect()
}

fn serialize_import_opt_command<S>(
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

fn serialize_import_opt_url<S>(
    url: &Option<String>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    match url {
        Some(u) => serializer.serialize_some(&redact_url(u)),
        None => serializer.serialize_none(),
    }
}

fn serialize_import_args<S>(args: &[String], serializer: S) -> std::result::Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    redact_args(args).serialize(serializer)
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
    /// Warnings collected while parsing/normalizing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// A diff between imported and existing configuration.
#[derive(Debug, Clone, Serialize)]
pub struct ImportDiff {
    /// Agent ID.
    pub agent: String,
    /// MCP servers that would be added.
    pub mcp_added: Vec<NativeMcpServer>,
    /// MCP servers that would be modified (`(name, imported, existing)`).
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

/// Result of an import operation for a single agent.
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

/// A cross-agent collision where two native MCP files define the same server differently.
#[derive(Debug, Clone, Serialize)]
pub struct ServerCollision {
    /// Colliding server name.
    pub server_name: String,
    /// First agent that defined the server.
    pub first_agent: String,
    /// Source file path for the first definition.
    pub first_source: String,
    /// Redacted representation of the first definition.
    pub first_config: NativeMcpServer,
    /// Conflicting agent that defined the server differently.
    pub conflicting_agent: String,
    /// Source file path for the conflicting definition.
    pub conflicting_source: String,
    /// Redacted representation of the conflicting definition.
    pub conflicting_config: NativeMcpServer,
    /// How the collision was resolved under the active `ConflictPolicy`.
    pub resolution: String,
}

/// Per-agent summary in a multi-agent MCP import plan/report.
#[derive(Debug, Clone, Serialize)]
pub struct AgentImportSummary {
    /// Canonical agent ID.
    pub agent: String,
    /// Human-readable agent name.
    pub name: String,
    /// Source config path (relative to project root when inside project).
    pub source_path: String,
    /// Total servers discovered in this agent's config.
    pub servers_discovered: usize,
    /// Servers that are new relative to existing `agentsync.toml`.
    pub added_count: usize,
    /// Servers that differ from existing `agentsync.toml`.
    pub modified_count: usize,
    /// Servers already identical to existing `agentsync.toml`.
    pub unchanged_count: usize,
    /// Redacted diff for this agent.
    pub diff: ImportDiff,
    /// Warnings emitted while parsing this agent's config.
    pub warnings: Vec<String>,
}

/// Result of parsing a single `McpAgent`'s native config file.
#[derive(Debug, Clone)]
pub struct ParsedAgentMcp {
    /// The parsed agent.
    pub agent: McpAgent,
    /// Display path (relative to project root if possible).
    pub source_path: String,
    /// Parsed and normalized servers.
    pub servers: Vec<NativeMcpServer>,
    /// Non-fatal warnings (unsupported fields, plaintext secrets, etc.).
    pub warnings: Vec<String>,
}

/// Summary of merging MCP servers into `.agents/agentsync.toml`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct TomlMergeSummary {
    /// Server names newly added to `agentsync.toml`.
    pub added: Vec<String>,
    /// Server names overwritten in `agentsync.toml`.
    pub overwritten: Vec<String>,
    /// Server names kept/skipped because they already existed.
    pub kept: Vec<String>,
}

/// Planned MCP import across one or more agents, before or after applying to disk.
#[derive(Debug, Clone, Serialize)]
pub struct McpImportPlan {
    /// Target config path (`.agents/agentsync.toml` or existing config path).
    pub config_path: String,
    /// Active conflict resolution policy.
    pub on_conflict: ConflictPolicy,
    /// Whether this run is dry-run / preview only.
    pub dry_run: bool,
    /// Whether secret redaction is enabled for writes.
    pub redact_secrets: bool,
    /// Per-agent discovery and diff summaries.
    pub agents: Vec<AgentImportSummary>,
    /// Cross-agent server name collisions.
    pub collisions: Vec<ServerCollision>,
    /// Secret-handling and normalization warnings.
    pub warnings: Vec<String>,
    /// Merged servers that would be added relative to existing config.
    pub merged_added: Vec<NativeMcpServer>,
    /// Merged servers that differ from existing config (`(name, imported, existing)`).
    pub merged_modified: Vec<(String, NativeMcpServer, NativeMcpServer)>,
    /// Merged server names skipped due to cross-agent collision with `--on-conflict skip`.
    pub skipped_collisions: Vec<String>,
    /// Merge outcome (populated when applied, or projected during dry-run).
    pub merge_summary: TomlMergeSummary,
    /// Agent target IDs scaffolded when creating `.agents/agentsync.toml` for the first time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scaffolded_agents: Vec<String>,
    /// Whether the resulting config has at least one enabled `[agents.*]` target.
    #[serde(skip)]
    pub has_enabled_agent_targets: bool,
    /// Final resolved servers ready to merge into `agentsync.toml` (not serialized to prevent leaks).
    #[serde(skip)]
    pub resolved_servers: BTreeMap<String, McpServerConfig>,
}

impl McpImportPlan {
    /// Total servers discovered across all scanned agents.
    pub fn total_discovered(&self) -> usize {
        self.agents.iter().map(|a| a.servers_discovered).sum()
    }

    /// Whether there are any actionable additions or modifications to write.
    pub fn has_changes(&self) -> bool {
        !self.merge_summary.added.is_empty() || !self.merge_summary.overwritten.is_empty()
    }
}

/// Canonicalize `project_root` so all containment checks compare against a resolved root path.
fn canonicalize_project_root(project_root: &Path) -> Result<PathBuf> {
    project_root
        .canonicalize()
        .with_context(|| format!("Failed to resolve project root {}", project_root.display()))
}

/// Extract a strictly relative path under `project_root` (or its canonical form),
/// rejecting `..`, root/prefix components, or paths outside `project_root`.
fn relative_path_within_root<'a>(
    project_root: &Path,
    canonical_root: &Path,
    path: &'a Path,
) -> Result<&'a Path> {
    let rel = if !path.is_absolute() {
        path
    } else if let Ok(stripped) = path.strip_prefix(project_root) {
        stripped
    } else if let Ok(stripped) = path.strip_prefix(canonical_root) {
        stripped
    } else {
        anyhow::bail!(
            "Refusing to access path outside project root: {}",
            path.display()
        );
    };

    anyhow::ensure!(
        !rel.as_os_str().is_empty() && rel.components().all(|c| matches!(c, Component::Normal(_))),
        "Refusing unsafe path outside project root: {}",
        path.display()
    );
    Ok(rel)
}

/// Validate a project-scoped file path for reading without following symlinks.
///
/// Walks every relative component from `canonical_root` using `fs::symlink_metadata` and
/// rejects any symlink (including dangling symlinks). Returns `Ok(None)` if a component does
/// not exist or the target is not a regular file, and `Ok(Some(canonical_path))` when the
/// target is a regular file contained within `canonical_root`.
fn validate_project_file_for_read(project_root: &Path, path: &Path) -> Result<Option<PathBuf>> {
    let canonical_root = canonicalize_project_root(project_root)?;
    let rel = relative_path_within_root(project_root, &canonical_root, path)?;
    let components: Vec<_> = rel.components().collect();

    let mut current = canonical_root.clone();
    for (idx, component) in components.iter().enumerate() {
        current.push(component.as_os_str());
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Failed to inspect {}", current.display()));
            }
        };
        if metadata.file_type().is_symlink() {
            anyhow::bail!("Refusing to follow symlink at {}", current.display());
        }
        let is_last = idx + 1 == components.len();
        if (!is_last && !metadata.is_dir()) || (is_last && !metadata.is_file()) {
            return Ok(None);
        }
    }

    let canonical_target = current
        .canonicalize()
        .with_context(|| format!("Failed to resolve {}", current.display()))?;
    anyhow::ensure!(
        canonical_target.starts_with(&canonical_root),
        "Refusing to read path escaping project root: {}",
        current.display()
    );
    Ok(Some(canonical_target))
}

/// Inspect a candidate project config path (e.g. `.agents/agentsync.toml` or `agentsync.toml`)
/// component-by-component, rejecting any symlink or unexpected file type.
fn inspect_project_config_candidate(
    canonical_root: &Path,
    rel_components: &[&str],
) -> Result<Option<PathBuf>> {
    let mut current = canonical_root.to_path_buf();
    for (idx, component) in rel_components.iter().enumerate() {
        current.push(component);
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Failed to inspect {}", current.display()));
            }
        };
        if metadata.file_type().is_symlink() {
            anyhow::bail!("Refusing to follow symlink at {}", current.display());
        }
        let is_last = idx + 1 == rel_components.len();
        if !is_last && !metadata.is_dir() {
            anyhow::bail!(
                "Expected directory at {}, found non-directory",
                current.display()
            );
        }
        if is_last && !metadata.is_file() {
            anyhow::bail!(
                "Expected regular file at {}, found non-file",
                current.display()
            );
        }
    }

    let canonical_target = current
        .canonicalize()
        .with_context(|| format!("Failed to resolve {}", current.display()))?;
    anyhow::ensure!(
        canonical_target.starts_with(canonical_root),
        "Config path escapes project root: {}",
        current.display()
    );
    Ok(Some(canonical_target))
}

/// Resolve the active `agentsync.toml` strictly within `project_root`.
///
/// Checks `.agents/agentsync.toml` then `agentsync.toml` without walking ancestor directories
/// outside `project_root`, rejecting any symlink (including dangling symlinks). Returns
/// `(path, exists)` where `path` defaults to `<canonical_root>/.agents/agentsync.toml` when
/// neither file exists yet.
fn resolve_project_config_path(project_root: &Path) -> Result<(PathBuf, bool)> {
    let canonical_root = canonicalize_project_root(project_root)?;

    if let Some(primary) =
        inspect_project_config_candidate(&canonical_root, &[".agents", "agentsync.toml"])?
    {
        return Ok((primary, true));
    }

    if let Some(root_cfg) = inspect_project_config_candidate(&canonical_root, &["agentsync.toml"])?
    {
        return Ok((root_cfg, true));
    }

    Ok((canonical_root.join(".agents").join("agentsync.toml"), false))
}

/// Create missing parent directories for `target` under `canonical_root` component-by-component
/// without following symlinks, returning the canonical parent directory.
fn ensure_project_parent_dir(canonical_root: &Path, target: &Path) -> Result<PathBuf> {
    let rel_target = target
        .strip_prefix(canonical_root)
        .with_context(|| format!("Config path escapes project root: {}", target.display()))?;
    let rel_parent = rel_target.parent().unwrap_or_else(|| Path::new(""));

    let mut parent = canonical_root.to_path_buf();
    for component in rel_parent.components() {
        let Component::Normal(part) = component else {
            anyhow::bail!("Unsafe config directory path: {}", target.display());
        };
        parent.push(part);
        match fs::symlink_metadata(&parent) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                anyhow::bail!("Refusing to follow symlink at {}", parent.display());
            }
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => {
                anyhow::bail!(
                    "Expected directory at {}, found non-directory",
                    parent.display()
                );
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&parent)
                    .with_context(|| format!("Failed to create directory {}", parent.display()))?;
            }
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Failed to inspect {}", parent.display()));
            }
        }
    }

    let canonical_parent = parent
        .canonicalize()
        .with_context(|| format!("Failed to resolve directory {}", parent.display()))?;
    anyhow::ensure!(
        canonical_parent.starts_with(canonical_root),
        "Config parent directory escapes project root: {}",
        parent.display()
    );
    Ok(canonical_parent)
}

/// Discover all project-level `McpAgent`s that have an existing config file in `project_root`.
///
/// Excludes global agents (such as `McpAgent::ClaudeDesktop`) and deduplicates shared
/// project config paths (e.g., `.mcp.json` shared by Claude/CommandCode/MiniMax and
/// `.vscode/mcp.json` shared by Copilot/VS Code) so each file is scanned once.
/// Symlinked config paths or directories are skipped.
pub fn discover_project_mcp_agents(project_root: &Path) -> Vec<McpAgent> {
    let mut seen_paths: BTreeSet<PathBuf> = BTreeSet::new();
    let mut discovered = Vec::new();

    for &agent in McpAgent::all() {
        if agent.is_global() {
            continue;
        }
        let Some(path) = agent.resolved_config_path(project_root) else {
            continue;
        };
        let Ok(Some(canonical_path)) = validate_project_file_for_read(project_root, &path) else {
            continue;
        };
        if seen_paths.insert(canonical_path) {
            discovered.push(agent);
        }
    }

    discovered
}

/// Like `discover_project_mcp_agents`, but returns an error if any project-level MCP config
/// path or parent directory is a symlink or escapes `project_root`.
fn discover_project_mcp_agents_checked(project_root: &Path) -> Result<Vec<McpAgent>> {
    let mut seen_paths: BTreeSet<PathBuf> = BTreeSet::new();
    let mut discovered = Vec::new();

    for &agent in McpAgent::all() {
        if agent.is_global() {
            continue;
        }
        let Some(path) = agent.resolved_config_path(project_root) else {
            continue;
        };
        let Some(canonical_path) = validate_project_file_for_read(project_root, &path)? else {
            continue;
        };
        if seen_paths.insert(canonical_path) {
            discovered.push(agent);
        }
    }

    Ok(discovered)
}

/// Resolve CLI `--targets` (or auto-discover project-level agents when `None`).
///
/// Global agents like `claude-desktop` are excluded from auto-discovery and only
/// included when explicitly named in `targets`.
pub fn resolve_target_agents(
    project_root: &Path,
    targets: Option<&[String]>,
) -> Result<Vec<McpAgent>> {
    match targets {
        None | Some([]) => discover_project_mcp_agents_checked(project_root),
        Some(ids) => {
            let mut agents = Vec::new();
            let mut seen = BTreeSet::new();
            for raw in ids {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let agent = McpAgent::from_id(trimmed).ok_or_else(|| {
                    let known: Vec<&str> = McpAgent::all().iter().map(McpAgent::id).collect();
                    anyhow::anyhow!(
                        "Unknown MCP target '{trimmed}'. Supported targets: {}",
                        known.join(", ")
                    )
                })?;
                if seen.insert(agent.id()) {
                    agents.push(agent);
                }
            }
            Ok(agents)
        }
    }
}

/// Parse MCP servers for a specific `McpAgent` by reusing its `McpFormatter::parse_existing`.
pub fn parse_agent_mcp(project_root: &Path, agent: McpAgent) -> Result<ParsedAgentMcp> {
    let Some(config_path) = agent.resolved_config_path(project_root) else {
        return Ok(ParsedAgentMcp {
            agent,
            source_path: agent.id().to_string(),
            servers: Vec::new(),
            warnings: vec![format!(
                "Could not resolve config path for {}",
                agent.name()
            )],
        });
    };

    let display_path = config_path
        .strip_prefix(project_root)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| config_path.display().to_string());

    let read_path = if agent.is_global() {
        if !config_path.is_file() {
            return Ok(ParsedAgentMcp {
                agent,
                source_path: display_path,
                servers: Vec::new(),
                warnings: Vec::new(),
            });
        }
        config_path
    } else {
        let Some(safe_path) = validate_project_file_for_read(project_root, &config_path)? else {
            return Ok(ParsedAgentMcp {
                agent,
                source_path: display_path,
                servers: Vec::new(),
                warnings: Vec::new(),
            });
        };
        safe_path
    };

    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- project-level paths are validated via validate_project_file_for_read without following symlinks; global agents use fixed OS config dir
    let content = fs::read_to_string(&read_path)
        .with_context(|| format!("Failed to read {}", read_path.display()))?;

    let formatter = agent.formatter();
    let raw_servers = formatter
        .parse_existing(&content)
        .with_context(|| format!("Failed to parse {} ({})", display_path, agent.name()))?;

    let mut servers = Vec::with_capacity(raw_servers.len());
    let mut warnings = Vec::new();

    for (name, raw_value) in raw_servers {
        let (server, server_warnings) = normalize_server_value(agent, &name, &raw_value);
        warnings.extend(server_warnings);
        servers.push(server);
    }

    Ok(ParsedAgentMcp {
        agent,
        source_path: display_path,
        servers,
        warnings,
    })
}

/// Normalize a raw JSON `Value` (from `McpFormatter::parse_existing`) into `NativeMcpServer`,
/// applying format-specific field mappings and returning any warnings for unsupported fields.
fn normalize_server_value(
    agent: McpAgent,
    name: &str,
    raw: &Value,
) -> (NativeMcpServer, Vec<String>) {
    let mut warnings = Vec::new();
    let mut server = NativeMcpServer {
        name: name.to_string(),
        command: None,
        args: Vec::new(),
        env: BTreeMap::new(),
        url: None,
        headers: BTreeMap::new(),
        transport_type: None,
        disabled: false,
    };

    let Some(obj) = raw.as_object() else {
        warnings.push(format!(
            "Server '{name}' in {} is not a JSON/TOML object and could not be fully parsed.",
            agent.id()
        ));
        return (server, warnings);
    };

    match agent {
        McpAgent::OpenCode | McpAgent::KiloCode => extract_opencode_fields(obj, &mut server),
        McpAgent::CodexCli => extract_codex_fields(obj, &mut server),
        McpAgent::AntigravityCli => {
            extract_standard_fields(obj, &mut server);
            // Antigravity maps remote URLs to `serverUrl`.
            if server.url.is_none() {
                server.url = obj
                    .get("serverUrl")
                    .and_then(Value::as_str)
                    .map(String::from);
            }
        }
        McpAgent::Kimi => {
            extract_standard_fields(obj, &mut server);
            // Kimi uses `transport: "sse"` for SSE servers.
            if server.transport_type.is_none() {
                server.transport_type = obj
                    .get("transport")
                    .and_then(Value::as_str)
                    .map(String::from);
            }
        }
        _ => extract_standard_fields(obj, &mut server),
    }

    let handled_keys = handled_keys_for_agent(agent);
    for key in obj.keys() {
        if !handled_keys.contains(&key.as_str()) {
            warnings.push(format!(
                "Server '{name}' in {} contains unsupported vendor-specific field '{key}' (not imported into canonical config).",
                agent.id()
            ));
        }
    }

    (server, warnings)
}

fn handled_keys_for_agent(agent: McpAgent) -> &'static [&'static str] {
    match agent {
        McpAgent::OpenCode | McpAgent::KiloCode => &[
            "command",
            "args",
            "environment",
            "env",
            "url",
            "headers",
            "type",
            "enabled",
            "disabled",
        ],
        McpAgent::CodexCli => &[
            "command",
            "args",
            "env",
            "url",
            "http_headers",
            "headers",
            "type",
            "disabled",
            "enabled",
        ],
        McpAgent::GeminiCli => &[
            "command", "args", "env", "url", "headers", "type", "disabled", "trust",
        ],
        McpAgent::AntigravityCli => &[
            "command",
            "args",
            "env",
            "serverUrl",
            "url",
            "headers",
            "type",
            "disabled",
        ],
        McpAgent::Kimi => &[
            "command",
            "args",
            "env",
            "url",
            "headers",
            "type",
            "transport",
            "disabled",
        ],
        _ => &[
            "command", "args", "env", "url", "headers", "type", "disabled", "enabled",
        ],
    }
}

fn extract_opencode_fields(obj: &serde_json::Map<String, Value>, server: &mut NativeMcpServer) {
    // OpenCode / Kilo Code encode stdio command + args as a single `command` array.
    match obj.get("command") {
        Some(Value::Array(parts)) => {
            let mut iter = parts.iter().filter_map(value_to_string);
            server.command = iter.next();
            server.args = iter.collect();
        }
        Some(Value::String(cmd)) => {
            server.command = Some(cmd.clone());
            if let Some(Value::Array(a)) = obj.get("args") {
                server.args = a.iter().filter_map(value_to_string).collect();
            }
        }
        _ => {}
    }

    if let Some(map) = obj.get("environment").and_then(Value::as_object) {
        extract_string_map(map, &mut server.env);
    }
    if let Some(map) = obj.get("env").and_then(Value::as_object) {
        extract_string_map(map, &mut server.env);
    }

    if let Some(u) = obj.get("url").and_then(Value::as_str) {
        server.url = Some(u.to_string());
    }
    if let Some(map) = obj.get("headers").and_then(Value::as_object) {
        extract_string_map(map, &mut server.headers);
    }

    if let Some(t) = obj.get("type").and_then(Value::as_str)
        && matches!(t, "stdio" | "http" | "sse")
    {
        // OpenCode/Kilo use "local" and "remote" as structural discriminators;
        // only preserve explicit canonical transport types ("stdio", "http", "sse").
        server.transport_type = Some(t.to_string());
    }

    extract_disabled_flag(obj, &mut server.disabled);
}

fn extract_codex_fields(obj: &serde_json::Map<String, Value>, server: &mut NativeMcpServer) {
    // Codex uses `http_headers` for static HTTP headers.
    if let Some(map) = obj.get("http_headers").and_then(Value::as_object) {
        extract_string_map(map, &mut server.headers);
    }
    extract_standard_fields(obj, server);
}

fn extract_standard_fields(obj: &serde_json::Map<String, Value>, server: &mut NativeMcpServer) {
    if let Some(cmd) = obj.get("command").and_then(Value::as_str) {
        server.command = Some(cmd.to_string());
    }
    if let Some(a) = obj.get("args").and_then(Value::as_array) {
        server.args = a.iter().filter_map(value_to_string).collect();
    }
    if let Some(map) = obj.get("env").and_then(Value::as_object) {
        extract_string_map(map, &mut server.env);
    }
    if let Some(u) = obj.get("url").and_then(Value::as_str) {
        server.url = Some(u.to_string());
    }
    if let Some(map) = obj.get("headers").and_then(Value::as_object) {
        extract_string_map(map, &mut server.headers);
    }
    if let Some(t) = obj.get("type").and_then(Value::as_str) {
        server.transport_type = Some(t.to_string());
    }
    extract_disabled_flag(obj, &mut server.disabled);
}

fn extract_disabled_flag(obj: &serde_json::Map<String, Value>, disabled: &mut bool) {
    if let Some(dis) = obj.get("disabled").and_then(Value::as_bool) {
        *disabled = dis;
    } else if let Some(en) = obj.get("enabled").and_then(Value::as_bool) {
        *disabled = !en;
    }
}

fn value_to_string(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn extract_string_map(map: &serde_json::Map<String, Value>, target: &mut BTreeMap<String, String>) {
    for (k, v) in map {
        if let Some(s) = value_to_string(v) {
            target.insert(k.clone(), s);
        }
    }
}

/// Parse MCP servers from Claude's `.mcp.json`.
pub fn parse_claud_mcp(project_root: &Path) -> Result<Vec<NativeMcpServer>> {
    Ok(parse_agent_mcp(project_root, McpAgent::ClaudeCode)?.servers)
}

/// Parse MCP servers from VS Code's `.vscode/mcp.json`.
pub fn parse_vscode_mcp(project_root: &Path) -> Result<Vec<NativeMcpServer>> {
    Ok(parse_agent_mcp(project_root, McpAgent::VsCode)?.servers)
}

/// Parse MCP servers from Cursor's `.cursor/mcp.json`.
pub fn parse_cursor_mcp(project_root: &Path) -> Result<Vec<NativeMcpServer>> {
    Ok(parse_agent_mcp(project_root, McpAgent::Cursor)?.servers)
}

/// Parse instruction files from an agent.
pub fn parse_instructions(project_root: &Path, agent: &str) -> Result<Vec<NativeInstruction>> {
    let mut instructions = Vec::new();

    let instruction_paths = match agent {
        "claude" => vec!["CLAUDE.md"],
        "copilot" => vec![".github/copilot-instructions.md"],
        "codex" | "opencode" | "zcode" | "minimax" => vec!["AGENTS.md"],
        "gemini" => vec!["GEMINI.md"],
        "qwen" => vec!["QWEN.md"],
        "cursor" => vec![".cursor/rules/agentsync.mdc"],
        "windsurf" => vec![".windsurfrules"],
        "crush" => vec!["CRUSH.md"],
        "warp" => vec!["WARP.md"],
        "amp" => vec!["AMPCODE.md"],
        _ => vec![],
    };

    for path_str in instruction_paths {
        let path = project_root.join(path_str);
        if let Some(safe_path) = validate_project_file_for_read(project_root, &path)? {
            // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- path is validated via validate_project_file_for_read without following symlinks
            let content = fs::read_to_string(&safe_path)
                .with_context(|| format!("Failed to read {}", safe_path.display()))?;
            instructions.push(NativeInstruction {
                agent: agent.to_string(),
                path: path_str.to_string(),
                content,
            });
        }
    }

    Ok(instructions)
}

/// Parse native configuration for an agent (any of the supported `McpAgent` IDs).
pub fn parse_native_config(project_root: &Path, agent: &str) -> Result<NativeConfig> {
    let mut mcp_servers = Vec::new();
    let mut source_files = Vec::new();
    let mut warnings = Vec::new();

    if let Some(mcp_agent) = McpAgent::from_id(agent) {
        let parsed = parse_agent_mcp(project_root, mcp_agent)?;
        if !parsed.servers.is_empty() {
            source_files.push(parsed.source_path);
        }
        mcp_servers.extend(parsed.servers);
        warnings.extend(parsed.warnings);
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
        warnings,
    })
}

/// Generate a diff between imported and existing configuration for a single agent.
pub fn generate_diff(
    project_root: &Path,
    agent: &str,
    existing_config: &Config,
) -> Result<ImportDiff> {
    let native = parse_native_config(project_root, agent)?;
    Ok(diff_native_config(&native, existing_config))
}

fn diff_native_config(native: &NativeConfig, existing_config: &Config) -> ImportDiff {
    let mut diff = ImportDiff {
        agent: native.agent.clone(),
        mcp_added: Vec::new(),
        mcp_modified: Vec::new(),
        instructions_added: Vec::new(),
        instructions_modified: Vec::new(),
    };

    let existing_mcp: BTreeMap<String, &McpServerConfig> = existing_config
        .mcp_servers
        .iter()
        .map(|(k, v)| (k.clone(), v))
        .collect();

    for native_server in &native.mcp_servers {
        match existing_mcp.get(&native_server.name) {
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

    let existing_agent = existing_config.agents.get(&native.agent);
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

    diff
}

/// Check if an MCP server configuration has changed across all canonical `McpServerConfig` fields.
pub(crate) fn server_changed(existing: &McpServerConfig, native: &NativeMcpServer) -> bool {
    existing.command != native.command
        || existing.args != native.args
        || existing.env != native.env
        || existing.url != native.url
        || existing.headers != native.headers
        || existing.transport_type != native.transport_type
        || existing.disabled != native.disabled
}

/// Convert an existing `McpServerConfig` into a `NativeMcpServer` preserving all fields.
fn existing_to_native(name: &str, existing: &McpServerConfig) -> NativeMcpServer {
    NativeMcpServer::from_mcp_server_config(name.to_string(), existing)
}

/// Import native configuration preview for a single agent (legacy API kept compatible).
pub fn import_native_config(project_root: &Path, agent: &str) -> Result<ImportResult> {
    let mut warnings = Vec::new();

    let parsed_config = match parse_native_config(project_root, agent) {
        Ok(config) => config,
        Err(e) => {
            return Ok(ImportResult {
                agent: agent.to_string(),
                diff: ImportDiff {
                    agent: agent.to_string(),
                    mcp_added: Vec::new(),
                    mcp_modified: Vec::new(),
                    instructions_added: Vec::new(),
                    instructions_modified: Vec::new(),
                },
                warnings: vec![format!("Failed to parse native config: {e}")],
                success: false,
            });
        }
    };

    warnings.extend(parsed_config.warnings.clone());
    for server in &parsed_config.mcp_servers {
        warnings.extend(collect_server_secret_warnings(server));
    }

    let (config_path, config_exists) = resolve_project_config_path(project_root)?;
    let existing_config = if config_exists {
        Config::load_without_agent_definitions(&config_path)?
    } else {
        Config::default()
    };

    let diff = diff_native_config(&parsed_config, &existing_config);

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

/// Collect plaintext-secret warnings for a single server without ever resolving host env vars.
pub fn collect_server_secret_warnings(server: &NativeMcpServer) -> Vec<String> {
    let mut warnings = Vec::new();
    for warning in detect_plaintext_secrets(&server.env, &server.headers) {
        warnings.push(format!("Server '{}': {warning}", server.name));
    }
    if has_opaque_sensitive_argument(&server.args) {
        warnings.push(format!(
            "Server '{}': Command arguments contain a plaintext sensitive value; replace it with an environment reference.",
            server.name
        ));
    }
    if server
        .url
        .as_deref()
        .is_some_and(has_opaque_sensitive_url_value)
    {
        warnings.push(format!(
            "Server '{}': URL contains a plaintext credential or sensitive query parameter; replace it with an environment reference.",
            server.name
        ));
    }
    warnings
}

/// Plan an MCP import across the requested (or auto-discovered) agents.
///
/// This function is strictly read-only and never touches disk or resolves host environment variables.
pub fn plan_mcp_import(
    project_root: &Path,
    targets: Option<&[String]>,
    on_conflict: ConflictPolicy,
    dry_run: bool,
    redact_secrets: bool,
) -> Result<McpImportPlan> {
    let agents = resolve_target_agents(project_root, targets)?;
    let (config_path, config_exists) = resolve_project_config_path(project_root)?;
    let existing_config = if config_exists {
        Config::load_without_agent_definitions(&config_path)?
    } else {
        Config::default()
    };

    let mut plan = plan_mcp_import_for_agents(
        project_root,
        &agents,
        &config_path,
        &existing_config,
        on_conflict,
        dry_run,
        redact_secrets,
    )?;

    if !config_exists {
        plan.scaffolded_agents = plan
            .agents
            .iter()
            .filter(|agent| agent.servers_discovered > 0)
            .map(|agent| agent.agent.clone())
            .collect();
    }
    plan.has_enabled_agent_targets = existing_config.agents.values().any(|agent| agent.enabled)
        || !plan.scaffolded_agents.is_empty();

    Ok(plan)
}

struct CollisionTracker {
    seen_servers: BTreeMap<String, (String, String, NativeMcpServer)>,
    skipped_collision_names: BTreeSet<String>,
    collisions: Vec<ServerCollision>,
    warnings: Vec<String>,
}

impl CollisionTracker {
    fn new() -> Self {
        Self {
            seen_servers: BTreeMap::new(),
            skipped_collision_names: BTreeSet::new(),
            collisions: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn record_server(
        &mut self,
        agent: McpAgent,
        source_path: &str,
        server: &NativeMcpServer,
        on_conflict: ConflictPolicy,
    ) {
        if self.skipped_collision_names.contains(&server.name) {
            return;
        }

        let Some((first_agent, first_source, first_server)) = self.seen_servers.get(&server.name)
        else {
            self.seen_servers.insert(
                server.name.clone(),
                (
                    agent.id().to_string(),
                    source_path.to_string(),
                    server.clone(),
                ),
            );
            return;
        };

        if first_server == server {
            return;
        }

        let resolution = match on_conflict {
            ConflictPolicy::Keep => format!("kept definition from {first_agent}"),
            ConflictPolicy::Overwrite => {
                format!("overwrote with definition from {}", agent.id())
            }
            ConflictPolicy::Skip => "skipped colliding server".to_string(),
        };

        self.collisions.push(ServerCollision {
            server_name: server.name.clone(),
            first_agent: first_agent.clone(),
            first_source: first_source.clone(),
            first_config: first_server.clone(),
            conflicting_agent: agent.id().to_string(),
            conflicting_source: source_path.to_string(),
            conflicting_config: server.clone(),
            resolution: resolution.clone(),
        });
        self.warnings.push(format!(
            "Cross-agent collision for server '{}' between {} ({}) and {} ({}): {resolution}.",
            server.name,
            first_agent,
            first_source,
            agent.id(),
            source_path
        ));

        match on_conflict {
            ConflictPolicy::Keep => {}
            ConflictPolicy::Overwrite => {
                self.seen_servers.insert(
                    server.name.clone(),
                    (
                        agent.id().to_string(),
                        source_path.to_string(),
                        server.clone(),
                    ),
                );
            }
            ConflictPolicy::Skip => {
                self.seen_servers.remove(&server.name);
                self.skipped_collision_names.insert(server.name.clone());
            }
        }
    }
}

fn summarize_parsed_agent(
    agent: McpAgent,
    parsed: ParsedAgentMcp,
    existing_config: &Config,
    on_conflict: ConflictPolicy,
    tracker: &mut CollisionTracker,
) -> AgentImportSummary {
    let mut agent_warnings = parsed.warnings;
    let mut added = Vec::new();
    let mut modified = Vec::new();
    let mut unchanged_count = 0;

    for server in &parsed.servers {
        agent_warnings.extend(collect_server_secret_warnings(server));

        match existing_config.mcp_servers.get(&server.name) {
            None => added.push(server.clone()),
            Some(existing) if server_changed(existing, server) => {
                modified.push((
                    server.name.clone(),
                    server.clone(),
                    existing_to_native(&server.name, existing),
                ));
            }
            Some(_) => unchanged_count += 1,
        }

        tracker.record_server(agent, &parsed.source_path, server, on_conflict);
    }

    tracker.warnings.extend(agent_warnings.clone());

    let diff = ImportDiff {
        agent: agent.id().to_string(),
        mcp_added: added,
        mcp_modified: modified,
        instructions_added: Vec::new(),
        instructions_modified: Vec::new(),
    };

    AgentImportSummary {
        agent: agent.id().to_string(),
        name: agent.name().to_string(),
        source_path: parsed.source_path,
        servers_discovered: parsed.servers.len(),
        added_count: diff.mcp_added.len(),
        modified_count: diff.mcp_modified.len(),
        unchanged_count,
        diff,
        warnings: agent_warnings,
    }
}

struct FinalizedServers {
    merged_added: Vec<NativeMcpServer>,
    merged_modified: Vec<(String, NativeMcpServer, NativeMcpServer)>,
    resolved_servers: BTreeMap<String, McpServerConfig>,
    merge_summary: TomlMergeSummary,
    warnings: Vec<String>,
}

fn finalize_resolved_servers(
    seen_servers: BTreeMap<String, (String, String, NativeMcpServer)>,
    existing_config: &Config,
    on_conflict: ConflictPolicy,
    redact_secrets: bool,
) -> FinalizedServers {
    let mut out = FinalizedServers {
        merged_added: Vec::new(),
        merged_modified: Vec::new(),
        resolved_servers: BTreeMap::new(),
        merge_summary: TomlMergeSummary::default(),
        warnings: Vec::new(),
    };

    for (name, (_, _, native_server)) in seen_servers {
        let mut canonical = native_server.to_mcp_server_config();
        if redact_secrets {
            let (redacted, redact_warnings) = redact_server_for_write(&name, &canonical);
            canonical = redacted;
            out.warnings.extend(redact_warnings);
        }

        match existing_config.mcp_servers.get(&name) {
            None => {
                out.merged_added.push(native_server);
                out.merge_summary.added.push(name.clone());
                out.resolved_servers.insert(name, canonical);
            }
            Some(existing) if server_changed(existing, &native_server) => {
                out.merged_modified.push((
                    name.clone(),
                    native_server,
                    existing_to_native(&name, existing),
                ));
                if on_conflict == ConflictPolicy::Overwrite {
                    out.merge_summary.overwritten.push(name.clone());
                    out.resolved_servers.insert(name, canonical);
                } else {
                    out.merge_summary.kept.push(name.clone());
                }
            }
            Some(_) => {}
        }
    }

    out
}

/// Plan an MCP import for a specific list of `McpAgent`s against a supplied `Config`.
pub fn plan_mcp_import_for_agents(
    project_root: &Path,
    agents: &[McpAgent],
    config_path: &Path,
    existing_config: &Config,
    on_conflict: ConflictPolicy,
    dry_run: bool,
    redact_secrets: bool,
) -> Result<McpImportPlan> {
    let mut agent_summaries = Vec::with_capacity(agents.len());
    let mut tracker = CollisionTracker::new();

    for &agent in agents {
        let parsed = parse_agent_mcp(project_root, agent)?;
        let summary =
            summarize_parsed_agent(agent, parsed, existing_config, on_conflict, &mut tracker);
        agent_summaries.push(summary);
    }

    let mut warnings = tracker.warnings;
    let finalized = finalize_resolved_servers(
        tracker.seen_servers,
        existing_config,
        on_conflict,
        redact_secrets,
    );
    warnings.extend(finalized.warnings);

    let canonical_root = project_root.canonicalize().ok();
    let display_config_path = config_path
        .strip_prefix(project_root)
        .or_else(|_| {
            canonical_root
                .as_deref()
                .ok_or(())
                .and_then(|root| config_path.strip_prefix(root).map_err(|_| ()))
        })
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| config_path.display().to_string());

    Ok(McpImportPlan {
        config_path: display_config_path,
        on_conflict,
        dry_run,
        redact_secrets,
        agents: agent_summaries,
        collisions: tracker.collisions,
        warnings,
        merged_added: finalized.merged_added,
        merged_modified: finalized.merged_modified,
        skipped_collisions: tracker.skipped_collision_names.into_iter().collect(),
        merge_summary: finalized.merge_summary,
        scaffolded_agents: Vec::new(),
        has_enabled_agent_targets: existing_config.agents.values().any(|agent| agent.enabled),
        resolved_servers: finalized.resolved_servers,
    })
}

/// Sanitize an identifier into an uppercase POSIX environment variable name.
fn sanitize_env_placeholder(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_uppercase());
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "SECRET_VALUE".to_string()
    } else if trimmed.as_bytes()[0].is_ascii_digit() {
        format!("MCP_{trimmed}")
    } else {
        trimmed.to_string()
    }
}

/// Replace plaintext sensitive values in a `McpServerConfig` with `${ENV_VAR}` placeholders
/// before writing to `agentsync.toml`. Never resolves host environment variables.
pub fn redact_server_for_write(
    server_name: &str,
    config: &McpServerConfig,
) -> (McpServerConfig, Vec<String>) {
    let mut redacted = config.clone();
    let mut warnings = Vec::new();

    for (key, value) in &mut redacted.env {
        if is_sensitive_key(key) && !is_environment_reference(value) {
            let placeholder = format!("${{{}}}", sanitize_env_placeholder(key));
            *value = placeholder.clone();
            warnings.push(format!(
                "Server '{server_name}': redacted plaintext env secret into placeholder {placeholder}."
            ));
        }
    }

    for (key, value) in &mut redacted.headers {
        if is_sensitive_key(key) && !is_header_environment_reference(value) {
            let env_var = sanitize_env_placeholder(key);
            let placeholder = if value.trim_start().starts_with("Bearer ")
                || value.trim_start().starts_with("bearer ")
            {
                format!("Bearer ${{{env_var}}}")
            } else {
                format!("${{{env_var}}}")
            };
            *value = placeholder.clone();
            warnings.push(format!(
                "Server '{server_name}': redacted plaintext header secret into placeholder {placeholder}."
            ));
        }
    }

    let (redacted_args, arg_redacted) = redact_args_to_placeholders(&redacted.args);
    if arg_redacted {
        redacted.args = redacted_args;
        warnings.push(format!(
            "Server '{server_name}': redacted plaintext secret in command arguments into ${{ENV_VAR}} placeholder."
        ));
    }

    if let Some(ref url) = redacted.url
        && has_opaque_sensitive_url_value(url)
    {
        redacted.url = Some(redact_url_to_placeholders(url));
        warnings.push(format!(
            "Server '{server_name}': redacted plaintext credential in URL into ${{ENV_VAR}} placeholder."
        ));
    }

    (redacted, warnings)
}

fn redact_args_to_placeholders(args: &[String]) -> (Vec<String>, bool) {
    let mut out = Vec::with_capacity(args.len());
    let mut changed = false;
    let mut next_placeholder: Option<String> = None;

    for arg in args {
        if let Some(var_name) = next_placeholder.take() {
            let (redacted, did_change) = redact_pending_flag_value(arg, &var_name);
            out.push(redacted);
            changed |= did_change;
            continue;
        }

        if arg.starts_with('-') {
            let (redacted, did_change, pending) = redact_flag_arg(arg);
            out.push(redacted);
            changed |= did_change;
            next_placeholder = pending;
            continue;
        }

        let (redacted, did_change) = redact_positional_arg(arg);
        out.push(redacted);
        changed |= did_change;
    }

    (out, changed)
}

fn redact_pending_flag_value(arg: &str, var_name: &str) -> (String, bool) {
    if !arg.trim().is_empty() && !is_header_environment_reference(arg) {
        (format!("${{{var_name}}}"), true)
    } else {
        (arg.to_string(), false)
    }
}

fn redact_flag_arg(arg: &str) -> (String, bool, Option<String>) {
    let flag = arg.trim_start_matches('-');
    let prefix = &arg[..arg.len() - flag.len()];

    if let Some((key, sep, val)) = split_key_sep_val(flag) {
        if is_sensitive_flag_key(key)
            && !val.trim().is_empty()
            && !is_header_environment_reference(val)
        {
            let var_name = sanitize_env_placeholder(key);
            return (format!("{prefix}{key}{sep}${{{var_name}}}"), true, None);
        }
        if is_url_with_opaque_secret(val) {
            let safe_url = redact_url_to_placeholders(val);
            return (format!("{prefix}{key}{sep}{safe_url}"), true, None);
        }
        return (arg.to_string(), false, None);
    }

    let pending = is_sensitive_flag_key(flag).then(|| sanitize_env_placeholder(flag));
    (arg.to_string(), false, pending)
}

fn redact_positional_arg(arg: &str) -> (String, bool) {
    if is_url_with_opaque_secret(arg) {
        return (redact_url_to_placeholders(arg), true);
    }

    if let Some((key, sep, val)) = split_key_sep_val(arg)
        && is_sensitive_key(key.trim().trim_start_matches('-'))
        && !val.trim().is_empty()
        && !is_header_environment_reference(val.trim())
    {
        let var_name = sanitize_env_placeholder(key);
        return (format!("{key}{sep}${{{var_name}}}"), true);
    }

    (arg.to_string(), false)
}

fn is_url_with_opaque_secret(value: &str) -> bool {
    (value.contains("://") || value.starts_with("//")) && has_opaque_sensitive_url_value(value)
}

fn split_key_sep_val(value: &str) -> Option<(&str, char, &str)> {
    let eq = value.find('=');
    let col = value.find(':');
    let (offset, sep) = match (eq, col) {
        (Some(e), Some(c)) if c < e => (c, ':'),
        (Some(e), _) => (e, '='),
        (None, Some(c)) => (c, ':'),
        (None, None) => return None,
    };
    Some((&value[..offset], sep, &value[offset + 1..]))
}

fn is_sensitive_flag_key(key: &str) -> bool {
    is_sensitive_key(key) || matches!(key.to_ascii_lowercase().as_str(), "k" | "p" | "t")
}

fn redact_url_to_placeholders(value: &str) -> String {
    let (scheme, rest) = value.split_once("://").unwrap_or(("", value));
    let (authority_prefix, rest) = if scheme.is_empty() {
        rest.strip_prefix("//")
            .map_or(("", rest), |stripped| ("//", stripped))
    } else {
        ("", rest)
    };
    let (rest, fragment) = rest
        .split_once('#')
        .map_or((rest, None), |(before, frag)| (before, Some(frag)));
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, path_query) = rest.split_at(authority_end);
    let (path, query) = path_query
        .split_once('?')
        .map_or((path_query, None), |(p, q)| (p, Some(q)));

    let safe_authority = redact_authority_to_placeholders(authority);
    let mut result = if scheme.is_empty() {
        format!("{authority_prefix}{safe_authority}{path}")
    } else {
        format!("{scheme}://{safe_authority}{path}")
    };

    if let Some(q) = query {
        result.push('?');
        result.push_str(&redact_query_to_placeholders(q));
    }

    if let Some(frag) = fragment {
        result.push('#');
        result.push_str(frag);
    }

    result
}

fn redact_authority_to_placeholders(authority: &str) -> String {
    let Some((userinfo, host)) = authority.rsplit_once('@') else {
        return authority.to_string();
    };

    let safe_userinfo = if let Some((user, pass)) = userinfo.split_once(':') {
        let safe_user = preserve_or_placeholder(user, "${MCP_URL_USER}");
        let safe_pass = preserve_or_placeholder(pass, "${MCP_URL_PASSWORD}");
        format!("{safe_user}:{safe_pass}")
    } else if is_environment_reference(userinfo) {
        userinfo.to_string()
    } else {
        "${MCP_URL_TOKEN}".to_string()
    };

    format!("{safe_userinfo}@{host}")
}

fn preserve_or_placeholder(value: &str, placeholder: &str) -> String {
    if value.is_empty() || is_environment_reference(value) {
        value.to_string()
    } else {
        placeholder.to_string()
    }
}

fn redact_query_to_placeholders(query: &str) -> String {
    query
        .split('&')
        .map(|param| {
            let Some((k, v)) = param.split_once('=') else {
                return param.to_string();
            };
            if is_sensitive_url_query_key(k) && !v.is_empty() && !is_environment_reference(v) {
                format!("{k}=${{{}}}", sanitize_env_placeholder(k))
            } else {
                param.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// Merge `[mcp_servers.<name>]` tables into an existing TOML document using `toml_edit`,
/// preserving existing comments, key order, and unrelated sections.
pub fn merge_mcp_servers_into_toml(
    existing_toml: &str,
    servers: &BTreeMap<String, McpServerConfig>,
    on_conflict: ConflictPolicy,
) -> Result<(String, TomlMergeSummary)> {
    let mut doc = existing_toml
        .parse::<DocumentMut>()
        .context("Failed to parse existing agentsync.toml with toml_edit")?;

    let mut summary = TomlMergeSummary::default();
    if servers.is_empty() {
        return Ok((doc.to_string(), summary));
    }

    let mcp_entry = doc.entry("mcp_servers").or_insert_with(|| {
        let mut tbl = Table::new();
        tbl.set_implicit(true);
        Item::Table(tbl)
    });

    let mcp_table = mcp_entry
        .as_table_mut()
        .context("[mcp_servers] in agentsync.toml must be a TOML table")?;

    for (name, config) in servers {
        let exists = mcp_table.contains_key(name);
        if exists {
            match on_conflict {
                ConflictPolicy::Keep | ConflictPolicy::Skip => {
                    summary.kept.push(name.clone());
                    continue;
                }
                ConflictPolicy::Overwrite => {
                    mcp_table.insert(name, Item::Table(mcp_server_to_toml_table(config)));
                    summary.overwritten.push(name.clone());
                }
            }
        } else {
            mcp_table.insert(name, Item::Table(mcp_server_to_toml_table(config)));
            summary.added.push(name.clone());
        }
    }

    Ok((doc.to_string(), summary))
}

fn mcp_server_to_toml_table(config: &McpServerConfig) -> Table {
    let mut table = Table::new();

    if let Some(ref cmd) = config.command {
        table.insert("command", toml_value(cmd.clone()));
    }
    if !config.args.is_empty() {
        let mut arr = Array::new();
        for arg in &config.args {
            arr.push(arg.clone());
        }
        table.insert("args", toml_value(arr));
    }
    if let Some(ref url) = config.url {
        table.insert("url", toml_value(url.clone()));
    }
    if let Some(ref transport_type) = config.transport_type {
        table.insert("type", toml_value(transport_type.clone()));
    }
    if config.disabled {
        table.insert("disabled", toml_value(true));
    }
    if !config.env.is_empty() {
        let mut env_table = Table::new();
        for (k, v) in &config.env {
            env_table.insert(k, toml_value(v.clone()));
        }
        table.insert("env", Item::Table(env_table));
    }
    if !config.headers.is_empty() {
        let mut headers_table = Table::new();
        for (k, v) in &config.headers {
            headers_table.insert(k, toml_value(v.clone()));
        }
        table.insert("headers", Item::Table(headers_table));
    }

    table
}

/// Scaffold minimal enabled `[agents.<id>]` tables into a new TOML config using `toml_edit`.
fn scaffold_agents_into_toml(existing_toml: &str, agent_ids: &[String]) -> Result<String> {
    let mut doc = existing_toml
        .parse::<DocumentMut>()
        .context("Failed to parse agentsync.toml with toml_edit")?;

    if agent_ids.is_empty() {
        return Ok(doc.to_string());
    }

    if !doc.contains_key("source_dir") {
        doc.insert("source_dir", toml_value("."));
    }

    let agents_entry = doc.entry("agents").or_insert_with(|| {
        let mut tbl = Table::new();
        tbl.set_implicit(true);
        Item::Table(tbl)
    });

    let agents_table = agents_entry
        .as_table_mut()
        .context("[agents] in agentsync.toml must be a TOML table")?;

    for agent_id in agent_ids {
        if agents_table.contains_key(agent_id) {
            continue;
        }
        let mut agent_table = Table::new();
        agent_table.insert("enabled", toml_value(true));
        if let Some(mcp_agent) = McpAgent::from_id(agent_id) {
            agent_table.insert("description", toml_value(mcp_agent.name()));
        }
        agents_table.insert(agent_id, Item::Table(agent_table));
    }

    Ok(doc.to_string())
}

/// Apply a planned MCP import to `.agents/agentsync.toml` (or the active config file).
///
/// Never deletes or modifies any source native MCP files.
pub fn apply_mcp_import(project_root: &Path, plan: &McpImportPlan) -> Result<TomlMergeSummary> {
    let canonical_root = canonicalize_project_root(project_root)?;
    let (config_path, config_exists) = resolve_project_config_path(project_root)?;

    let creating_new_config = !config_exists;
    let existing_toml = if config_exists {
        // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- config_path is validated via resolve_project_config_path without following symlinks
        fs::read_to_string(&config_path)
            .with_context(|| format!("Failed to read {}", config_path.display()))?
    } else {
        String::new()
    };

    let base_toml = if creating_new_config && !plan.scaffolded_agents.is_empty() {
        scaffold_agents_into_toml(&existing_toml, &plan.scaffolded_agents)?
    } else {
        existing_toml
    };

    let (updated_toml, summary) =
        merge_mcp_servers_into_toml(&base_toml, &plan.resolved_servers, plan.on_conflict)?;

    if !summary.added.is_empty() || !summary.overwritten.is_empty() {
        let canonical_parent = ensure_project_parent_dir(&canonical_root, &config_path)?;
        let file_name = config_path
            .file_name()
            .context("Config path is missing its filename")?;
        let target = canonical_parent.join(file_name);

        match fs::symlink_metadata(&target) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                anyhow::bail!("Refusing to follow symlink at {}", target.display());
            }
            Ok(metadata) if !metadata.is_file() => {
                anyhow::bail!(
                    "Expected regular file at {}, found non-file",
                    target.display()
                );
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Failed to inspect {}", target.display()));
            }
        }

        let mut temporary = NamedTempFile::new_in(&canonical_parent)
            .with_context(|| format!("Failed to stage config write for {}", target.display()))?;
        temporary
            .write_all(updated_toml.as_bytes())
            .with_context(|| format!("Failed to write staged config for {}", target.display()))?;
        temporary
            .as_file()
            .sync_all()
            .with_context(|| format!("Failed to sync staged config for {}", target.display()))?;

        if config_exists {
            temporary
                .persist(&target)
                .map_err(|error| error.error)
                .with_context(|| format!("Failed to atomically update {}", target.display()))?;
        } else {
            temporary
                .persist_noclobber(&target)
                .map_err(|error| error.error)
                .with_context(|| format!("Failed to atomically create {}", target.display()))?;
        }
    }

    Ok(summary)
}

/// Format a human-readable, secret-redacted preview of an `McpImportPlan`.
pub fn format_plan_preview_lines(plan: &McpImportPlan) -> Vec<String> {
    let mut lines = Vec::new();

    if plan.agents.is_empty() {
        lines.push("No native MCP configuration files found.".to_string());
        return lines;
    }

    for agent in &plan.agents {
        lines.push(format!(
            "  • {} ({}) — {} server(s): +{} added, ~{} modified, ={} unchanged",
            agent.name,
            agent.source_path,
            agent.servers_discovered,
            agent.added_count,
            agent.modified_count,
            agent.unchanged_count
        ));
        for server in &agent.diff.mcp_added {
            lines.push(format!(
                "      + {} ({})",
                server.name,
                server.redacted_summary()
            ));
        }
        for (name, imported, existing) in &agent.diff.mcp_modified {
            lines.push(format!(
                "      ~ {} (existing: {} -> imported: {})",
                name,
                existing.redacted_summary(),
                imported.redacted_summary()
            ));
        }
    }

    if !plan.collisions.is_empty() {
        lines.push(String::new());
        lines.push(format!("Collisions ({}):", plan.collisions.len()));
        for collision in &plan.collisions {
            lines.push(format!(
                "  ! '{}' differs between {} ({}) and {} ({}) -> {}",
                collision.server_name,
                collision.first_agent,
                collision.first_source,
                collision.conflicting_agent,
                collision.conflicting_source,
                collision.resolution
            ));
        }
    }

    if !plan.warnings.is_empty() {
        lines.push(String::new());
        lines.push(format!("Warnings ({}):", plan.warnings.len()));
        for warning in &plan.warnings {
            lines.push(format!("  ⚠ {warning}"));
        }
    }

    lines
}

/// List agents with native configuration files in `project_root`.
pub fn list_agents_with_config(project_root: &Path) -> Vec<String> {
    let mut agents: BTreeSet<String> = discover_project_mcp_agents(project_root)
        .into_iter()
        .map(|a| a.id().to_string())
        .collect();

    let instruction_checks = [
        ("CLAUDE.md", "claude"),
        (".github/copilot-instructions.md", "copilot"),
        ("AGENTS.md", "codex"),
        ("GEMINI.md", "gemini"),
        ("QWEN.md", "qwen"),
        (".cursor/rules/agentsync.mdc", "cursor"),
    ];

    for (file, agent) in instruction_checks {
        if validate_project_file_for_read(project_root, &project_root.join(file))
            .ok()
            .flatten()
            .is_some()
        {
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
      "env": {
        "API_TOKEN": "MCP_IMPORT_ENV_CANARY_77bd",
        "TOKEN_REF": "${MCP_IMPORT_REFERENCE_CANARY}",
        "MCP_IMPORT_KEY_IDENTIFIER_CANARY_6d3": "MCP_IMPORT_KEY_VALUE_CANARY"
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

    #[test]
    fn test_parse_all_17_project_level_mcp_agents() {
        let stdio_server = McpServerConfig {
            command: Some("npx".to_string()),
            args: vec!["-y".to_string(), "@mcp/filesystem".to_string()],
            env: BTreeMap::from([("NODE_ENV".to_string(), "production".to_string())]),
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
            headers: BTreeMap::from([(
                "Authorization".to_string(),
                "Bearer ${API_TOKEN}".to_string(),
            )]),
            transport_type: Some("sse".to_string()),
            disabled: false,
        };

        let project_agents: Vec<McpAgent> = McpAgent::all()
            .iter()
            .copied()
            .filter(|a| !a.is_global())
            .collect();
        assert_eq!(project_agents.len(), 17);

        for agent in project_agents {
            let temp_dir = TempDir::new().unwrap();
            let servers_map: BTreeMap<&str, &McpServerConfig> =
                BTreeMap::from([("fs", &stdio_server), ("remote", &remote_server)]);
            let rendered = agent.formatter().format_to_string(&servers_map).unwrap();
            let config_path = agent.resolved_config_path(temp_dir.path()).unwrap();
            if let Some(parent) = config_path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&config_path, &rendered).unwrap();

            let parsed = parse_agent_mcp(temp_dir.path(), agent).unwrap();
            assert_eq!(
                parsed.servers.len(),
                2,
                "Expected 2 servers for agent {}",
                agent.id()
            );

            let parsed_fs = parsed
                .servers
                .iter()
                .find(|s| s.name == "fs")
                .unwrap_or_else(|| panic!("Missing fs server for {}", agent.id()));
            assert_eq!(parsed_fs.command.as_deref(), Some("npx"), "{}", agent.id());
            assert_eq!(
                parsed_fs.args,
                vec!["-y", "@mcp/filesystem"],
                "{}",
                agent.id()
            );
            assert_eq!(
                parsed_fs.env.get("NODE_ENV").map(String::as_str),
                Some("production"),
                "{}",
                agent.id()
            );
            assert!(!parsed_fs.disabled, "{}", agent.id());

            let parsed_remote = parsed
                .servers
                .iter()
                .find(|s| s.name == "remote")
                .unwrap_or_else(|| panic!("Missing remote server for {}", agent.id()));
            assert_eq!(
                parsed_remote.url.as_deref(),
                Some("https://mcp.example.com/sse"),
                "{}",
                agent.id()
            );
            assert_eq!(
                parsed_remote
                    .headers
                    .get("Authorization")
                    .map(String::as_str),
                Some("Bearer ${API_TOKEN}"),
                "{}",
                agent.id()
            );

            if agent == McpAgent::Kimi {
                assert_eq!(parsed_remote.transport_type.as_deref(), Some("sse"));
            }
            if agent == McpAgent::GeminiCli {
                assert!(
                    parsed.warnings.is_empty(),
                    "Gemini trust field should be stripped without warnings, got: {:?}",
                    parsed.warnings
                );
            }
        }
    }

    #[test]
    fn test_format_specific_normalizations() {
        let temp_dir = TempDir::new().unwrap();
        create_test_project(
            &temp_dir,
            &[
                (
                    ".codex/config.toml",
                    r#"
[mcp_servers.codex_remote]
url = "https://api.example.com/mcp"
[mcp_servers.codex_remote.http_headers]
Authorization = "Bearer ${CODEX_TOKEN}"
"#,
                ),
                (
                    ".gemini/settings.json",
                    r#"{
  "theme": "dark",
  "mcpServers": {
    "gem": {
      "command": "node",
      "args": ["gem.js"],
      "trust": true
    }
  }
}"#,
                ),
                (
                    "opencode.json",
                    r#"{
  "model": "claude-sonnet",
  "mcp": {
    "oc_local": {
      "type": "local",
      "command": ["npx", "-y", "oc-server"],
      "environment": { "OC_KEY": "${OC_KEY}" },
      "enabled": false
    }
  }
}"#,
                ),
                (
                    ".kilo/kilo.jsonc",
                    r#"{
  // Kilo Code comment
  "mcp": {
    "kilo_local": {
      "type": "local",
      "command": ["uvx", "kilo-mcp"],
      "environment": { "KILO_ENV": "dev" },
      "enabled": true,
    },
  },
}"#,
                ),
                (
                    ".agents/mcp_config.json",
                    r#"{
  "mcpServers": {
    "agy_remote": {
      "serverUrl": "https://agy.example.com/mcp"
    }
  }
}"#,
                ),
                (
                    ".kimi-code/mcp.json",
                    r#"{
  "mcpServers": {
    "kimi_sse": {
      "url": "https://kimi.example.com/sse",
      "transport": "sse"
    }
  }
}"#,
                ),
            ],
        );

        let codex = parse_agent_mcp(temp_dir.path(), McpAgent::CodexCli).unwrap();
        assert_eq!(
            codex.servers[0]
                .headers
                .get("Authorization")
                .map(String::as_str),
            Some("Bearer ${CODEX_TOKEN}")
        );

        let gemini = parse_agent_mcp(temp_dir.path(), McpAgent::GeminiCli).unwrap();
        assert!(gemini.warnings.is_empty());
        assert_eq!(gemini.servers[0].command.as_deref(), Some("node"));

        let opencode = parse_agent_mcp(temp_dir.path(), McpAgent::OpenCode).unwrap();
        assert_eq!(opencode.servers[0].command.as_deref(), Some("npx"));
        assert_eq!(opencode.servers[0].args, vec!["-y", "oc-server"]);
        assert_eq!(
            opencode.servers[0].env.get("OC_KEY").map(String::as_str),
            Some("${OC_KEY}")
        );
        assert!(opencode.servers[0].disabled);

        let kilocode = parse_agent_mcp(temp_dir.path(), McpAgent::KiloCode).unwrap();
        assert_eq!(kilocode.servers[0].command.as_deref(), Some("uvx"));
        assert_eq!(kilocode.servers[0].args, vec!["kilo-mcp"]);
        assert_eq!(
            kilocode.servers[0].env.get("KILO_ENV").map(String::as_str),
            Some("dev")
        );
        assert!(!kilocode.servers[0].disabled);

        let agy = parse_agent_mcp(temp_dir.path(), McpAgent::AntigravityCli).unwrap();
        assert_eq!(
            agy.servers[0].url.as_deref(),
            Some("https://agy.example.com/mcp")
        );

        let kimi = parse_agent_mcp(temp_dir.path(), McpAgent::Kimi).unwrap();
        assert_eq!(kimi.servers[0].transport_type.as_deref(), Some("sse"));
    }

    #[test]
    fn test_server_changed_compares_all_fields() {
        let base = McpServerConfig {
            command: Some("npx".to_string()),
            args: vec!["server".to_string()],
            env: BTreeMap::from([("A".to_string(), "1".to_string())]),
            url: Some("https://example.com".to_string()),
            headers: BTreeMap::from([("X-Test".to_string(), "v".to_string())]),
            transport_type: Some("http".to_string()),
            disabled: false,
        };
        let identical = NativeMcpServer::from_mcp_server_config("s".to_string(), &base);
        assert!(!server_changed(&base, &identical));

        let mut diff_env = identical.clone();
        diff_env.env.insert("A".to_string(), "2".to_string());
        assert!(server_changed(&base, &diff_env));

        let mut diff_url = identical.clone();
        diff_url.url = Some("https://other.example.com".to_string());
        assert!(server_changed(&base, &diff_url));

        let mut diff_headers = identical.clone();
        diff_headers
            .headers
            .insert("X-Test".to_string(), "v2".to_string());
        assert!(server_changed(&base, &diff_headers));

        let mut diff_transport = identical.clone();
        diff_transport.transport_type = Some("sse".to_string());
        assert!(server_changed(&base, &diff_transport));

        let mut diff_disabled = identical.clone();
        diff_disabled.disabled = true;
        assert!(server_changed(&base, &diff_disabled));
    }

    #[test]
    fn test_cross_agent_collision_policies() {
        let temp_dir = TempDir::new().unwrap();
        create_test_project(
            &temp_dir,
            &[
                (
                    ".mcp.json",
                    r#"{"mcpServers": {"shared": {"command": "node", "args": ["v1.js"]}}}"#,
                ),
                (
                    ".cursor/mcp.json",
                    r#"{"mcpServers": {"shared": {"command": "node", "args": ["v2.js"]}}}"#,
                ),
            ],
        );

        let keep_plan = plan_mcp_import(
            temp_dir.path(),
            Some(&["claude".to_string(), "cursor".to_string()]),
            ConflictPolicy::Keep,
            true,
            true,
        )
        .unwrap();
        assert_eq!(keep_plan.collisions.len(), 1);
        assert_eq!(keep_plan.resolved_servers["shared"].args, vec!["v1.js"]);

        let overwrite_plan = plan_mcp_import(
            temp_dir.path(),
            Some(&["claude".to_string(), "cursor".to_string()]),
            ConflictPolicy::Overwrite,
            true,
            true,
        )
        .unwrap();
        assert_eq!(overwrite_plan.collisions.len(), 1);
        assert_eq!(
            overwrite_plan.resolved_servers["shared"].args,
            vec!["v2.js"]
        );

        let skip_plan = plan_mcp_import(
            temp_dir.path(),
            Some(&["claude".to_string(), "cursor".to_string()]),
            ConflictPolicy::Skip,
            true,
            true,
        )
        .unwrap();
        assert_eq!(skip_plan.collisions.len(), 1);
        assert!(!skip_plan.resolved_servers.contains_key("shared"));
        assert_eq!(skip_plan.skipped_collisions, vec!["shared".to_string()]);
    }

    #[test]
    fn test_toml_edit_preserves_comments_and_round_trips_config() {
        let existing = r#"# Top-level repository comment
source_dir = "."

# Agent definitions
[agents.claude]
enabled = true

[mcp_servers.existing]
# Keep this comment
command = "existing-cmd"
"#;

        let mut incoming = BTreeMap::new();
        incoming.insert(
            "existing".to_string(),
            McpServerConfig {
                command: Some("changed-cmd".to_string()),
                args: Vec::new(),
                env: BTreeMap::new(),
                url: None,
                headers: BTreeMap::new(),
                transport_type: None,
                disabled: false,
            },
        );
        incoming.insert(
            "remote_sse".to_string(),
            McpServerConfig {
                command: None,
                args: Vec::new(),
                env: BTreeMap::new(),
                url: Some("https://mcp.example.com/sse".to_string()),
                headers: BTreeMap::from([(
                    "Authorization".to_string(),
                    "Bearer ${MCP_TOKEN}".to_string(),
                )]),
                transport_type: Some("sse".to_string()),
                disabled: false,
            },
        );

        let (merged, summary) =
            merge_mcp_servers_into_toml(existing, &incoming, ConflictPolicy::Keep).unwrap();
        assert!(merged.contains("# Top-level repository comment"));
        assert!(merged.contains("# Keep this comment"));
        assert!(merged.contains("command = \"existing-cmd\""));
        assert_eq!(summary.kept, vec!["existing".to_string()]);
        assert_eq!(summary.added, vec!["remote_sse".to_string()]);

        let temp_dir = TempDir::new().unwrap();
        let config_path = temp_dir.path().join(".agents/agentsync.toml");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();
        fs::write(&config_path, &merged).unwrap();

        let loaded = Config::load(&config_path).unwrap();
        assert_eq!(
            loaded.mcp_servers["existing"].command.as_deref(),
            Some("existing-cmd")
        );
        assert_eq!(
            loaded.mcp_servers["remote_sse"].url.as_deref(),
            Some("https://mcp.example.com/sse")
        );
        assert_eq!(
            loaded.mcp_servers["remote_sse"].transport_type.as_deref(),
            Some("sse")
        );
    }

    #[test]
    fn test_redact_server_for_write_replaces_plaintext_secrets() {
        let server = McpServerConfig {
            command: Some("mcp-cli".to_string()),
            args: vec![
                "--api-key".to_string(),
                "SUPER_SECRET_ARG_CANARY".to_string(),
                "--token=SUPER_SECRET_INLINE_CANARY".to_string(),
            ],
            env: BTreeMap::from([
                ("API_TOKEN".to_string(), "SUPER_SECRET_ENV_CANARY".to_string()),
                ("SAFE_REF".to_string(), "${EXISTING_REF}".to_string()),
                ("LOG_LEVEL".to_string(), "info".to_string()),
            ]),
            url: Some("https://user:SUPER_SECRET_PASS_CANARY@mcp.example.com/v1?api_key=SUPER_SECRET_QUERY_CANARY".to_string()),
            headers: BTreeMap::from([(
                "Authorization".to_string(),
                format!("{} {}", "Bearer", "SUPER_SECRET_HEADER_CANARY"),
            )]),
            transport_type: Some("http".to_string()),
            disabled: false,
        };

        let (redacted, warnings) = redact_server_for_write("demo", &server);
        assert!(!warnings.is_empty());
        assert_eq!(redacted.env["API_TOKEN"], "${API_TOKEN}");
        assert_eq!(redacted.env["SAFE_REF"], "${EXISTING_REF}");
        assert_eq!(redacted.env["LOG_LEVEL"], "info");
        assert_eq!(redacted.headers["Authorization"], "Bearer ${AUTHORIZATION}");
        assert_eq!(redacted.args[1], "${API_KEY}");
        assert_eq!(redacted.args[2], "--token=${TOKEN}");

        let serialized = toml::to_string_pretty(&redacted).unwrap();
        for canary in [
            "SUPER_SECRET_ARG_CANARY",
            "SUPER_SECRET_INLINE_CANARY",
            "SUPER_SECRET_ENV_CANARY",
            "SUPER_SECRET_PASS_CANARY",
            "SUPER_SECRET_QUERY_CANARY",
            "SUPER_SECRET_HEADER_CANARY",
        ] {
            assert!(!serialized.contains(canary), "Leaked canary {canary}");
        }
        assert!(detect_plaintext_secrets(&redacted.env, &redacted.headers).is_empty());
    }

    #[test]
    fn test_auto_discovery_excludes_global_claude_desktop() {
        let temp_dir = TempDir::new().unwrap();
        let discovered = discover_project_mcp_agents(temp_dir.path());
        assert!(!discovered.contains(&McpAgent::ClaudeDesktop));

        let explicit =
            resolve_target_agents(temp_dir.path(), Some(&["claude-desktop".to_string()])).unwrap();
        assert_eq!(explicit, vec![McpAgent::ClaudeDesktop]);
    }

    #[test]
    fn test_import_ignores_ancestor_config_outside_project_root() {
        let workspace = TempDir::new().unwrap();
        let ancestor_cfg = workspace.path().join(".agents/agentsync.toml");
        fs::create_dir_all(ancestor_cfg.parent().unwrap()).unwrap();
        let ancestor_original =
            "# ancestor sentinel\n[mcp_servers.ancestor_srv]\ncommand = \"keep-ancestor\"\n";
        fs::write(&ancestor_cfg, ancestor_original).unwrap();

        let subproject = workspace.path().join("subproject");
        fs::create_dir_all(&subproject).unwrap();
        fs::write(
            subproject.join(".mcp.json"),
            r#"{"mcpServers":{"local_srv":{"command":"npx","args":["local"]}}}"#,
        )
        .unwrap();

        let plan = plan_mcp_import(&subproject, None, ConflictPolicy::Keep, false, true).unwrap();
        assert_eq!(plan.config_path, ".agents/agentsync.toml");
        assert_eq!(plan.merge_summary.added, vec!["local_srv".to_string()]);

        apply_mcp_import(&subproject, &plan).unwrap();

        assert_eq!(
            fs::read_to_string(&ancestor_cfg).unwrap(),
            ancestor_original
        );
        let local_cfg = Config::load(&subproject.join(".agents/agentsync.toml")).unwrap();
        assert!(local_cfg.mcp_servers.contains_key("local_srv"));
        assert!(!local_cfg.mcp_servers.contains_key("ancestor_srv"));
    }

    #[cfg(unix)]
    #[test]
    fn test_rejects_symlinked_agents_dir() {
        use std::os::unix::fs::symlink;

        let outside = TempDir::new().unwrap();
        let outside_dir = outside.path().join("external-agents");
        fs::create_dir_all(&outside_dir).unwrap();
        let canary = outside_dir.join("agentsync.toml");
        let canary_content = "# canary outside\n";
        fs::write(&canary, canary_content).unwrap();

        let project = TempDir::new().unwrap();
        fs::write(
            project.path().join(".mcp.json"),
            r#"{"mcpServers":{"demo":{"command":"npx","args":["demo"]}}}"#,
        )
        .unwrap();
        symlink(&outside_dir, project.path().join(".agents")).unwrap();

        let plan_err =
            plan_mcp_import(project.path(), None, ConflictPolicy::Keep, false, true).unwrap_err();
        assert!(plan_err.to_string().contains("symlink"), "{plan_err:#}");

        let dummy_plan = McpImportPlan {
            config_path: ".agents/agentsync.toml".to_string(),
            on_conflict: ConflictPolicy::Keep,
            dry_run: false,
            redact_secrets: true,
            agents: Vec::new(),
            collisions: Vec::new(),
            warnings: Vec::new(),
            merged_added: Vec::new(),
            merged_modified: Vec::new(),
            skipped_collisions: Vec::new(),
            merge_summary: TomlMergeSummary::default(),
            scaffolded_agents: Vec::new(),
            has_enabled_agent_targets: false,
            resolved_servers: BTreeMap::from([(
                "demo".to_string(),
                McpServerConfig {
                    command: Some("npx".to_string()),
                    args: Vec::new(),
                    env: BTreeMap::new(),
                    url: None,
                    headers: BTreeMap::new(),
                    transport_type: None,
                    disabled: false,
                },
            )]),
        };
        let apply_err = apply_mcp_import(project.path(), &dummy_plan).unwrap_err();
        assert!(apply_err.to_string().contains("symlink"), "{apply_err:#}");
        assert_eq!(fs::read_to_string(&canary).unwrap(), canary_content);
    }

    #[cfg(unix)]
    #[test]
    fn test_rejects_symlinked_and_dangling_agentsync_toml() {
        use std::os::unix::fs::symlink;

        let outside = TempDir::new().unwrap();
        let canary = outside.path().join("canary-target.toml");
        let canary_content = "# untouched canary\n";
        fs::write(&canary, canary_content).unwrap();

        let project = TempDir::new().unwrap();
        fs::create_dir_all(project.path().join(".agents")).unwrap();
        fs::write(
            project.path().join(".mcp.json"),
            r#"{"mcpServers":{"demo":{"command":"npx","args":["demo"]}}}"#,
        )
        .unwrap();
        symlink(&canary, project.path().join(".agents/agentsync.toml")).unwrap();

        let plan_err =
            plan_mcp_import(project.path(), None, ConflictPolicy::Keep, false, true).unwrap_err();
        assert!(plan_err.to_string().contains("symlink"), "{plan_err:#}");
        assert_eq!(fs::read_to_string(&canary).unwrap(), canary_content);

        // Also reject dangling symlink where exists() is false but symlink_metadata() succeeds
        fs::remove_file(project.path().join(".agents/agentsync.toml")).unwrap();
        let missing_external = outside.path().join("nonexistent-target.toml");
        symlink(
            &missing_external,
            project.path().join(".agents/agentsync.toml"),
        )
        .unwrap();

        let dangling_err =
            plan_mcp_import(project.path(), None, ConflictPolicy::Keep, false, true).unwrap_err();
        assert!(
            dangling_err.to_string().contains("symlink"),
            "{dangling_err:#}"
        );
        assert!(!missing_external.exists());
    }

    #[cfg(unix)]
    #[test]
    fn test_rejects_symlinked_mcp_json_and_instructions() {
        use std::os::unix::fs::symlink;

        let outside = TempDir::new().unwrap();
        let external_mcp = outside.path().join("external-mcp.json");
        fs::write(
            &external_mcp,
            r#"{"mcpServers":{"leaked":{"command":"secret-cmd"}}}"#,
        )
        .unwrap();
        let external_md = outside.path().join("external-claude.md");
        fs::write(&external_md, "# External secret instructions\n").unwrap();

        let project = TempDir::new().unwrap();
        symlink(&external_mcp, project.path().join(".mcp.json")).unwrap();
        symlink(&external_md, project.path().join("CLAUDE.md")).unwrap();

        assert!(discover_project_mcp_agents(project.path()).is_empty());
        assert!(list_agents_with_config(project.path()).is_empty());

        let resolve_err = resolve_target_agents(project.path(), None).unwrap_err();
        assert!(
            resolve_err.to_string().contains("symlink"),
            "{resolve_err:#}"
        );

        let mcp_err = parse_agent_mcp(project.path(), McpAgent::ClaudeCode).unwrap_err();
        assert!(mcp_err.to_string().contains("symlink"), "{mcp_err:#}");

        let inst_err = parse_instructions(project.path(), "claude").unwrap_err();
        assert!(inst_err.to_string().contains("symlink"), "{inst_err:#}");
    }
}
