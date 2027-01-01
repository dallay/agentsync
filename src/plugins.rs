//! Repository-owned plugin discovery, locking, and materialization.
//!
//! This module intentionally does not invoke vendor CLIs or execute anything from a plugin
//! source.  It only reads manifests, validates content, copies skills, and returns MCP
//! declarations for the existing configuration generator.

use crate::config::McpServerConfig;
use crate::diagnostics::{
    DEFAULT_MAX_CONTENT_SIZE, DEFAULT_MAX_FILE_SIZE, DEFAULT_MAX_FILES,
    DEFAULT_MAX_TRAVERSAL_DEPTH, ScanErrorCode,
};
use crate::fs_confinement::{
    ConfinementError, RelativePathPolicy, canonicalize_within_root,
    ensure_ancestors_not_symlinked_within, ensure_existing_dir_nofollow,
    ensure_regular_file_nofollow, open_relative_file_nofollow, open_root_directory,
    walk_relative_without_symlinks_within,
};
use anyhow::{Context, Result, bail, ensure};
use cap_fs_ext::DirExt;
use cap_std::fs::Dir as CapabilityDir;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::future::Future;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tempfile::{NamedTempFile, TempDir};
use toml_edit::{DocumentMut, Item, Table, value};

const PLUGIN_LOCK_SCHEMA_VERSION: &str = "v1";
const DEFAULT_PLUGIN_LOCKFILE: &str = "plugins.lock.toml";
const MAX_PLUGIN_FILES: usize = 10_000;
const MAX_PLUGIN_ENTRIES: usize = 10_000;
const MAX_PLUGIN_DIRECTORY_DEPTH: usize = 64;
const MAX_PLUGIN_CONTENT_SIZE: u64 = 500 * 1024 * 1024;
const MAX_PLUGIN_LOCKFILE_SIZE: u64 = 10 * 1024 * 1024;
const MAX_PLUGIN_AUDIT_TARGETS: usize = 1_000;

#[derive(Debug, Clone)]
pub(crate) struct PluginAuditFile {
    pub(crate) path: PathBuf,
    pub(crate) size: u64,
    pub(crate) content: Option<Vec<u8>>,
    pub(crate) skip_reason: Option<ScanErrorCode>,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct PluginAuditFiles {
    pub(crate) entries: Vec<PluginAuditFile>,
    pub(crate) files_discovered: usize,
    pub(crate) files_omitted: usize,
    pub(crate) file_limit_error_path: Option<PathBuf>,
}

struct PluginAuditCaptureBudget {
    files_remaining: usize,
    content_bytes_remaining: u64,
    file_limit_error_emitted: bool,
}

impl Default for PluginAuditCaptureBudget {
    fn default() -> Self {
        Self {
            files_remaining: DEFAULT_MAX_FILES,
            content_bytes_remaining: DEFAULT_MAX_CONTENT_SIZE as u64,
            file_limit_error_emitted: false,
        }
    }
}

fn default_plugin_lockfile() -> String {
    DEFAULT_PLUGIN_LOCKFILE.to_string()
}

/// Project-level plugin configuration from `agentsync.toml`.
#[derive(Debug, Clone, Deserialize)]
pub struct PluginsConfig {
    /// Enable repository-owned plugin materialization. Disabled by default for compatibility.
    #[serde(default)]
    pub enabled: bool,
    /// Lockfile path relative to the config file's directory.
    #[serde(default = "default_plugin_lockfile")]
    pub lockfile: String,
    /// Named marketplace sources.
    #[serde(default)]
    pub marketplaces: BTreeMap<String, MarketplaceConfig>,
    /// Explicit approvals for namespaced plugin MCP servers.
    #[serde(default)]
    pub allowed_mcp: Vec<String>,
    /// Skill-only selections keyed by marketplace/plugin. Omission selects the full plugin.
    #[serde(default)]
    pub skill_subsets: BTreeMap<String, Vec<String>>,
    /// Explicitly selected plugins.
    #[serde(default)]
    pub selections: Vec<PluginSelection>,
}

impl Default for PluginsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            lockfile: default_plugin_lockfile(),
            marketplaces: BTreeMap::new(),
            allowed_mcp: Vec::new(),
            skill_subsets: BTreeMap::new(),
            selections: Vec::new(),
        }
    }
}

impl PluginsConfig {
    pub fn validate(&self) -> Result<()> {
        for (key, ids) in &self.skill_subsets {
            ensure!(
                self.selections.iter().any(|s| s.key() == *key),
                "skill subset requires a selected plugin"
            );
            ensure!(
                !ids.is_empty() && ids.iter().collect::<BTreeSet<_>>().len() == ids.len(),
                "expected a non-empty list of unique skill IDs"
            );
            let prefix = format!("plugin/{key}/");
            ensure!(
                !self
                    .allowed_mcp
                    .iter()
                    .any(|name| name.starts_with(&prefix)),
                "skill-only plugins cannot approve MCP servers"
            );
        }
        let mut approvals = BTreeSet::new();
        for approval in &self.allowed_mcp {
            validate_allowed_mcp_name(approval)?;
            ensure!(
                approvals.insert(approval),
                "duplicate plugin MCP approval: {approval}"
            );
        }
        Ok(())
    }
}

/// A marketplace declaration. `reference` is used only by explicit add/update operations;
/// apply reads the immutable revision recorded in the lockfile.
#[derive(Debug, Clone, Deserialize)]
pub struct MarketplaceConfig {
    pub source: String,
    #[serde(default)]
    pub reference: Option<String>,
}

/// A selected plugin in a named marketplace.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct PluginSelection {
    pub marketplace: String,
    pub plugin: String,
}

impl PluginSelection {
    pub fn key(&self) -> String {
        format!("{}/{}", self.marketplace, self.plugin)
    }
}

/// The source kind recorded in a plugin lock entry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LockedSourceKind {
    Local,
    Git,
}

/// An immutable source identity used during apply.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LockedSource {
    pub kind: LockedSourceKind,
    /// Relative local path or Git repository URL.
    pub location: String,
    /// Full Git commit SHA or `local:<tree-sha256>`.
    pub revision: String,
}

/// Public name for the immutable plugin source identity used by the project lockfile.
pub type PluginSource = LockedSource;

/// Provenance recorded for a materialized plugin.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PluginProvenance {
    pub marketplace_manifest: String,
    pub plugin_path: String,
    pub resolved_revision: String,
    pub content_sha256: String,
}

/// A skill selected from a locked plugin.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LockedSkill {
    pub id: String,
    pub path: String,
    pub content_sha256: String,
}

/// A plugin entry in the project lockfile.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LockedPlugin {
    pub marketplace: String,
    pub plugin: String,
    pub version: Option<String>,
    pub source: LockedSource,
    pub content_sha256: String,
    pub skills: Vec<LockedSkill>,
    pub mcp_servers: Vec<String>,
    pub unsupported_components: Vec<String>,
    pub provenance: PluginProvenance,
}

impl LockedPlugin {
    pub fn key(&self) -> String {
        format!("{}/{}", self.marketplace, self.plugin)
    }
}

/// Deterministic project plugin lockfile.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PluginLock {
    pub schema_version: String,
    pub plugins: BTreeMap<String, LockedPlugin>,
}

impl Default for PluginLock {
    fn default() -> Self {
        Self {
            schema_version: PLUGIN_LOCK_SCHEMA_VERSION.to_string(),
            plugins: BTreeMap::new(),
        }
    }
}

impl PluginLock {
    pub fn load(path: &Path) -> Result<Self> {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let file_name = path
            .file_name()
            .ok_or_else(|| anyhow::anyhow!("plugin lockfile has no file name"))?;
        let directory = open_root_directory(parent)
            .context("failed to open trusted plugin lockfile directory")?;
        Self::load_from_directory(&directory, Path::new(file_name))
    }

    fn load_from_directory(directory: &CapabilityDir, relative_path: &Path) -> Result<Self> {
        let bytes = read_plugin_file_from_directory(
            directory,
            relative_path,
            MAX_PLUGIN_LOCKFILE_SIZE,
            None,
        )
        .context("failed to read bounded plugin lockfile")?;
        let content = std::str::from_utf8(&bytes).context("plugin lockfile is not valid UTF-8")?;
        let lock: Self = toml::from_str(content).context("failed to parse plugin lockfile")?;
        lock.validate()?;
        Ok(lock)
    }

    pub fn save_atomic(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let body = toml::to_string_pretty(self).context("failed to serialize plugin lockfile")?;
        let parent = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("plugin lockfile has no parent"))?;
        fs::create_dir_all(parent).with_context(|| {
            format!("failed to create lockfile directory: {}", parent.display())
        })?;
        write_atomic_file(path, body.as_bytes())
            .with_context(|| format!("failed to replace plugin lockfile: {}", path.display()))
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.schema_version == PLUGIN_LOCK_SCHEMA_VERSION,
            "unsupported plugin lock schema: {}",
            self.schema_version
        );
        for (key, plugin) in &self.plugins {
            validate_identifier("marketplace", &plugin.marketplace)?;
            validate_identifier("plugin", &plugin.plugin)?;
            ensure!(
                key == &plugin.key(),
                "plugin lock key does not match plugin identity: {key}"
            );
            validate_source(&plugin.source)?;
            validate_hash("content_sha256", &plugin.content_sha256)?;
            ensure!(
                plugin.provenance.content_sha256 == plugin.content_sha256,
                "plugin provenance hash does not match lock entry: {key}"
            );
            ensure!(
                plugin.provenance.resolved_revision == plugin.source.revision,
                "plugin provenance revision does not match lock entry: {key}"
            );
            let mut skill_ids = BTreeSet::new();
            for skill in &plugin.skills {
                validate_identifier("skill", &skill.id)?;
                ensure!(
                    skill_ids.insert(&skill.id),
                    "duplicate plugin skill: {}",
                    skill.id
                );
                validate_relative_path(&skill.path)?;
                validate_hash("skill content_sha256", &skill.content_sha256)?;
            }
            for server in &plugin.mcp_servers {
                ensure!(
                    !server.is_empty(),
                    "plugin MCP server name must not be empty"
                );
            }
            for component in &plugin.unsupported_components {
                ensure!(
                    !component.is_empty(),
                    "unsupported component name must not be empty"
                );
            }
            ensure!(
                plugin.unsupported_components.is_empty(),
                "plugin {} contains unsupported components: {}",
                key,
                plugin.unsupported_components.join(", ")
            );
            validate_relative_path(&plugin.provenance.marketplace_manifest)?;
            validate_relative_path(&plugin.provenance.plugin_path)?;
        }
        Ok(())
    }
}

/// The result of applying project-owned plugins.
#[derive(Debug, Default)]
pub struct PluginApplyResult {
    pub created: usize,
    pub updated: usize,
    pub skipped: usize,
    pub removed: usize,
    pub errors: usize,
    pub mcp_servers: BTreeMap<String, McpServerConfig>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct PluginStatusReport {
    pub status: String,
    pub skills: usize,
    pub servers: Vec<PluginMcpStatus>,
}

#[derive(Debug, Clone)]
pub(crate) struct PluginAuditSnapshot {
    pub(crate) identity: String,
    pub(crate) root: PathBuf,
    pub(crate) servers: Vec<PluginMcpStatus>,
    pub(crate) files: PluginAuditFiles,
}

#[derive(Debug, Clone)]
pub struct PluginMcpStatus {
    pub name: String,
    pub approval: PluginMcpApproval,
    pub server: McpServerConfig,
}

impl Serialize for PluginMcpStatus {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;

        let command = self.server.command.as_ref().map(|command| {
            crate::secrets::redact_args(std::slice::from_ref(command))
                .into_iter()
                .next()
                .unwrap_or_default()
        });
        let args = crate::secrets::redact_args(&self.server.args);
        let environment = crate::secrets::classify_map_values(&self.server.env);
        let headers = crate::secrets::classify_map_values(&self.server.headers);
        let url = self.server.url.as_deref().map(crate::secrets::redact_url);
        let field_count = 2
            + usize::from(command.is_some())
            + usize::from(!args.is_empty())
            + usize::from(!environment.is_empty())
            + usize::from(url.is_some())
            + usize::from(!headers.is_empty())
            + usize::from(self.server.transport_type.is_some())
            + usize::from(self.server.disabled);
        let mut state = serializer.serialize_struct("PluginMcpStatus", field_count)?;
        state.serialize_field("name", &self.name)?;
        state.serialize_field("approval", &self.approval)?;
        if let Some(command) = command {
            state.serialize_field("command", &command)?;
        }
        if !args.is_empty() {
            state.serialize_field("args", &args)?;
        }
        if !environment.is_empty() {
            state.serialize_field("env", &environment)?;
        }
        if let Some(url) = url {
            state.serialize_field("url", &url)?;
        }
        if !headers.is_empty() {
            state.serialize_field("headers", &headers)?;
        }
        if let Some(transport_type) = &self.server.transport_type {
            state.serialize_field("type", transport_type)?;
        }
        if self.server.disabled {
            state.serialize_field("disabled", &self.server.disabled)?;
        }
        state.end()
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginMcpApproval {
    Allowed,
    Pending,
}

/// Options for plugin apply/status materialization.
#[derive(Debug, Clone, Copy, Default)]
pub struct PluginApplyMode {
    pub dry_run: bool,
    pub offline: bool,
}

type GitSnapshotFetcher = Arc<dyn Fn(&LockedSource) -> Result<TempDir> + Send + Sync>;

enum GitRestoreAction {
    Created,
    Updated,
    Skipped,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum PluginInspectError {
    #[error("plugin snapshot unavailable")]
    MissingSnapshot,
}

/// Repository-owned plugin operations.
#[derive(Clone)]
pub struct PluginManager {
    project_root: PathBuf,
    config_path: PathBuf,
    config: PluginsConfig,
    git_snapshot_fetcher: Option<GitSnapshotFetcher>,
}

impl PluginManager {
    pub fn new(project_root: PathBuf, config_path: PathBuf, config: PluginsConfig) -> Self {
        Self {
            project_root,
            config_path,
            config,
            git_snapshot_fetcher: None,
        }
    }

    /// Inject a Git snapshot fetcher. Used by tests to avoid live GitHub.
    pub fn with_git_snapshot_fetcher<F>(mut self, fetcher: F) -> Self
    where
        F: Fn(&LockedSource) -> Result<TempDir> + Send + Sync + 'static,
    {
        self.git_snapshot_fetcher = Some(Arc::new(fetcher));
        self
    }

    pub fn lock_path(&self) -> Result<PathBuf> {
        validate_relative_path(&self.config.lockfile)?;
        Ok(self
            .config_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(&self.config.lockfile))
    }

    pub fn apply(&self, dry_run: bool) -> Result<PluginApplyResult> {
        self.apply_with(PluginApplyMode {
            dry_run,
            offline: false,
        })
    }

    /// Read plugin state without restoring snapshots or writing files.
    ///
    /// Unlike `status_report`, this method never materializes a local plugin source. Git snapshots
    /// must already exist in the local cache. This is intended for offline inspection.
    pub(crate) fn inspect_status_report_read_only(&self) -> Result<PluginStatusReport> {
        self.inspect_with_lock_read_only().map(|(report, _)| report)
    }

    /// Return the exact pins checked against local snapshots without reading the lock twice.
    pub(crate) fn inspect_with_lock_read_only(&self) -> Result<(PluginStatusReport, PluginLock)> {
        self.config.validate()?;
        let mut report = PluginStatusReport {
            status: "ok".to_string(),
            ..PluginStatusReport::default()
        };
        if !self.config.enabled || self.config.selections.is_empty() {
            ensure!(
                self.config.allowed_mcp.is_empty(),
                "plugin MCP approvals are stale: no selected plugin can provide {}",
                self.config.allowed_mcp.join(", ")
            );
            return Ok((report, PluginLock::default()));
        }
        ensure!(
            self.config.selections.len() <= MAX_PLUGIN_AUDIT_TARGETS,
            "plugin status inventory exceeds {MAX_PLUGIN_AUDIT_TARGETS} targets"
        );
        let lock_path = self
            .lock_path()
            .context("failed to resolve plugin lockfile path")?;
        let lock = PluginLock::load(&lock_path)?;
        let selections = selected_lock_entries(&self.config, &lock)?;
        validate_allowed_mcp_against_lock(&self.config.allowed_mcp, &selections)?;
        let allowed = self.config.allowed_mcp.iter().collect::<BTreeSet<_>>();
        for locked in selections.values() {
            let root = match locked.source.kind {
                LockedSourceKind::Local => {
                    let config_dir = self.config_path.parent().unwrap_or_else(|| Path::new("."));
                    resolve_trusted_local_source_dir(
                        &self.project_root,
                        config_dir,
                        &locked.source.location,
                    )?
                }
                LockedSourceKind::Git => self.git_source_cache_path(&locked.source)?,
            };
            let metadata = fs::symlink_metadata(&root)
                .map_err(|error| {
                    let missing = error.kind() == std::io::ErrorKind::NotFound;
                    let error = anyhow::Error::new(error);
                    if missing {
                        error.context(PluginInspectError::MissingSnapshot)
                    } else {
                        error
                    }
                })
                .with_context(|| {
                    format!(
                        "failed to read plugin snapshot metadata: {}",
                        root.display()
                    )
                })?;
            if locked.source.kind == LockedSourceKind::Git {
                ensure_git_snapshot_dir(&root)?;
            }
            ensure!(
                metadata.is_dir() && !metadata.file_type().is_symlink(),
                "plugin snapshot is not a trusted directory"
            );
            let source_hash = hash_tree(&root)?;
            if locked.source.kind == LockedSourceKind::Local {
                ensure!(
                    format!("local:{source_hash}") == locked.source.revision,
                    "local plugin source does not match its lock revision"
                );
            }
            let discovered = discover_plugin(&root, &locked.marketplace, &locked.plugin)?;
            ensure_snapshot_discovery_matches_lock(&discovered, locked)?;
            if let Some(ids) = self.config.skill_subsets.get(&locked.key()) {
                report.skills += ids.len();
                continue;
            }
            report.skills += discovered.skills.len();
            for (name, server) in
                discovered.namespaced_mcp_servers(&locked.marketplace, &locked.plugin)?
            {
                report.servers.push(PluginMcpStatus {
                    approval: if allowed.contains(&name) {
                        PluginMcpApproval::Allowed
                    } else {
                        PluginMcpApproval::Pending
                    },
                    name,
                    server,
                });
            }
        }
        report
            .servers
            .sort_by(|left, right| left.name.cmp(&right.name));
        Ok((report, lock))
    }

    /// Return already-present, lock-verified plugin roots for offline auditing.
    pub(crate) fn inspect_audit_snapshots_read_only(
        &self,
        selection: Option<&str>,
    ) -> Result<Vec<PluginAuditSnapshot>> {
        self.config.validate()?;
        if !self.config.enabled || self.config.selections.is_empty() {
            ensure!(
                selection.is_none() && self.config.allowed_mcp.is_empty(),
                "requested plugin is not selected or has no verifiable lock state"
            );
            return Ok(Vec::new());
        }
        ensure!(
            self.config.selections.len() <= MAX_PLUGIN_AUDIT_TARGETS,
            "plugin audit inventory exceeds {MAX_PLUGIN_AUDIT_TARGETS} targets"
        );

        ensure_regular_file_without_symlink(&self.config_path)?;
        let config_dir = self.config_path.parent().unwrap_or_else(|| Path::new("."));
        let config_metadata = fs::symlink_metadata(config_dir)?;
        ensure!(
            config_metadata.is_dir() && !config_metadata.file_type().is_symlink(),
            "plugin configuration directory is not trusted"
        );
        self.lock_path()?;
        let config_directory = open_root_directory(config_dir)
            .context("failed to open trusted plugin configuration directory")?;
        let lock =
            PluginLock::load_from_directory(&config_directory, Path::new(&self.config.lockfile))?;
        let selected = selected_lock_entries(&self.config, &lock)?;
        validate_allowed_mcp_against_lock(&self.config.allowed_mcp, &selected)?;

        let selected = if let Some(selection) = selection {
            let (marketplace, plugin) = selection
                .split_once('/')
                .ok_or_else(|| anyhow::anyhow!("plugin selector must be namespaced"))?;
            ensure!(
                !plugin.contains('/') && !marketplace.is_empty() && !plugin.is_empty(),
                "plugin selector must be namespaced"
            );
            validate_identifier("marketplace", marketplace)?;
            validate_identifier("plugin", plugin)?;
            let key = format!("{marketplace}/{plugin}");
            let locked = selected
                .get(&key)
                .ok_or_else(|| anyhow::anyhow!("requested plugin is not selected"))?;
            BTreeMap::from([(key, locked)])
        } else {
            selected
                .iter()
                .map(|(key, locked)| (key.clone(), locked))
                .collect()
        };

        let allowed = self.config.allowed_mcp.iter().collect::<BTreeSet<_>>();
        let mut audit_capture_budget = PluginAuditCaptureBudget::default();
        let mut snapshots = Vec::new();
        for (key, locked) in selected {
            let source_root = match locked.source.kind {
                LockedSourceKind::Local => {
                    let config_dir = self.config_path.parent().unwrap_or_else(|| Path::new("."));
                    resolve_trusted_local_source_dir(
                        &self.project_root,
                        config_dir,
                        &locked.source.location,
                    )?
                }
                LockedSourceKind::Git => self.git_source_cache_path(&locked.source)?,
            };
            let metadata = fs::symlink_metadata(&source_root)?;
            ensure!(
                !metadata.file_type().is_symlink() && metadata.is_dir(),
                "plugin snapshot is not a trusted directory"
            );
            if locked.source.kind == LockedSourceKind::Git {
                ensure_git_snapshot_dir(&source_root)?;
            }
            let source_directory = open_root_directory(&source_root)
                .context("failed to open plugin source for audit snapshot")?;
            let plugin_prefix = Path::new(&locked.provenance.plugin_path);
            let (source_hash, plugin_hash, files) = hash_tree_directory_with_capture(
                &source_directory,
                Some(plugin_prefix),
                Some(&mut audit_capture_budget),
            )?;
            if locked.source.kind == LockedSourceKind::Local {
                let revision = format!("local:{source_hash}");
                ensure!(
                    revision == locked.source.revision,
                    "local plugin source does not match its lock revision"
                );
            }

            let discovered = discover_plugin(&source_root, &locked.marketplace, &locked.plugin)?;
            ensure_snapshot_discovery_matches_lock(&discovered, locked)?;
            ensure!(
                plugin_hash.as_deref() == Some(locked.content_sha256.as_str()),
                "plugin audit content does not match its locked hash"
            );
            ensure!(
                hash_tree(&source_root)? == source_hash,
                "plugin source changed while preparing its audit snapshot"
            );
            let plugin_root = source_root.join(&discovered.plugin_path);
            let plugin_metadata = fs::symlink_metadata(&plugin_root)?;
            ensure!(
                !plugin_metadata.file_type().is_symlink() && plugin_metadata.is_dir(),
                "plugin root is not a trusted directory"
            );

            let servers = discovered
                .namespaced_mcp_servers(&locked.marketplace, &locked.plugin)?
                .into_iter()
                .map(|(name, server)| PluginMcpStatus {
                    approval: if allowed.contains(&name) {
                        PluginMcpApproval::Allowed
                    } else {
                        PluginMcpApproval::Pending
                    },
                    name,
                    server,
                })
                .collect();
            snapshots.push(PluginAuditSnapshot {
                identity: format!("plugin/{key}"),
                root: plugin_root,
                servers,
                files,
            });
        }
        Ok(snapshots)
    }

    pub fn status_report(&self) -> Result<PluginStatusReport> {
        self.config.validate()?;
        let mut report = PluginStatusReport {
            status: "ok".to_string(),
            ..PluginStatusReport::default()
        };
        if !self.config.enabled || self.config.selections.is_empty() {
            ensure!(
                self.config.allowed_mcp.is_empty(),
                "plugin MCP approvals are stale: no selected plugin can provide {}",
                self.config.allowed_mcp.join(", ")
            );
            return Ok(report);
        }
        let lock = PluginLock::load(&self.lock_path()?)?;
        let selections = selected_lock_entries(&self.config, &lock)?;
        validate_allowed_mcp_against_lock(&self.config.allowed_mcp, &selections)?;
        let allowed = self.config.allowed_mcp.iter().collect::<BTreeSet<_>>();
        for locked in selections.values() {
            let root = match locked.source.kind {
                LockedSourceKind::Local => self.materialize_source(&locked.source)?.root,
                LockedSourceKind::Git => {
                    let root = self.git_source_cache_path(&locked.source)?;
                    ensure_git_snapshot_dir(&root)?;
                    root
                }
            };
            let discovered = discover_plugin(&root, &locked.marketplace, &locked.plugin)?;
            ensure_snapshot_discovery_matches_lock(&discovered, locked)?;
            if let Some(ids) = self.config.skill_subsets.get(&locked.key()) {
                report.skills += ids.len();
                continue;
            }
            report.skills += discovered.skills.len();
            for (name, server) in
                discovered.namespaced_mcp_servers(&locked.marketplace, &locked.plugin)?
            {
                report.servers.push(PluginMcpStatus {
                    approval: if allowed.contains(&name) {
                        PluginMcpApproval::Allowed
                    } else {
                        PluginMcpApproval::Pending
                    },
                    name,
                    server,
                });
            }
        }
        Ok(report)
    }

    pub fn apply_with(&self, mode: PluginApplyMode) -> Result<PluginApplyResult> {
        self.config.validate()?;
        if !self.config.enabled {
            return Ok(PluginApplyResult::default());
        }
        if self.config.selections.is_empty() {
            ensure!(
                self.config.allowed_mcp.is_empty(),
                "plugin MCP approvals are stale: no selected plugin can provide {}",
                self.config.allowed_mcp.join(", ")
            );
            return Ok(PluginApplyResult::default());
        }

        let lock_path = self.lock_path()?;
        let lock = PluginLock::load(&lock_path).with_context(|| {
            format!(
                "plugin selections require an immutable lockfile; run `agentsync plugin add` or `agentsync plugin update` first ({})",
                lock_path.display()
            )
        })?;
        self.apply_locked(mode, &lock, &self.project_root)
    }

    /// Keep source resolution on the original project and direct all output to private staging.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn stage_frozen(
        &self,
        lock: &PluginLock,
        stage: &Path,
    ) -> Result<PluginApplyResult> {
        self.apply_locked(
            PluginApplyMode {
                offline: true,
                dry_run: false,
            },
            lock,
            stage,
        )
    }

    fn apply_locked(
        &self,
        mode: PluginApplyMode,
        lock: &PluginLock,
        output_root: &Path,
    ) -> Result<PluginApplyResult> {
        let selected = selected_lock_entries(&self.config, lock)?;
        validate_allowed_mcp_against_lock(&self.config.allowed_mcp, &selected)?;
        let allowed_mcp = self.config.allowed_mcp.iter().collect::<BTreeSet<_>>();
        let mut result = PluginApplyResult::default();
        let mut pending_skills = Vec::new();

        for (key, locked) in selected {
            ensure!(
                locked.unsupported_components.is_empty(),
                "plugin {key} contains unsupported components: {}",
                locked.unsupported_components.join(", ")
            );
            self.restore_missing_git_snapshot(locked, mode)?;
            let source = self.materialize_source(&locked.source)?;
            let discovered = discover_plugin(source.root(), &locked.marketplace, &locked.plugin)?;
            ensure!(
                discovered.content_sha256 == locked.content_sha256,
                "plugin content drift detected for {key}: expected {}, got {}",
                locked.content_sha256,
                discovered.content_sha256
            );
            ensure!(
                discovered.unsupported_components.is_empty(),
                "plugin {key} contains unsupported components: {}",
                discovered.unsupported_components.join(", ")
            );
            let discovered_skill_ids: BTreeSet<_> = discovered
                .skills
                .iter()
                .map(|skill| skill.id.as_str())
                .collect();
            let locked_skill_ids: BTreeSet<_> = locked
                .skills
                .iter()
                .map(|skill| skill.id.as_str())
                .collect();
            ensure!(
                discovered_skill_ids == locked_skill_ids,
                "plugin skill set drift detected for {key}"
            );
            let plugin_mcp =
                discovered.namespaced_mcp_servers(&locked.marketplace, &locked.plugin)?;
            let discovered_mcp_names: Vec<_> = discovered.mcp_servers.keys().cloned().collect();
            ensure!(
                discovered_mcp_names == locked.mcp_servers,
                "plugin MCP declaration drift detected for {key}"
            );
            for (name, server) in plugin_mcp {
                if !self.config.skill_subsets.contains_key(&key)
                    && allowed_mcp.contains(&name)
                    && result.mcp_servers.insert(name.clone(), server).is_some()
                {
                    bail!("duplicate plugin MCP server: {name}");
                }
            }

            let subset = self.config.skill_subsets.get(&key);
            for skill in &discovered.skills {
                if subset.is_some_and(|ids| !ids.contains(&skill.id)) {
                    continue;
                }
                let locked_skill = locked
                    .skills
                    .iter()
                    .find(|candidate| candidate.id == skill.id)
                    .with_context(|| {
                        format!("skill missing from plugin lock: {key}/{}", skill.id)
                    })?;
                ensure!(
                    locked_skill.content_sha256 == skill.content_sha256,
                    "skill content drift detected for {key}/{}",
                    skill.id
                );
                validate_skill_for_materialization(output_root, locked, skill)?;
                if mode.dry_run {
                    result.updated += 1;
                } else {
                    pending_skills.push((locked.clone(), skill.clone()));
                }
            }
            if mode.dry_run && discovered.skills.is_empty() {
                result.skipped += 1;
            }
        }

        if mode.dry_run {
            return Ok(result);
        }

        let skills = pending_skills
            .iter()
            .map(|(_, skill)| skill.clone())
            .collect::<Vec<_>>();
        let transaction = ApplyTransaction::begin(output_root, &skills)?;
        for (locked, skill) in pending_skills {
            if let Err(error) = materialize_skill(output_root, &locked, &skill, &mut result) {
                let rollback = transaction.rollback();
                return match rollback {
                    Ok(()) => Err(error),
                    Err(rollback_error) => Err(anyhow::anyhow!(
                        "plugin apply failed: {error}; rollback failed: {rollback_error}"
                    )),
                };
            }
        }

        Ok(result)
    }

    fn restore_missing_git_snapshot(
        &self,
        locked: &LockedPlugin,
        mode: PluginApplyMode,
    ) -> Result<()> {
        if locked.source.kind != LockedSourceKind::Git {
            return Ok(());
        }
        let snapshot = self.git_source_cache_path(&locked.source)?;
        if fs::symlink_metadata(&snapshot).is_ok() {
            return Ok(());
        }
        if mode.dry_run || mode.offline {
            ensure_git_snapshot_dir(&snapshot)?;
            return Ok(());
        }
        let manager = self.clone();
        let locked = locked.clone();
        run_async(move || async move { manager.restore_git_plugin(&locked).await })?;
        Ok(())
    }

    /// Resolve and lock a selected plugin from the configured marketplace.
    pub fn add(&self, selection: &PluginSelection) -> Result<PluginApplyResult> {
        let manager = self.clone();
        let selection = selection.clone();
        run_async(move || async move { manager.add_async(&selection).await })
    }

    pub fn update(&self, selection: &PluginSelection) -> Result<PluginApplyResult> {
        let manager = self.clone();
        let selection = selection.clone();
        run_async(move || async move { manager.update_async(&selection).await })
    }

    pub async fn add_async(&self, selection: &PluginSelection) -> Result<PluginApplyResult> {
        self.lock_selection(selection).await
    }

    pub async fn update_async(&self, selection: &PluginSelection) -> Result<PluginApplyResult> {
        self.lock_selection(selection).await
    }

    pub fn restore(&self, selection: Option<&PluginSelection>) -> Result<PluginApplyResult> {
        let manager = self.clone();
        let selection = selection.cloned();
        run_async(move || async move { manager.restore_async(selection.as_ref()).await })
    }

    pub async fn restore_async(
        &self,
        selection: Option<&PluginSelection>,
    ) -> Result<PluginApplyResult> {
        ensure!(
            self.config.enabled,
            "plugin materialization is disabled; set [plugins].enabled = true first"
        );
        let selections = match selection {
            Some(selection) => {
                ensure!(
                    self.config.selections.contains(selection),
                    "plugin is not selected: {}",
                    selection.key()
                );
                vec![selection.clone()]
            }
            None => self.config.selections.clone(),
        };
        let lock = PluginLock::load(&self.lock_path()?)?;
        let mut result = PluginApplyResult::default();
        for selection in selections {
            let locked = lock.plugins.get(&selection.key()).with_context(|| {
                format!(
                    "plugin selection is missing from lockfile: {}",
                    selection.key()
                )
            })?;
            match locked.source.kind {
                LockedSourceKind::Local => {
                    result.skipped += 1;
                }
                LockedSourceKind::Git => match self.restore_git_plugin(locked).await? {
                    GitRestoreAction::Created => result.created += 1,
                    GitRestoreAction::Updated => result.updated += 1,
                    GitRestoreAction::Skipped => result.skipped += 1,
                },
            }
        }
        Ok(result)
    }

    async fn restore_git_plugin(&self, locked: &LockedPlugin) -> Result<GitRestoreAction> {
        let destination = self.git_source_cache_path(&locked.source)?;
        let existed = tokio::fs::symlink_metadata(&destination).await.is_ok();
        if existed {
            ensure_git_snapshot_dir(&destination)?;
            if snapshot_matches_lock(&destination, locked)? {
                return Ok(GitRestoreAction::Skipped);
            }
        }
        let fetched = self.fetch_locked_git_snapshot(&locked.source).await?;
        verify_snapshot_against_lock(fetched.root(), locked)?;
        replace_git_snapshot(&destination, fetched.root())?;
        if existed {
            Ok(GitRestoreAction::Updated)
        } else {
            Ok(GitRestoreAction::Created)
        }
    }

    async fn fetch_locked_git_snapshot(
        &self,
        source: &LockedSource,
    ) -> Result<ResolvedMarketplaceSource> {
        if let Some(fetcher) = &self.git_snapshot_fetcher {
            let temp = fetcher(source)?;
            return Ok(ResolvedMarketplaceSource {
                root: temp.path().to_path_buf(),
                locked_source: source.clone(),
                temp: Some(temp),
            });
        }
        ensure!(
            source.revision.len() == 40
                && source.revision.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "locked Git revision must be a full commit SHA: {}",
            source.revision
        );
        let archive = github_archive_url(&source.location, &source.revision)?;
        let github_token = std::env::var("GITHUB_TOKEN").ok();
        let temp = crate::skills::install::fetch_and_unpack_to_tempdir_with_bearer(
            &archive,
            github_token.as_deref(),
        )
        .await
        .context("failed to fetch locked plugin marketplace archive")?;
        Ok(ResolvedMarketplaceSource {
            root: temp.path().to_path_buf(),
            locked_source: source.clone(),
            temp: Some(temp),
        })
    }

    pub fn load_lock(&self) -> Result<PluginLock> {
        PluginLock::load(&self.lock_path()?)
    }

    pub fn remove(&self, selection: &PluginSelection, dry_run: bool) -> Result<PluginApplyResult> {
        let lock_path = self.lock_path()?;
        let original_lock = PluginLock::load(&lock_path)?;
        let key = selection.key();
        let locked = original_lock
            .plugins
            .get(&key)
            .cloned()
            .with_context(|| format!("plugin is not locked: {key}"))?;
        let mut result = PluginApplyResult::default();
        if dry_run {
            result.removed = self
                .config
                .skill_subsets
                .get(&key)
                .map_or(locked.skills.len(), Vec::len);
            return Ok(result);
        }

        let target_root = self.project_root.join(".agents/skills");
        let registry_path = target_root.join("registry.json");
        let registry = crate::skills::registry::read_registry(&registry_path).ok();
        let mut targets = Vec::new();
        let mut registry_ids = Vec::new();
        let owner = crate::skills::registry::PluginOwner {
            marketplace: selection.marketplace.clone(),
            plugin: selection.plugin.clone(),
            revision: locked.source.revision.clone(),
        };
        for skill in &locked.skills {
            let target = target_root.join(&skill.id);
            let metadata = fs::symlink_metadata(&target).ok();
            let entry = registry
                .as_ref()
                .and_then(|registry| registry.skills.as_ref())
                .and_then(|skills| skills.get(&skill.id));
            let owners = entry.map(entry_plugin_owners).unwrap_or_default();
            let owned = owners.contains(&owner);
            if !owned
                && self
                    .config
                    .skill_subsets
                    .get(&key)
                    .is_some_and(|ids| !ids.contains(&skill.id))
            {
                continue;
            }
            if let Some(metadata) = metadata {
                ensure!(
                    owned,
                    "refusing to remove unmanaged skill: {}",
                    target.display()
                );
                if owners.len() == 1 {
                    ensure!(
                        !metadata.file_type().is_symlink() && metadata.is_dir(),
                        "refusing to remove unsafe skill destination: {}",
                        target.display()
                    );
                    targets.push((skill.id.clone(), target));
                }
            }
            if owned {
                registry_ids.push(skill.id.clone());
            }
        }

        let original_config = fs::read(&self.config_path).with_context(|| {
            format!(
                "failed to read config before removing plugin: {}",
                self.config_path.display()
            )
        })?;
        let original_registry = if registry_path.is_file() {
            Some(fs::read(&registry_path).with_context(|| {
                format!("failed to read skill registry: {}", registry_path.display())
            })?)
        } else {
            None
        };
        let backup = if targets.is_empty() {
            None
        } else {
            fs::create_dir_all(&target_root).with_context(|| {
                format!("failed to create skill root: {}", target_root.display())
            })?;
            Some(TempDir::new_in(&target_root).with_context(|| {
                format!(
                    "failed to create temporary plugin removal directory in {}",
                    target_root.display()
                )
            })?)
        };
        let mut backups = Vec::new();
        let operation = (|| -> Result<()> {
            if let Some(backup) = &backup {
                for (id, target) in &targets {
                    let backup_path = backup.path().join(id);
                    fs::rename(target, &backup_path).with_context(|| {
                        format!(
                            "failed to stage plugin-owned skill removal: {}",
                            target.display()
                        )
                    })?;
                    backups.push((target.clone(), backup_path));
                }
            }
            let registry_ids = registry_ids.iter().map(String::as_str).collect::<Vec<_>>();
            remove_plugin_owner_entries_atomic(&registry_path, &registry_ids, &owner)?;
            remove_selection_from_config(&self.config_path, selection)?;
            let mut lock = original_lock.clone();
            lock.plugins.remove(&key);
            lock.save_atomic(&lock_path)?;
            Ok(())
        })();
        if let Err(error) = operation {
            let rollback = (|| -> Result<()> {
                for (target, backup_path) in backups.iter().rev() {
                    if target.exists() {
                        remove_path_safely(target)?;
                    }
                    fs::rename(backup_path, target).with_context(|| {
                        format!("failed to restore plugin-owned skill: {}", target.display())
                    })?;
                }
                if let Some(original_registry) = &original_registry {
                    write_atomic_file(&registry_path, original_registry)?;
                } else if registry_path.exists() {
                    fs::remove_file(&registry_path)?;
                }
                write_atomic_file(&self.config_path, &original_config)?;
                original_lock.save_atomic(&lock_path)?;
                Ok(())
            })();
            if let Err(rollback_error) = rollback {
                return Err(anyhow::anyhow!(
                    "plugin removal failed: {error}; rollback failed: {rollback_error}"
                ));
            }
            return Err(error);
        }
        result.removed = targets.len();
        Ok(result)
    }

    async fn lock_selection(&self, selection: &PluginSelection) -> Result<PluginApplyResult> {
        self.config.validate()?;
        validate_selection(selection)?;
        ensure!(
            self.config.enabled,
            "plugin materialization is disabled; set [plugins].enabled = true first"
        );
        let marketplace = self
            .config
            .marketplaces
            .get(&selection.marketplace)
            .with_context(|| format!("unknown plugin marketplace: {}", selection.marketplace))?;
        let source = resolve_marketplace_source_async(
            &self.project_root,
            &self.config_path,
            marketplace,
            true,
        )
        .await?;
        let discovered = discover_plugin(source.root(), &selection.marketplace, &selection.plugin)?;
        ensure!(
            discovered.unsupported_components.is_empty(),
            "plugin {} contains unsupported components: {}",
            selection.key(),
            discovered.unsupported_components.join(", ")
        );
        let locked =
            discovered.to_locked_plugin(&selection.marketplace, &selection.plugin, &source)?;
        self.cache_marketplace_source(&source)?;
        let lock_path = self.lock_path()?;
        let previous_lock = if lock_path.exists() {
            Some(PluginLock::load(&lock_path)?)
        } else {
            None
        };
        let original_config = if self.config.selections.contains(selection) {
            None
        } else {
            Some(tokio::fs::read(&self.config_path).await.with_context(|| {
                format!(
                    "failed to read config before adding plugin selection: {}",
                    self.config_path.display()
                )
            })?)
        };
        let mut lock = previous_lock.clone().unwrap_or_default();
        lock.plugins.insert(locked.key(), locked);
        lock.save_atomic(&lock_path)?;
        if original_config.is_some()
            && let Err(error) = add_selection_to_config(&self.config_path, selection)
        {
            rollback_plugin_lock(&lock_path, previous_lock.as_ref())?;
            return Err(error);
        }
        let mut apply_config = self.config.clone();
        if !apply_config.selections.contains(selection) {
            apply_config.selections.push(selection.clone());
        }
        let apply_manager = Self::new(
            self.project_root.clone(),
            self.config_path.clone(),
            apply_config,
        );
        match apply_manager.apply(false) {
            Ok(result) => Ok(result),
            Err(error) => {
                rollback_plugin_lock(&lock_path, previous_lock.as_ref())?;
                if let Some(original) = original_config {
                    write_atomic_file(&self.config_path, &original).with_context(|| {
                        format!(
                            "failed to roll back plugin selection config: {}",
                            self.config_path.display()
                        )
                    })?;
                }
                Err(error)
            }
        }
    }

    fn git_source_cache_path(&self, source: &LockedSource) -> Result<PathBuf> {
        ensure!(
            source.kind == LockedSourceKind::Git,
            "Git source cache requested for a non-Git plugin source"
        );
        let mut hasher = Sha256::new();
        hasher.update(source.location.as_bytes());
        let repository_digest = format_digest(hasher.finalize());
        let parent = self.config_path.parent().unwrap_or_else(|| Path::new("."));
        Ok(parent.join(".agentsync-plugin-sources").join(format!(
            "{}-{}",
            &repository_digest[..16],
            source.revision
        )))
    }

    fn cache_marketplace_source(&self, source: &ResolvedMarketplaceSource) -> Result<()> {
        if source.locked_source.kind != LockedSourceKind::Git {
            return Ok(());
        }
        let destination = self.git_source_cache_path(&source.locked_source)?;
        if fs::symlink_metadata(&destination).is_ok() {
            ensure_git_snapshot_dir(&destination)?;
            return Ok(());
        }
        let parent = destination
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Git plugin source cache has no parent"))?;
        ensure_git_cache_ancestors_not_symlinked(&destination)?;
        fs::create_dir_all(parent).with_context(|| {
            format!(
                "failed to create Git plugin source cache directory: {}",
                parent.display()
            )
        })?;
        revalidate_git_cache_parent(parent)?;
        let staging = TempDir::new_in(parent).with_context(|| {
            format!(
                "failed to create temporary Git plugin source cache in {}",
                parent.display()
            )
        })?;
        let staged = staging.path().join("source");
        copy_directory_without_symlinks(source.root(), &staged)?;
        revalidate_git_cache_parent(parent)?;
        fs::rename(&staged, &destination).with_context(|| {
            format!(
                "failed to materialize Git plugin source snapshot: {}",
                destination.display()
            )
        })?;
        Ok(())
    }

    fn materialize_source(&self, source: &LockedSource) -> Result<ResolvedSource> {
        match source.kind {
            LockedSourceKind::Local => {
                let config_dir = self.config_path.parent().unwrap_or_else(|| Path::new("."));
                let root = resolve_trusted_local_source_dir(
                    &self.project_root,
                    config_dir,
                    &source.location,
                )?;
                let actual = format!("local:{}", hash_tree(&root)?);
                ensure!(
                    actual == source.revision,
                    "local plugin source drift detected: {}",
                    root.display()
                );
                Ok(ResolvedSource { root })
            }
            LockedSourceKind::Git => {
                let root = self.git_source_cache_path(source)?;
                ensure_git_snapshot_dir(&root)?;
                Ok(ResolvedSource { root })
            }
        }
    }
}

fn ensure_git_snapshot_dir(root: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(root).with_context(|| {
        format!(
            "offline Git plugin source snapshot is unavailable: {} (run `agentsync plugin restore` first)",
            root.display()
        )
    })?;
    ensure!(
        !metadata.file_type().is_symlink(),
        "refusing to use symlinked Git plugin source snapshot: {}",
        root.display()
    );
    ensure!(
        metadata.is_dir(),
        "offline Git plugin source snapshot is unavailable: {} (run `agentsync plugin restore` first)",
        root.display()
    );
    ensure_git_cache_ancestors_not_symlinked(root)?;
    Ok(())
}

fn git_cache_boundary(destination: &Path) -> Result<PathBuf> {
    destination
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| anyhow::anyhow!("Git plugin source cache is missing a config boundary"))
}

/// Rejects symlinks on the snapshot, `.agentsync-plugin-sources`, and the config
/// directory that owns the cache. Does not walk to `/` because macOS `/var` is a symlink.
fn ensure_git_cache_ancestors_not_symlinked(destination: &Path) -> Result<()> {
    let boundary = git_cache_boundary(destination)?;
    ensure_ancestors_not_symlinked_within(destination, &boundary).map_err(|err| match err {
        ConfinementError::SymlinkEncountered(path) => {
            anyhow::anyhow!(
                "refusing to use symlinked Git plugin source path: {}",
                path.display()
            )
        }
        ConfinementError::EscapedRoot(_) => {
            anyhow::anyhow!("Git plugin source cache escaped its config boundary")
        }
        other => anyhow::Error::new(other),
    })
}

fn revalidate_git_cache_parent(parent: &Path) -> Result<()> {
    ensure_existing_dir_nofollow(parent).map_err(|err| match err {
        ConfinementError::MetadataFailed { path, source } => {
            anyhow::Error::new(source).context(format!(
                "Git plugin source cache parent is unavailable: {}",
                path.display()
            ))
        }
        ConfinementError::SymlinkEncountered(path) => anyhow::anyhow!(
            "refusing to use symlinked Git plugin source path: {}",
            path.display()
        ),
        ConfinementError::NotADirectory(path) => anyhow::anyhow!(
            "Git plugin source cache parent is not a directory: {}",
            path.display()
        ),
        other => anyhow::Error::new(other),
    })
}

fn ensure_snapshot_discovery_matches_lock(
    discovered: &DiscoveredPlugin,
    locked: &LockedPlugin,
) -> Result<()> {
    ensure!(
        discovered.plugin_path == locked.provenance.plugin_path,
        "plugin provenance path drift detected for {}",
        locked.key()
    );
    ensure!(
        discovered.marketplace_manifest == locked.provenance.marketplace_manifest,
        "marketplace manifest provenance drift detected for {}",
        locked.key()
    );
    ensure!(
        discovered.content_sha256 == locked.content_sha256,
        "plugin content drift detected for {}: expected {}, got {}",
        locked.key(),
        locked.content_sha256,
        discovered.content_sha256
    );
    ensure!(
        discovered.unsupported_components.is_empty(),
        "plugin {} contains unsupported components: {}",
        locked.key(),
        discovered.unsupported_components.join(", ")
    );
    ensure!(
        discovered.mcp_servers.keys().cloned().collect::<Vec<_>>() == locked.mcp_servers,
        "plugin MCP declaration drift detected for {}",
        locked.key()
    );
    let discovered_skill_ids = discovered
        .skills
        .iter()
        .map(|skill| skill.id.as_str())
        .collect::<BTreeSet<_>>();
    let locked_skill_ids = locked
        .skills
        .iter()
        .map(|skill| skill.id.as_str())
        .collect::<BTreeSet<_>>();
    ensure!(
        discovered_skill_ids == locked_skill_ids,
        "plugin skill set drift detected for {}",
        locked.key()
    );
    for skill in &discovered.skills {
        let locked_skill = locked
            .skills
            .iter()
            .find(|candidate| candidate.id == skill.id)
            .with_context(|| {
                format!(
                    "skill missing from plugin lock: {}/{}",
                    locked.key(),
                    skill.id
                )
            })?;
        ensure!(
            locked_skill.content_sha256 == skill.content_sha256,
            "skill content drift detected for {}/{}",
            locked.key(),
            skill.id
        );
    }
    Ok(())
}

fn snapshot_matches_lock(root: &Path, locked: &LockedPlugin) -> Result<bool> {
    match verify_snapshot_against_lock(root, locked) {
        Ok(()) => Ok(true),
        Err(_) => Ok(false),
    }
}

fn verify_snapshot_against_lock(root: &Path, locked: &LockedPlugin) -> Result<()> {
    let discovered = discover_plugin(root, &locked.marketplace, &locked.plugin)?;
    ensure!(
        discovered.unsupported_components.is_empty(),
        "plugin {} contains unsupported components: {}",
        locked.key(),
        discovered.unsupported_components.join(", ")
    );
    ensure!(
        discovered.content_sha256 == locked.content_sha256,
        "plugin content drift detected for {}: expected {}, got {}",
        locked.key(),
        locked.content_sha256,
        discovered.content_sha256
    );
    let discovered_skill_ids: BTreeSet<_> = discovered
        .skills
        .iter()
        .map(|skill| skill.id.as_str())
        .collect();
    let locked_skill_ids: BTreeSet<_> = locked
        .skills
        .iter()
        .map(|skill| skill.id.as_str())
        .collect();
    ensure!(
        discovered_skill_ids == locked_skill_ids,
        "plugin skill set drift detected for {}",
        locked.key()
    );
    for skill in &discovered.skills {
        let locked_skill = locked
            .skills
            .iter()
            .find(|candidate| candidate.id == skill.id)
            .with_context(|| {
                format!(
                    "skill missing from plugin lock: {}/{}",
                    locked.key(),
                    skill.id
                )
            })?;
        ensure!(
            locked_skill.content_sha256 == skill.content_sha256,
            "skill content drift detected for {}/{}",
            locked.key(),
            skill.id
        );
    }
    let discovered_mcp_names: Vec<_> = discovered.mcp_servers.keys().cloned().collect();
    ensure!(
        discovered_mcp_names == locked.mcp_servers,
        "plugin MCP declaration drift detected for {}",
        locked.key()
    );
    Ok(())
}

fn replace_git_snapshot(destination: &Path, verified_root: &Path) -> Result<()> {
    let parent = destination
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Git plugin source cache has no parent"))?;
    ensure_git_cache_ancestors_not_symlinked(destination)?;
    fs::create_dir_all(parent).with_context(|| {
        format!(
            "failed to create Git plugin source cache directory: {}",
            parent.display()
        )
    })?;
    revalidate_git_cache_parent(parent)?;
    let staging = TempDir::new_in(parent).with_context(|| {
        format!(
            "failed to create temporary Git plugin source cache in {}",
            parent.display()
        )
    })?;
    let staged = staging.path().join("source");
    copy_directory_without_symlinks(verified_root, &staged)?;
    if fs::symlink_metadata(destination).is_ok() {
        revalidate_git_cache_parent(parent)?;
        ensure_git_snapshot_dir(destination)?;
        fs::remove_dir_all(destination).with_context(|| {
            format!(
                "failed to replace Git plugin source snapshot: {}",
                destination.display()
            )
        })?;
    }
    revalidate_git_cache_parent(parent)?;
    fs::rename(&staged, destination).with_context(|| {
        format!(
            "failed to materialize Git plugin source snapshot: {}",
            destination.display()
        )
    })?;
    Ok(())
}

struct ResolvedSource {
    root: PathBuf,
}

impl ResolvedSource {
    fn root(&self) -> &Path {
        &self.root
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DiscoveredSkill {
    pub(crate) id: String,
    path: PathBuf,
    relative_path: String,
    content_sha256: String,
}

struct ApplyTransaction {
    target_root: PathBuf,
    registry_path: PathBuf,
    target_root_existed: bool,
    original_registry: Option<Vec<u8>>,
    _backup: TempDir,
    snapshots: Vec<(PathBuf, Option<PathBuf>)>,
}

impl ApplyTransaction {
    fn begin(project_root: &Path, skills: &[DiscoveredSkill]) -> Result<Self> {
        let target_root = project_root.join(".agents/skills");
        let target_root_metadata = fs::symlink_metadata(&target_root).ok();
        let target_root_existed = target_root_metadata.is_some();
        if let Some(metadata) = &target_root_metadata {
            ensure!(
                metadata.is_dir() && !metadata.file_type().is_symlink(),
                "refusing to materialize skills through a symlinked root: {}",
                target_root.display()
            );
        }
        let registry_path = target_root.join("registry.json");
        let original_registry = if registry_path.is_file() {
            Some(fs::read(&registry_path).with_context(|| {
                format!("failed to read skill registry: {}", registry_path.display())
            })?)
        } else {
            None
        };
        let backup = TempDir::new().context("failed to create plugin apply rollback directory")?;
        let mut snapshots = Vec::new();
        let mut skill_ids = BTreeSet::new();
        for skill in skills {
            if !skill_ids.insert(&skill.id) {
                continue;
            }
            let target = target_root.join(&skill.id);
            let metadata = fs::symlink_metadata(&target).ok();
            let backup_path = if let Some(metadata) = metadata {
                ensure!(
                    metadata.is_dir() && !metadata.file_type().is_symlink(),
                    "refusing to snapshot unsafe skill destination: {}",
                    target.display()
                );
                let backup_path = backup.path().join(&skill.id);
                copy_directory_without_symlinks(&target, &backup_path)?;
                Some(backup_path)
            } else {
                None
            };
            snapshots.push((target, backup_path));
        }
        Ok(Self {
            target_root,
            registry_path,
            target_root_existed,
            original_registry,
            _backup: backup,
            snapshots,
        })
    }

    fn rollback(&self) -> Result<()> {
        for (target, backup_path) in self.snapshots.iter().rev() {
            if fs::symlink_metadata(target).is_ok() {
                remove_path_safely(target)?;
            }
            if let Some(backup_path) = backup_path {
                copy_directory_without_symlinks(backup_path, target)?;
            }
        }
        if let Some(original_registry) = &self.original_registry {
            write_atomic_file(&self.registry_path, original_registry)?;
        } else if fs::symlink_metadata(&self.registry_path).is_ok() {
            remove_path_safely(&self.registry_path)?;
        }
        if !self.target_root_existed
            && fs::symlink_metadata(&self.target_root)
                .is_ok_and(|metadata| metadata.is_dir() && !metadata.file_type().is_symlink())
            && fs::read_dir(&self.target_root)?.next().is_none()
        {
            fs::remove_dir(&self.target_root)?;
        }
        Ok(())
    }
}

#[derive(Debug)]
struct DiscoveredPlugin {
    version: Option<String>,
    plugin_path: String,
    marketplace_manifest: String,
    content_sha256: String,
    skills: Vec<DiscoveredSkill>,
    mcp_servers: BTreeMap<String, McpServerConfig>,
    unsupported_components: Vec<String>,
}

impl DiscoveredPlugin {
    fn to_locked_plugin(
        &self,
        marketplace: &str,
        plugin: &str,
        source: &ResolvedMarketplaceSource,
    ) -> Result<LockedPlugin> {
        let skills = self
            .skills
            .iter()
            .map(|skill| LockedSkill {
                id: skill.id.clone(),
                path: skill.relative_path.clone(),
                content_sha256: skill.content_sha256.clone(),
            })
            .collect();
        let mcp_servers = self.mcp_servers.keys().cloned().collect::<Vec<_>>();
        let provenance = PluginProvenance {
            marketplace_manifest: self.marketplace_manifest.clone(),
            plugin_path: self.plugin_path.clone(),
            resolved_revision: source.locked_source.revision.clone(),
            content_sha256: self.content_sha256.clone(),
        };
        Ok(LockedPlugin {
            marketplace: marketplace.to_string(),
            plugin: plugin.to_string(),
            version: self.version.clone(),
            source: source.locked_source.clone(),
            content_sha256: self.content_sha256.clone(),
            skills,
            mcp_servers,
            unsupported_components: self.unsupported_components.clone(),
            provenance,
        })
    }

    fn namespaced_mcp_servers(
        &self,
        marketplace: &str,
        plugin: &str,
    ) -> Result<BTreeMap<String, McpServerConfig>> {
        let mut result = BTreeMap::new();
        for (name, server) in &self.mcp_servers {
            let key = format!("plugin/{marketplace}/{plugin}/{name}");
            ensure!(
                result.insert(key.clone(), server.clone()).is_none(),
                "duplicate plugin MCP server: {key}"
            );
        }
        Ok(result)
    }
}

struct ResolvedMarketplaceSource {
    root: PathBuf,
    locked_source: LockedSource,
    temp: Option<TempDir>,
}

impl ResolvedMarketplaceSource {
    fn root(&self) -> &Path {
        &self.root
    }
}

impl Drop for ResolvedMarketplaceSource {
    fn drop(&mut self) {
        let _ = self.temp.take();
    }
}

#[cfg(test)]
fn resolve_marketplace_source(
    project_root: &Path,
    config_path: &Path,
    marketplace: &MarketplaceConfig,
    allow_network: bool,
) -> Result<ResolvedMarketplaceSource> {
    let project_root = project_root.to_path_buf();
    let config_path = config_path.to_path_buf();
    let marketplace = marketplace.clone();
    run_async(move || async move {
        resolve_marketplace_source_async(&project_root, &config_path, &marketplace, allow_network)
            .await
    })
}

async fn resolve_marketplace_source_async(
    project_root: &Path,
    config_path: &Path,
    marketplace: &MarketplaceConfig,
    allow_network: bool,
) -> Result<ResolvedMarketplaceSource> {
    let source = marketplace.source.trim();
    ensure!(
        !source.is_empty(),
        "plugin marketplace source must not be empty"
    );
    if source.starts_with("file://") {
        bail!("file:// plugin marketplace sources are not supported");
    }
    if is_local_source(source) {
        let config_dir = config_path.parent().unwrap_or_else(|| Path::new("."));
        let root = resolve_trusted_local_source_dir(project_root, config_dir, source)?;
        let revision = format!("local:{}", hash_tree(&root)?);
        return Ok(ResolvedMarketplaceSource {
            root,
            locked_source: LockedSource {
                kind: LockedSourceKind::Local,
                location: source.to_string(),
                revision: revision.clone(),
            },
            temp: None,
        });
    }

    ensure!(allow_network, "network access is disabled during apply");
    let reference = marketplace
        .reference
        .as_deref()
        .filter(|reference| !reference.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("Git plugin marketplace requires a reference"))?;
    let revision = resolve_git_reference(source, reference).await?;
    let archive = github_archive_url(source, &revision)?;
    let github_token = std::env::var("GITHUB_TOKEN").ok();
    let temp = crate::skills::install::fetch_and_unpack_to_tempdir_with_bearer(
        &archive,
        github_token.as_deref(),
    )
    .await
    .context("failed to fetch plugin marketplace archive")?;
    Ok(ResolvedMarketplaceSource {
        root: temp.path().to_path_buf(),
        locked_source: LockedSource {
            kind: LockedSourceKind::Git,
            location: source.to_string(),
            revision: revision.clone(),
        },
        temp: Some(temp),
    })
}

fn discover_plugin(root: &Path, marketplace: &str, plugin_name: &str) -> Result<DiscoveredPlugin> {
    validate_identifier("marketplace", marketplace)?;
    validate_identifier("plugin", plugin_name)?;
    let manifest_candidates = [
        (
            ".agents/plugins/marketplace.json",
            root.join(".agents/plugins/marketplace.json"),
        ),
        (
            ".claude-plugin/marketplace.json",
            root.join(".claude-plugin/marketplace.json"),
        ),
    ];
    let mut selected_manifest = None;
    for (relative, path) in &manifest_candidates {
        if !ensure_regular_file_without_symlink(path)? {
            continue;
        }
        // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- path is selected from validated marketplace roots
        let content = String::from_utf8(read_plugin_file_bounded(
            root,
            Path::new(relative),
            MAX_PLUGIN_CONTENT_SIZE,
            None,
        )?)
        .context("marketplace manifest is not valid UTF-8")?;
        let value = serde_json::from_str::<Value>(&content)
            .with_context(|| format!("failed to parse marketplace manifest: {}", path.display()))?;
        selected_manifest = Some(((*relative).to_string(), value));
        break;
    }
    let (manifest_path, manifest) = selected_manifest.ok_or_else(|| {
        anyhow::anyhow!(
            "plugin marketplace manifest not found in {}",
            root.display()
        )
    })?;
    let plugins = manifest
        .get("plugins")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            anyhow::anyhow!("marketplace manifest has no plugins array: {manifest_path}")
        })?;
    let entry = plugins
        .iter()
        .find(|entry| entry.get("name").and_then(Value::as_str) == Some(plugin_name))
        .with_context(|| format!("plugin not found in marketplace {marketplace}: {plugin_name}"))?;
    let source_path = entry
        .get("source")
        .map(parse_plugin_source)
        .transpose()?
        .flatten()
        .or_else(|| {
            entry
                .get("path")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .ok_or_else(|| anyhow::anyhow!("plugin entry has no local source: {plugin_name}"))?;
    let relative_plugin_path = normalize_relative_path(&source_path)?;
    let components = read_plugin_components(root, &relative_plugin_path)?;
    let version = components.version.or_else(|| {
        entry
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_string)
    });

    let content_sha256 = hash_tree(&root.join(&relative_plugin_path))?;
    Ok(DiscoveredPlugin {
        version,
        plugin_path: relative_plugin_path,
        marketplace_manifest: manifest_path,
        content_sha256,
        skills: components.skills,
        mcp_servers: components.mcp_servers,
        unsupported_components: components.unsupported_components,
    })
}

pub(crate) struct PluginComponents {
    pub(crate) version: Option<String>,
    pub(crate) skills: Vec<DiscoveredSkill>,
    pub(crate) mcp_servers: BTreeMap<String, McpServerConfig>,
    pub(crate) unsupported_components: Vec<String>,
}

pub(crate) fn read_plugin_components(
    root: &Path,
    relative_plugin_path: &str,
) -> Result<PluginComponents> {
    validate_relative_path(relative_plugin_path)?;
    let plugin_root = root.join(relative_plugin_path);
    let plugin_metadata = fs::symlink_metadata(&plugin_root)
        .with_context(|| format!("plugin source is not accessible: {}", plugin_root.display()))?;
    ensure!(
        !plugin_metadata.file_type().is_symlink(),
        "plugin source must not be a symlink: {}",
        plugin_root.display()
    );
    ensure!(
        plugin_root.is_dir(),
        "plugin source is not a directory: {}",
        plugin_root.display()
    );

    let plugin_manifest_path = plugin_root.join(".claude-plugin/plugin.json");
    let plugin_manifest = if ensure_regular_file_without_symlink(&plugin_manifest_path)? {
        // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- plugin_root is a resolved marketplace source
        let content = String::from_utf8(read_plugin_file_bounded(
            &plugin_root,
            Path::new(".claude-plugin/plugin.json"),
            MAX_PLUGIN_CONTENT_SIZE,
            None,
        )?)
        .context("plugin manifest is not valid UTF-8")?;
        Some(serde_json::from_str::<Value>(&content).with_context(|| {
            format!(
                "failed to parse plugin manifest: {}",
                plugin_manifest_path.display()
            )
        })?)
    } else {
        None
    };

    let mut unsupported_components = BTreeSet::new();
    let conventional_components = ["agents", "commands", "hooks", "lsp", "apps"];
    for component in conventional_components {
        if plugin_root.join(component).exists() {
            unsupported_components.insert(component.to_string());
        }
    }
    match fs::symlink_metadata(plugin_root.join(".lsp.json")) {
        Ok(metadata) if metadata.is_file() => {
            unsupported_components.insert(".lsp.json".to_string());
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("failed to inspect plugin .lsp.json"),
    }
    if let Some(manifest) = &plugin_manifest {
        for component in conventional_components
            .into_iter()
            .chain(["lspServers", "mcpServers"])
        {
            if manifest.get(component).is_some() {
                unsupported_components.insert(format!("plugin.json:{component}"));
            }
        }
    }

    let skills = discover_skills(&plugin_root)?;
    let mcp_servers = read_plugin_mcp(&plugin_root)?;
    let version = plugin_manifest
        .as_ref()
        .and_then(|manifest| manifest.get("version"))
        .and_then(Value::as_str)
        .map(str::to_string);
    Ok(PluginComponents {
        version,
        skills,
        mcp_servers,
        unsupported_components: unsupported_components.into_iter().collect(),
    })
}

fn discover_skills(plugin_root: &Path) -> Result<Vec<DiscoveredSkill>> {
    let plugin_directory = open_root_directory(plugin_root)?;
    let skills_directory = match plugin_directory.open_dir_nofollow(std::ffi::OsStr::new("skills"))
    {
        Ok(directory) => directory,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(error).context("failed to open plugin skills directory");
        }
    };
    let mut skills = Vec::new();
    for (entry_index, entry) in skills_directory.entries()?.enumerate() {
        ensure!(
            entry_index < MAX_PLUGIN_ENTRIES,
            "plugin skills directory contains too many entries"
        );
        let entry = entry?;
        let name = entry.file_name();
        let metadata = skills_directory.symlink_metadata(&name)?;
        ensure!(
            !metadata.file_type().is_symlink(),
            "plugin skill symlink is not allowed"
        );
        if !metadata.is_dir() {
            continue;
        }
        let id = name.to_string_lossy().into_owned();
        validate_identifier("skill", &id)?;
        let skill_directory = skills_directory.open_dir_nofollow(&name)?;
        let manifest_metadata = skill_directory.symlink_metadata("SKILL.md")?;
        ensure!(
            manifest_metadata.is_file() && !manifest_metadata.file_type().is_symlink(),
            "plugin skill is missing a regular SKILL.md manifest"
        );
        skills.push(DiscoveredSkill {
            id: id.clone(),
            path: plugin_root.join("skills").join(&id),
            relative_path: format!("skills/{id}"),
            content_sha256: hash_tree_directory(&skill_directory)?,
        });
    }
    skills.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(skills)
}

fn read_plugin_mcp(plugin_root: &Path) -> Result<BTreeMap<String, McpServerConfig>> {
    let path = plugin_root.join(".mcp.json");
    if !ensure_regular_file_without_symlink(&path)? {
        return Ok(BTreeMap::new());
    }
    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- plugin_root is a resolved marketplace source
    let content = String::from_utf8(read_plugin_file_bounded(
        plugin_root,
        Path::new(".mcp.json"),
        MAX_PLUGIN_CONTENT_SIZE,
        None,
    )?)
    .context("plugin MCP declaration is not valid UTF-8")?;
    let value: Value = serde_json::from_str(&content)
        .with_context(|| format!("failed to parse plugin MCP declaration: {}", path.display()))?;
    let servers = value
        .get("mcpServers")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow::anyhow!("plugin .mcp.json must contain an mcpServers object"))?;
    let mut result = BTreeMap::new();
    for (name, value) in servers {
        validate_identifier("MCP server", name)?;
        let server: McpServerConfig = serde_json::from_value(value.clone())
            .with_context(|| format!("invalid plugin MCP server: {name}"))?;
        validate_plugin_mcp_server(name, &server)?;
        ensure!(
            result.insert(name.clone(), server).is_none(),
            "duplicate plugin MCP server: {name}"
        );
    }
    Ok(result)
}

/// Validate the parts of a plugin MCP declaration that are most likely to contain credentials.
///
/// Plugin declarations are committed and fanned out to multiple agent configuration files, so
/// literal tokens/passwords must never be copied into those files. Environment references remain
/// portable while allowing the consuming agent to resolve the value locally.
fn validate_plugin_mcp_server(_name: &str, server: &McpServerConfig) -> Result<()> {
    if let Some(command) = server.command.as_ref() {
        ensure!(
            !crate::secrets::has_opaque_sensitive_argument(std::slice::from_ref(command)),
            "plugin MCP configuration contains a literal secret; use an environment reference"
        );
    }
    ensure!(
        !crate::secrets::has_opaque_sensitive_argument(&server.args),
        "plugin MCP configuration contains a literal secret; use an environment reference"
    );
    if let Some(url) = server.url.as_deref() {
        ensure!(
            !crate::secrets::has_opaque_sensitive_url_value(url),
            "plugin MCP configuration contains a literal secret; use an environment reference"
        );
    }
    for (key, value) in &server.env {
        if is_sensitive_mcp_key(key) {
            ensure!(
                is_environment_reference(value),
                "plugin MCP configuration contains a literal secret; use an environment reference"
            );
        }
    }
    for (key, value) in &server.headers {
        if is_sensitive_mcp_key(key) {
            ensure!(
                is_header_environment_reference(value),
                "plugin MCP configuration contains a literal secret; use an environment reference"
            );
        }
    }
    Ok(())
}

pub(crate) fn is_sensitive_mcp_key(key: &str) -> bool {
    crate::secrets::is_sensitive_key(key)
}

pub(crate) fn is_environment_reference(value: &str) -> bool {
    crate::secrets::is_environment_reference(value)
}

fn is_header_environment_reference(value: &str) -> bool {
    crate::secrets::is_header_environment_reference(value)
}

fn parse_plugin_source(value: &Value) -> Result<Option<String>> {
    if let Some(source) = value.as_str() {
        return Ok(Some(source.to_string()));
    }
    if let Some(object) = value.as_object() {
        for key in ["source", "path"] {
            if let Some(source) = object.get(key).and_then(Value::as_str) {
                return Ok(Some(source.to_string()));
            }
        }
    }
    Ok(None)
}

fn validate_skill_for_materialization(
    project_root: &Path,
    locked: &LockedPlugin,
    skill: &DiscoveredSkill,
) -> Result<()> {
    crate::skills::manifest::parse_skill_manifest(&skill.path.join("SKILL.md"))
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    let target_root = project_root.join(".agents/skills");
    let Some(root_metadata) = fs::symlink_metadata(&target_root).ok() else {
        return Ok(());
    };
    ensure!(
        root_metadata.is_dir() && !root_metadata.file_type().is_symlink(),
        "refusing to materialize skills through a symlinked root: {}",
        target_root.display()
    );
    let target = target_root.join(&skill.id);
    let Some(metadata) = fs::symlink_metadata(&target).ok() else {
        return Ok(());
    };
    ensure!(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "refusing to replace unsafe skill destination: {}",
        target.display()
    );
    if hash_tree(&target)? == skill.content_sha256 {
        return Ok(());
    }
    let registry_path = target_root.join("registry.json");
    let owned = crate::skills::registry::read_registry(&registry_path)
        .ok()
        .and_then(|registry| registry.skills)
        .and_then(|skills| skills.get(&skill.id).cloned())
        .is_some_and(|entry| entry_is_owned_by(&entry, locked));
    ensure!(
        owned,
        "skill collision with unmanaged content: {}",
        target.display()
    );
    Ok(())
}

fn materialize_skill(
    project_root: &Path,
    locked: &LockedPlugin,
    skill: &DiscoveredSkill,
    result: &mut PluginApplyResult,
) -> Result<()> {
    let target_root = project_root.join(".agents/skills");
    fs::create_dir_all(&target_root)
        .with_context(|| format!("failed to create skill root: {}", target_root.display()))?;
    let target_root_metadata = fs::symlink_metadata(&target_root)?;
    ensure!(
        target_root_metadata.is_dir() && !target_root_metadata.file_type().is_symlink(),
        "refusing to materialize skills through a symlinked root: {}",
        target_root.display()
    );
    let target = target_root.join(&skill.id);
    let target_metadata = fs::symlink_metadata(&target).ok();
    if let Some(metadata) = &target_metadata {
        ensure!(
            !metadata.file_type().is_symlink(),
            "refusing to replace symlinked skill: {}",
            target.display()
        );
        ensure!(
            metadata.is_dir(),
            "skill destination is not a directory: {}",
            target.display()
        );
    }
    let target_is_managed = if target_metadata.is_some() {
        let current_hash = hash_tree(&target)?;
        if current_hash == skill.content_sha256 {
            register_deduplicated_plugin_owner(
                &target_root.join("registry.json"),
                &skill.id,
                locked,
                &skill.content_sha256,
            )?;
            result.skipped += 1;
            return Ok(());
        }
        let registry_path = target_root.join("registry.json");
        let owned = crate::skills::registry::read_registry(&registry_path)
            .ok()
            .and_then(|registry| registry.skills)
            .and_then(|skills| skills.get(&skill.id).cloned())
            .is_some_and(|entry| entry_is_owned_by(&entry, locked));
        ensure!(
            owned,
            "skill collision with unmanaged content: {}",
            target.display()
        );
        true
    } else {
        false
    };

    let staging = TempDir::new_in(&target_root).with_context(|| {
        format!(
            "failed to create temporary skill directory in {}",
            target_root.display()
        )
    })?;
    let staged_target = staging.path().join(&skill.id);
    copy_directory_without_symlinks(&skill.path, &staged_target)?;
    let manifest = crate::skills::manifest::parse_skill_manifest(&staged_target.join("SKILL.md"))
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    if target_is_managed {
        remove_path_safely(&target)?;
        result.updated += 1;
    } else {
        result.created += 1;
    }
    fs::rename(&staged_target, &target).with_context(|| {
        format!(
            "failed to atomically install skill {} at {}",
            skill.id,
            target.display()
        )
    })?;
    let registry_path = target_root.join("registry.json");
    let entry = crate::skills::registry::SkillEntry {
        name: Some(manifest.name),
        description: manifest.description,
        version: manifest.version,
        provider: Some(format!("plugin/{}/{}", locked.marketplace, locked.plugin)),
        source: Some(locked.source.location.clone()),
        installed_at: Some(chrono::Utc::now().to_rfc3339()),
        files: None,
        manifest_hash: Some(skill.content_sha256.clone()),
        marketplace: Some(locked.marketplace.clone()),
        plugin: Some(locked.plugin.clone()),
        plugin_revision: Some(locked.source.revision.clone()),
        content_sha256: Some(skill.content_sha256.clone()),
        plugin_owners: Some(vec![crate::skills::registry::PluginOwner {
            marketplace: locked.marketplace.clone(),
            plugin: locked.plugin.clone(),
            revision: locked.source.revision.clone(),
        }]),
    };
    crate::skills::registry::update_registry_entry(&registry_path, &skill.id, entry)?;
    Ok(())
}

fn entry_plugin_owners(
    entry: &crate::skills::registry::SkillEntry,
) -> Vec<crate::skills::registry::PluginOwner> {
    if let Some(owners) = &entry.plugin_owners
        && !owners.is_empty()
    {
        return owners.clone();
    }
    match (&entry.marketplace, &entry.plugin, &entry.plugin_revision) {
        (Some(marketplace), Some(plugin), Some(revision)) => {
            vec![crate::skills::registry::PluginOwner {
                marketplace: marketplace.clone(),
                plugin: plugin.clone(),
                revision: revision.clone(),
            }]
        }
        _ => Vec::new(),
    }
}

fn entry_is_owned_by(entry: &crate::skills::registry::SkillEntry, locked: &LockedPlugin) -> bool {
    let owner = crate::skills::registry::PluginOwner {
        marketplace: locked.marketplace.clone(),
        plugin: locked.plugin.clone(),
        revision: locked.source.revision.clone(),
    };
    entry_plugin_owners(entry).contains(&owner)
}

fn register_deduplicated_plugin_owner(
    registry_path: &Path,
    skill_id: &str,
    locked: &LockedPlugin,
    content_sha256: &str,
) -> Result<()> {
    let Ok(mut registry) = crate::skills::registry::read_registry(registry_path) else {
        return Ok(());
    };
    let Some(skills) = registry.skills.as_mut() else {
        return Ok(());
    };
    let Some(entry) = skills.get_mut(skill_id) else {
        return Ok(());
    };
    let content_matches = entry.content_sha256.as_deref() == Some(content_sha256)
        || entry.manifest_hash.as_deref() == Some(content_sha256);
    if !content_matches {
        return Ok(());
    }
    let owner = crate::skills::registry::PluginOwner {
        marketplace: locked.marketplace.clone(),
        plugin: locked.plugin.clone(),
        revision: locked.source.revision.clone(),
    };
    let mut owners = entry_plugin_owners(entry);
    if owners.contains(&owner) {
        return Ok(());
    }
    owners.push(owner);
    owners.sort_by(|left, right| {
        (&left.marketplace, &left.plugin, &left.revision).cmp(&(
            &right.marketplace,
            &right.plugin,
            &right.revision,
        ))
    });
    entry.plugin_owners = Some(owners);
    crate::skills::registry::update_registry_entry(registry_path, skill_id, entry.clone())?;
    Ok(())
}

fn copy_directory_without_symlinks(source: &Path, target: &Path) -> Result<()> {
    fs::create_dir_all(target).with_context(|| format!("failed to create {}", target.display()))?;
    for entry in fs::read_dir(source) // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path
        .with_context(|| format!("failed to read {}", source.display()))?
    {
        let entry = entry?;
        let source_path = entry.path();
        let target_path = target.join(entry.file_name());
        let metadata = fs::symlink_metadata(&source_path)?;
        ensure!(
            !metadata.file_type().is_symlink(),
            "plugin symlink is not allowed: {}",
            source_path.display()
        );
        if metadata.is_dir() {
            copy_directory_without_symlinks(&source_path, &target_path)?;
        } else if metadata.is_file() {
            fs::copy(&source_path, &target_path).with_context(|| {
                format!(
                    "failed to copy {} to {}",
                    source_path.display(),
                    target_path.display()
                )
            })?;
        }
    }
    Ok(())
}

fn remove_path_safely(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() || metadata.is_file() {
        fs::remove_file(path)?;
    } else if metadata.is_dir() {
        fs::remove_dir_all(path)?;
    }
    Ok(())
}

fn rollback_plugin_lock(path: &Path, previous: Option<&PluginLock>) -> Result<()> {
    if let Some(previous) = previous {
        previous.save_atomic(path)
    } else if path.exists() {
        fs::remove_file(path)
            .with_context(|| format!("failed to roll back plugin lockfile: {}", path.display()))
    } else {
        Ok(())
    }
}

fn run_async<F, Fut, T>(factory: F) -> Result<T>
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = Result<T>> + Send + 'static,
    T: Send + 'static,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Runtime::new()
                .context("failed to create runtime for plugin operation")?;
            runtime.block_on(factory())
        })
        .join()
        .map_err(|_| anyhow::anyhow!("plugin operation runtime thread panicked"))?
    } else {
        let runtime = tokio::runtime::Runtime::new()
            .context("failed to create runtime for plugin operation")?;
        runtime.block_on(factory())
    }
}

fn add_selection_to_config(config_path: &Path, selection: &PluginSelection) -> Result<()> {
    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- config_path is the discovered project config
    let content = fs::read_to_string(config_path).with_context(|| {
        format!(
            "failed to read config for plugin selection: {}",
            config_path.display()
        )
    })?;
    let mut document: DocumentMut = content
        .parse()
        .with_context(|| format!("failed to parse plugin config: {}", config_path.display()))?;
    let plugins = document["plugins"]
        .or_insert(Item::Table(Table::new()))
        .as_table_mut()
        .ok_or_else(|| anyhow::anyhow!("plugin config [plugins] must be a table"))?;
    let selections = plugins
        .entry("selections")
        .or_insert(Item::ArrayOfTables(toml_edit::ArrayOfTables::new()))
        .as_array_of_tables_mut()
        .ok_or_else(|| {
            anyhow::anyhow!("plugin config [[plugins.selections]] must be an array of tables")
        })?;
    if selections.iter().any(|table| {
        table.get("marketplace").and_then(Item::as_str) == Some(selection.marketplace.as_str())
            && table.get("plugin").and_then(Item::as_str) == Some(selection.plugin.as_str())
    }) {
        return Ok(());
    }
    let mut entry = Table::new();
    entry["marketplace"] = value(selection.marketplace.clone());
    entry["plugin"] = value(selection.plugin.clone());
    selections.push(entry);
    write_atomic_file(config_path, document.to_string().as_bytes())
}

fn remove_plugin_owner_entries_atomic(
    registry_path: &Path,
    skill_ids: &[&str],
    owner: &crate::skills::registry::PluginOwner,
) -> Result<()> {
    if !registry_path.is_file() || skill_ids.is_empty() {
        return Ok(());
    }
    let mut registry = crate::skills::registry::read_registry(registry_path)?;
    let Some(skills) = registry.skills.as_mut() else {
        return Ok(());
    };
    let mut changed = false;
    for skill_id in skill_ids {
        let remove_entry = {
            let Some(entry) = skills.get_mut(*skill_id) else {
                continue;
            };
            let mut owners = entry_plugin_owners(entry);
            if !owners.contains(owner) {
                continue;
            }
            owners.retain(|candidate| candidate != owner);
            changed = true;
            if owners.is_empty() {
                true
            } else {
                owners.sort_by(|left, right| {
                    (&left.marketplace, &left.plugin, &left.revision).cmp(&(
                        &right.marketplace,
                        &right.plugin,
                        &right.revision,
                    ))
                });
                let primary = owners.first().expect("owners is non-empty").clone();
                entry.plugin_owners = Some(owners);
                entry.marketplace = Some(primary.marketplace);
                entry.plugin = Some(primary.plugin);
                entry.plugin_revision = Some(primary.revision);
                false
            }
        };
        if remove_entry {
            skills.remove(*skill_id);
        }
    }
    if !changed {
        return Ok(());
    }
    registry.last_updated = Some(chrono::Utc::now().to_rfc3339());
    let body =
        serde_json::to_vec_pretty(&registry).context("failed to serialize skill registry")?;
    write_atomic_file(registry_path, &body)
}

fn remove_selection_from_config(config_path: &Path, selection: &PluginSelection) -> Result<()> {
    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- config_path is the discovered project config
    let content = fs::read_to_string(config_path).with_context(|| {
        format!(
            "failed to read config for plugin removal: {}",
            config_path.display()
        )
    })?;
    let mut document: DocumentMut = content
        .parse()
        .with_context(|| format!("failed to parse plugin config: {}", config_path.display()))?;
    let selections = document
        .get_mut("plugins")
        .and_then(Item::as_table_mut)
        .and_then(|plugins| plugins.get_mut("selections"))
        .and_then(Item::as_array_of_tables_mut)
        .ok_or_else(|| anyhow::anyhow!("plugin selection not found: {}", selection.key()))?;
    let index = selections.iter().position(|table| {
        table.get("marketplace").and_then(Item::as_str) == Some(selection.marketplace.as_str())
            && table.get("plugin").and_then(Item::as_str) == Some(selection.plugin.as_str())
    });
    let Some(index) = index else {
        bail!("plugin selection not found: {}", selection.key());
    };
    selections.remove(index);
    if let Some(subsets) = document
        .get_mut("plugins")
        .and_then(|plugins| plugins.get_mut("skill_subsets"))
        .and_then(Item::as_table_like_mut)
    {
        subsets.remove(&selection.key());
    }

    if let Some(allowed_mcp) = document
        .get_mut("plugins")
        .and_then(Item::as_table_mut)
        .and_then(|plugins| plugins.get_mut("allowed_mcp"))
        .and_then(Item::as_array_mut)
    {
        let prefix = format!("plugin/{}/{}/", selection.marketplace, selection.plugin);
        let indices = allowed_mcp
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                item.as_str()
                    .filter(|value| value.starts_with(&prefix))
                    .map(|_| index)
            })
            .collect::<Vec<_>>();
        for index in indices.into_iter().rev() {
            allowed_mcp.remove(index);
        }
        if allowed_mcp.is_empty()
            && let Some(plugins) = document.get_mut("plugins").and_then(Item::as_table_mut)
        {
            plugins.remove("allowed_mcp");
        }
    }

    write_atomic_file(config_path, document.to_string().as_bytes())
}

fn write_atomic_file(path: &Path, body: &[u8]) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let mut temporary = NamedTempFile::new_in(parent)
        .with_context(|| format!("failed to create temporary file in {}", parent.display()))?;
    temporary.as_file_mut().write_all(body).with_context(|| {
        format!(
            "failed to write temporary file: {}",
            temporary.path().display()
        )
    })?;
    temporary.as_file_mut().flush().with_context(|| {
        format!(
            "failed to flush temporary file: {}",
            temporary.path().display()
        )
    })?;
    temporary
        .persist(path)
        .map_err(|error| error.error)
        .with_context(|| format!("failed to replace file: {}", path.display()))?;
    Ok(())
}

fn validate_selection(selection: &PluginSelection) -> Result<()> {
    validate_identifier("marketplace", &selection.marketplace)?;
    validate_identifier("plugin", &selection.plugin)
}

fn selected_lock_entries<'a>(
    config: &PluginsConfig,
    lock: &'a PluginLock,
) -> Result<BTreeMap<String, &'a LockedPlugin>> {
    if !config.skill_subsets.is_empty() {
        config.validate()?;
    }
    config
        .selections
        .iter()
        .map(|selection| {
            let key = selection.key();
            let locked = lock
                .plugins
                .get(&key)
                .with_context(|| format!("plugin selection is missing from lockfile: {key}"))?;
            if let Some(ids) = config.skill_subsets.get(&key) {
                ensure!(
                    ids.iter()
                        .all(|id| locked.skills.iter().any(|skill| skill.id == *id)),
                    "unknown skill in plugin subset for {key}"
                );
            }
            Ok((key, locked))
        })
        .collect()
}

fn validate_allowed_mcp_against_lock(
    allowed_mcp: &[String],
    selected: &BTreeMap<String, &LockedPlugin>,
) -> Result<()> {
    let expected = selected
        .values()
        .flat_map(|locked| {
            locked
                .mcp_servers
                .iter()
                .map(|name| format!("plugin/{}/{}/{}", locked.marketplace, locked.plugin, name))
        })
        .collect::<BTreeSet<_>>();
    for approval in allowed_mcp {
        ensure!(
            expected.contains(approval),
            "plugin MCP approval is stale or unknown: {approval}"
        );
    }
    Ok(())
}

fn validate_allowed_mcp_name(value: &str) -> Result<()> {
    let mut segments = value.split('/');
    ensure!(
        segments.next() == Some("plugin")
            && segments.next().is_some()
            && segments.next().is_some()
            && segments.next().is_some()
            && segments.next().is_none(),
        "invalid plugin MCP approval: {value}; expected plugin/<marketplace>/<plugin>/<server>"
    );
    let parts = value.split('/').collect::<Vec<_>>();
    validate_identifier("MCP marketplace", parts[1])?;
    validate_identifier("MCP plugin", parts[2])?;
    validate_identifier("MCP server", parts[3])
}

fn validate_source(source: &LockedSource) -> Result<()> {
    match source.kind {
        LockedSourceKind::Local => {
            ensure!(
                !is_absolute_path(&source.location),
                "locked local source must be relative"
            );
            ensure!(
                !source.location.contains("://") && !source.location.contains(':'),
                "locked local source must be a path: {}",
                source.location
            );
            ensure!(
                source.revision.starts_with("local:"),
                "invalid local plugin revision: {}",
                source.revision
            );
            validate_hash(
                "local revision",
                source.revision.trim_start_matches("local:"),
            )?;
        }
        LockedSourceKind::Git => {
            ensure!(
                source.location.starts_with("https://"),
                "Git plugin source must use HTTPS"
            );
            validate_commit(&source.revision)?;
        }
    }
    Ok(())
}

fn validate_identifier(kind: &str, value: &str) -> Result<()> {
    ensure!(!value.is_empty(), "{kind} must not be empty");
    ensure!(
        value
            .chars()
            .all(|character| character.is_ascii_alphanumeric()
                || matches!(character, '-' | '_' | '.')),
        "invalid {kind}: {value}"
    );
    ensure!(value != "." && value != "..", "invalid {kind}: {value}");
    Ok(())
}

fn validate_relative_path(path: &str) -> Result<()> {
    ensure!(!path.is_empty(), "path must not be empty");
    ensure!(
        !is_absolute_path(path),
        "absolute paths are not allowed: {path}"
    );
    ensure!(
        !path.contains(':'),
        "drive-prefixed paths are not allowed: {path}"
    );
    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- this only inspects path components; no filesystem access occurs
    for component in Path::new(path).components() {
        ensure!(
            !matches!(component, Component::ParentDir),
            "path traversal is not allowed: {path}"
        );
    }
    Ok(())
}

fn normalize_relative_path(path: &str) -> Result<String> {
    let normalized = path.strip_prefix("./").unwrap_or(path);
    validate_relative_path(normalized)?;
    Ok(normalized.to_string())
}

fn validate_hash(field: &str, value: &str) -> Result<()> {
    ensure!(
        value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{field} must be a SHA-256 hash"
    );
    Ok(())
}

fn validate_commit(value: &str) -> Result<()> {
    ensure!(
        value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "Git revision must be a full 40-character commit SHA"
    );
    Ok(())
}

fn is_local_source(source: &str) -> bool {
    source.starts_with('.') || is_absolute_path(source) || !source.contains("://")
}

fn ensure_regular_file_without_symlink(path: &Path) -> Result<bool> {
    ensure_regular_file_nofollow(path).map_err(|err| match err {
        ConfinementError::SymlinkEncountered(_) | ConfinementError::NotARegularFile(_) => {
            anyhow::anyhow!("refusing to read a non-regular or symlinked plugin file")
        }
        ConfinementError::MetadataFailed { source, .. } => source.into(),
        other => anyhow::Error::new(other),
    })
}

fn resolve_trusted_local_source_dir(
    project_root: &Path,
    config_dir: &Path,
    location: &str,
) -> Result<PathBuf> {
    ensure!(
        !location.trim().is_empty(),
        "local plugin source must not be empty"
    );
    ensure!(
        !is_absolute_path(location) && !location.contains("://") && !location.contains(':'),
        "local plugin source must be a relative path: {location}"
    );
    ensure_local_source_has_no_symlinks(project_root, config_dir, location)?;

    let candidate = config_dir.join(location);
    ensure_existing_dir_nofollow(&candidate).map_err(|err| match err {
        ConfinementError::MetadataFailed { source, .. } => {
            let missing = source.kind() == std::io::ErrorKind::NotFound;
            let error = anyhow::Error::new(source);
            let error = if missing {
                error.context(PluginInspectError::MissingSnapshot)
            } else {
                error
            };
            error.context(format!(
                "failed to read local plugin source metadata: {}",
                candidate.display()
            ))
        }
        ConfinementError::SymlinkEncountered(_) => {
            anyhow::anyhow!("local plugin source contains a symlink")
        }
        ConfinementError::NotADirectory(_) => {
            anyhow::anyhow!(
                "local plugin source is not a directory: {}",
                candidate.display()
            )
        }
        other => anyhow::Error::new(other),
    })?;

    let canonical_project_root = project_root.canonicalize().with_context(|| {
        format!(
            "failed to canonicalize project root: {}",
            project_root.display()
        )
    })?;
    let canonical_root =
        canonicalize_within_root(&canonical_project_root, &candidate).map_err(|err| match err {
            ConfinementError::CanonicalizeFailed { source, .. } => anyhow::Error::new(source)
                .context(format!("local plugin source is unavailable: {location}")),
            ConfinementError::EscapedRoot(_) => {
                anyhow::anyhow!("local plugin source escaped project boundary")
            }
            other => anyhow::Error::new(other),
        })?;
    ensure_existing_dir_nofollow(&canonical_root).map_err(|err| match err {
        ConfinementError::MetadataFailed { source, .. } => {
            anyhow::Error::new(source).context(format!(
                "failed to read local plugin source metadata: {}",
                canonical_root.display()
            ))
        }
        ConfinementError::SymlinkEncountered(_) | ConfinementError::NotADirectory(_) => {
            anyhow::anyhow!(
                "local plugin source is not a trusted directory: {}",
                canonical_root.display()
            )
        }
        other => anyhow::Error::new(other),
    })?;
    Ok(canonical_root)
}

fn ensure_local_source_has_no_symlinks(
    project_root: &Path,
    config_dir: &Path,
    location: &str,
) -> Result<()> {
    let project_root = project_root.canonicalize()?;
    ensure_existing_dir_nofollow(config_dir).map_err(|err| match err {
        ConfinementError::MetadataFailed { source, .. } => anyhow::Error::new(source),
        ConfinementError::SymlinkEncountered(_) | ConfinementError::NotADirectory(_) => {
            anyhow::anyhow!("plugin configuration directory is not trusted")
        }
        other => anyhow::Error::new(other),
    })?;
    let current = canonicalize_within_root(&project_root, config_dir).map_err(|err| match err {
        ConfinementError::CanonicalizeFailed { source, .. } => anyhow::Error::new(source),
        ConfinementError::EscapedRoot(_) => {
            anyhow::anyhow!("plugin configuration directory escaped project boundary")
        }
        other => anyhow::Error::new(other),
    })?;
    walk_relative_without_symlinks_within(&project_root, &current, Path::new(location))
        .map(|_| ())
        .map_err(|err| match err {
            ConfinementError::EscapedRoot(_) => {
                anyhow::anyhow!("local plugin source escaped project boundary")
            }
            ConfinementError::SymlinkEncountered(_) => {
                anyhow::anyhow!("local plugin source contains a symlink")
            }
            ConfinementError::UnsafeComponent(_) => {
                anyhow::anyhow!("local plugin source must be a relative path")
            }
            ConfinementError::MetadataFailed { source, .. } => anyhow::Error::new(source),
            other => anyhow::Error::new(other),
        })
}

fn is_absolute_path(path: &str) -> bool {
    Path::new(path).is_absolute() || path.starts_with(['/', '\\'])
}

#[derive(Default)]
struct PluginTreeState {
    entries: Vec<(PathBuf, String, u64)>,
    entry_count: usize,
    file_count: usize,
    total_bytes: u64,
}

#[cfg(test)]
fn read_plugin_file_for_hash(root: &Path, relative_path: &Path) -> Result<Vec<u8>> {
    read_plugin_file_bounded(root, relative_path, MAX_PLUGIN_CONTENT_SIZE, None)
}

fn read_plugin_file_bounded(
    root: &Path,
    relative_path: &Path,
    max_bytes: u64,
    expected_size: Option<u64>,
) -> Result<Vec<u8>> {
    let root_directory = open_root_directory(root)?;
    read_plugin_file_from_directory(&root_directory, relative_path, max_bytes, expected_size)
}

fn open_plugin_relative_file(
    root_directory: &CapabilityDir,
    relative_path: &Path,
) -> Result<cap_std::fs::File> {
    open_relative_file_nofollow(
        root_directory,
        relative_path,
        RelativePathPolicy::AllowCurDir,
    )
    .map_err(|err| match err {
        ConfinementError::UnsafeComponent(_) => {
            anyhow::anyhow!("plugin file path is not a safe relative path")
        }
        ConfinementError::EmptyPath(_) => anyhow::anyhow!("plugin file path has no file name"),
        ConfinementError::OpenComponentFailed { source, .. } | ConfinementError::Io(source) => {
            source.into()
        }
        other => anyhow::Error::new(other),
    })
}

fn read_plugin_file_from_directory(
    root_directory: &CapabilityDir,
    relative_path: &Path,
    max_bytes: u64,
    expected_size: Option<u64>,
) -> Result<Vec<u8>> {
    let file = open_plugin_relative_file(root_directory, relative_path)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file(),
        "plugin source entry is not a regular file"
    );
    ensure!(
        metadata.len() <= max_bytes,
        "plugin source file exceeds its read limit"
    );
    if let Some(expected_size) = expected_size {
        ensure!(
            metadata.len() == expected_size,
            "plugin source file changed during hashing"
        );
    }
    let read_limit = expected_size.unwrap_or(max_bytes).min(max_bytes);
    let mut content = Vec::new();
    file.take(read_limit.saturating_add(1))
        .read_to_end(&mut content)?;
    ensure!(
        content.len() as u64 <= read_limit && content.len() as u64 == metadata.len(),
        "plugin source file changed or exceeded its read limit"
    );
    Ok(content)
}

fn open_plugin_file_for_hash(
    root_directory: &CapabilityDir,
    relative_path: &Path,
    expected_size: u64,
) -> Result<cap_std::fs::File> {
    let file = open_plugin_relative_file(root_directory, relative_path)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file(),
        "plugin source entry is not a regular file"
    );
    ensure!(
        metadata.len() == expected_size,
        "plugin source file changed during hashing"
    );
    Ok(file)
}

fn collect_plugin_tree_entries(
    directory: &CapabilityDir,
    relative_directory: &Path,
    depth: usize,
    state: &mut PluginTreeState,
) -> Result<()> {
    ensure!(
        depth <= MAX_PLUGIN_DIRECTORY_DEPTH,
        "plugin source directory depth exceeds {MAX_PLUGIN_DIRECTORY_DEPTH}"
    );
    for entry in directory.entries()? {
        let entry = entry?;
        let name = entry.file_name();
        let metadata = directory.symlink_metadata(&name)?;
        if metadata.is_file() && state.file_count >= MAX_PLUGIN_FILES {
            bail!("plugin source contains too many files: exceeds {MAX_PLUGIN_FILES}");
        }
        ensure!(
            state.entry_count < MAX_PLUGIN_ENTRIES,
            "plugin source contains too many directory entries: exceeds {MAX_PLUGIN_ENTRIES}"
        );
        state.entry_count += 1;
        ensure!(
            !metadata.file_type().is_symlink(),
            "symlinks are not allowed in plugin sources"
        );
        let relative_path = relative_directory.join(&name);
        if metadata.is_dir() {
            let child = directory.open_dir_nofollow(&name)?;
            collect_plugin_tree_entries(&child, &relative_path, depth + 1, state)?;
        } else if metadata.is_file() {
            state.file_count += 1;
            state.total_bytes = state
                .total_bytes
                .checked_add(metadata.len())
                .ok_or_else(|| anyhow::anyhow!("plugin source size overflow"))?;
            ensure!(
                state.total_bytes <= MAX_PLUGIN_CONTENT_SIZE,
                "plugin source content is too large: exceeds {MAX_PLUGIN_CONTENT_SIZE} bytes"
            );
            state.entries.push((
                relative_path.clone(),
                relative_path.to_string_lossy().replace('\\', "/"),
                metadata.len(),
            ));
        } else {
            bail!("plugin source contains an unsupported filesystem entry");
        }
    }
    Ok(())
}

fn hash_tree(root: &Path) -> Result<String> {
    let root_metadata = fs::symlink_metadata(root)?;
    ensure!(
        root_metadata.is_dir() && !root_metadata.file_type().is_symlink(),
        "expected a non-symlink plugin source directory"
    );
    let root_directory = open_root_directory(root)?;
    hash_tree_directory(&root_directory)
}

fn hash_tree_directory(root_directory: &CapabilityDir) -> Result<String> {
    hash_tree_directory_with_capture(root_directory, None, None).map(|(hash, _, _)| hash)
}

fn hash_tree_directory_with_capture(
    root_directory: &CapabilityDir,
    capture_prefix: Option<&Path>,
    mut capture_budget: Option<&mut PluginAuditCaptureBudget>,
) -> Result<(String, Option<String>, PluginAuditFiles)> {
    ensure!(
        capture_prefix.is_none() || capture_budget.is_some(),
        "plugin audit capture requires a capture budget"
    );
    let mut state = PluginTreeState::default();
    collect_plugin_tree_entries(root_directory, Path::new(""), 0, &mut state)?;
    state.entries.sort_by(|left, right| left.1.cmp(&right.1));
    ensure!(
        state
            .entries
            .windows(2)
            .all(|entries| entries[0].1 != entries[1].1),
        "plugin source contains ambiguous normalized file paths"
    );

    let mut hasher = Sha256::new();
    let mut plugin_hasher = capture_prefix.map(|_| Sha256::new());
    let mut captured_files = PluginAuditFiles::default();
    for (relative_path, portable_path, expected_size) in state.entries {
        let plugin_relative_path = capture_prefix.and_then(|prefix| {
            relative_path
                .strip_prefix(prefix)
                .ok()
                .filter(|path| !path.as_os_str().is_empty())
                .map(Path::to_path_buf)
        });
        let audit_record = if let (Some(path), Some(budget)) =
            (plugin_relative_path.as_ref(), capture_budget.as_deref_mut())
        {
            captured_files.files_discovered += 1;
            if budget.files_remaining == 0 {
                captured_files.files_omitted += 1;
                if !budget.file_limit_error_emitted {
                    captured_files.file_limit_error_path = Some(path.clone());
                    budget.file_limit_error_emitted = true;
                }
                None
            } else {
                budget.files_remaining -= 1;
                let skip_reason = if path.components().count() > DEFAULT_MAX_TRAVERSAL_DEPTH {
                    Some(ScanErrorCode::MaxDepthExceeded)
                } else if expected_size > DEFAULT_MAX_FILE_SIZE as u64 {
                    Some(ScanErrorCode::MaxFileSizeExceeded)
                } else if expected_size > budget.content_bytes_remaining {
                    Some(ScanErrorCode::MaxContentSizeExceeded)
                } else {
                    budget.content_bytes_remaining -= expected_size;
                    None
                };
                Some((path.clone(), skip_reason))
            }
        } else {
            None
        };

        hasher.update(portable_path.as_bytes());
        hasher.update([0]);
        hasher.update(expected_size.to_be_bytes());
        if let (Some(plugin_hasher), Some(path)) =
            (plugin_hasher.as_mut(), plugin_relative_path.as_ref())
        {
            plugin_hasher.update(path.to_string_lossy().replace('\\', "/").as_bytes());
            plugin_hasher.update([0]);
            plugin_hasher.update(expected_size.to_be_bytes());
        }

        let file = open_plugin_file_for_hash(root_directory, &relative_path, expected_size)?;
        let mut reader = file.take(expected_size.saturating_add(1));
        let should_capture = audit_record
            .as_ref()
            .is_some_and(|(_, skip_reason)| skip_reason.is_none());
        let mut content = should_capture.then(|| Vec::with_capacity(expected_size as usize));
        let mut bytes_read_total = 0u64;
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let bytes_read = reader.read(&mut buffer).with_context(|| {
                format!(
                    "failed to read plugin source file: {}",
                    relative_path.display()
                )
            })?;
            if bytes_read == 0 {
                break;
            }
            bytes_read_total += bytes_read as u64;
            ensure!(
                bytes_read_total <= expected_size,
                "plugin source file changed during hashing"
            );
            hasher.update(&buffer[..bytes_read]);
            if let Some(plugin_hasher) = plugin_hasher.as_mut()
                && plugin_relative_path.is_some()
            {
                plugin_hasher.update(&buffer[..bytes_read]);
            }
            if let Some(content) = content.as_mut() {
                content.extend_from_slice(&buffer[..bytes_read]);
            }
        }
        ensure!(
            bytes_read_total == expected_size,
            "plugin source file changed during hashing"
        );
        if let Some((path, skip_reason)) = audit_record {
            captured_files.entries.push(PluginAuditFile {
                path,
                size: expected_size,
                content,
                skip_reason,
            });
        }
    }
    let plugin_hash = plugin_hasher.map(|hasher| format_digest(hasher.finalize()));
    Ok((
        format_digest(hasher.finalize()),
        plugin_hash,
        captured_files,
    ))
}

fn format_digest(digest: impl AsRef<[u8]>) -> String {
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

async fn resolve_git_reference(repository: &str, reference: &str) -> Result<String> {
    ensure!(
        !reference.trim().eq_ignore_ascii_case("HEAD"),
        "Git reference HEAD is not allowed; use a branch, tag, or full commit SHA"
    );
    if reference.len() == 40 && reference.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Ok(reference.to_ascii_lowercase());
    }
    let github = github_repo_parts(repository)?;
    let endpoint = format!(
        "https://api.github.com/repos/{}/{}/commits/{}",
        github.0,
        github.1,
        urlencoding::encode(reference)
    );
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent("agentsync-plugin-resolver")
        .build()
        .context("failed to create GitHub API client")?;
    let mut request = client.get(endpoint);
    if let Ok(token) = std::env::var("GITHUB_TOKEN") {
        request = request.bearer_auth(token);
    }
    let response: Value = request
        .send()
        .await
        .context("failed to resolve Git reference")?
        .error_for_status()
        .context("Git reference resolution failed")?
        .json()
        .await
        .context("invalid GitHub commit response")?;
    let sha = response
        .get("sha")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("GitHub commit response did not contain a SHA"))?;
    validate_commit(sha)?;
    Ok(sha.to_ascii_lowercase())
}

fn github_archive_url(repository: &str, commit: &str) -> Result<String> {
    let (owner, repo) = github_repo_parts(repository)?;
    validate_commit(commit)?;
    Ok(format!(
        "https://github.com/{owner}/{repo}/archive/{commit}.zip"
    ))
}

fn github_repo_parts(repository: &str) -> Result<(String, String)> {
    let parsed = url::Url::parse(repository).context("invalid Git repository URL")?;
    ensure!(parsed.scheme() == "https", "Git repository must use HTTPS");
    ensure!(
        parsed.host_str() == Some("github.com"),
        "only GitHub repositories are supported in this MVP"
    );
    let segments = parsed
        .path_segments()
        .map(|segments| segments.collect::<Vec<_>>())
        .unwrap_or_default();
    ensure!(
        segments.len() == 2,
        "GitHub repository URL must be https://github.com/<owner>/<repo>"
    );
    let repo = segments[1].trim_end_matches(".git");
    validate_identifier("GitHub owner", segments[0])?;
    validate_identifier("GitHub repository", repo)?;
    Ok((segments[0].to_string(), repo.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn lockfile_round_trip_is_deterministic() {
        let mut lock = PluginLock::default();
        let plugin = sample_locked_plugin("internal", "engineering");
        lock.plugins.insert(plugin.key(), plugin);
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("plugins.lock.toml");
        lock.save_atomic(&path).unwrap();
        let first = fs::read_to_string(&path).unwrap();
        let loaded = PluginLock::load(&path).unwrap();
        loaded.save_atomic(&path).unwrap();
        assert_eq!(first, fs::read_to_string(path).unwrap());
    }

    #[test]
    fn lockfile_loader_supports_regular_nested_paths() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("nested/plugins.lock.toml");
        PluginLock::default().save_atomic(&path).unwrap();

        assert_eq!(PluginLock::load(&path).unwrap(), PluginLock::default());
    }

    #[cfg(unix)]
    #[test]
    fn lockfile_loader_rejects_a_symlinked_parent_component() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new().unwrap();
        let trusted = temp.path().join("trusted");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&trusted).unwrap();
        fs::create_dir_all(&outside).unwrap();
        PluginLock::default()
            .save_atomic(&outside.join("plugins.lock.toml"))
            .unwrap();
        symlink(&outside, trusted.join("nested")).unwrap();

        assert!(PluginLock::load(&trusted.join("nested/plugins.lock.toml")).is_err());
    }

    #[test]
    fn lockfile_loader_enforces_a_read_limit() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("plugins.lock.toml");
        let file = fs::File::create(&path).unwrap();
        file.set_len(MAX_PLUGIN_LOCKFILE_SIZE + 1).unwrap();

        assert!(PluginLock::load(&path).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn plugin_hash_reader_rejects_symlink_files() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new().unwrap();
        fs::create_dir(temp.path().join("source")).unwrap();
        fs::write(temp.path().join("outside.txt"), b"outside data").unwrap();
        symlink(
            temp.path().join("outside.txt"),
            temp.path().join("source/link.txt"),
        )
        .unwrap();

        assert!(read_plugin_file_for_hash(temp.path(), Path::new("source/link.txt")).is_err());
    }

    #[test]
    fn plugin_hash_tree_caps_directory_entries() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().join("source");
        fs::create_dir(&root).unwrap();
        for index in 0..10_001 {
            fs::create_dir(root.join(format!("dir-{index:05}"))).unwrap();
        }

        assert!(hash_tree(&root).is_err());
    }

    #[test]
    fn plugin_hash_tree_caps_directory_depth() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().join("source");
        fs::create_dir(&root).unwrap();
        let mut path = root.clone();
        for _ in 0..65 {
            path.push("d");
            fs::create_dir(&path).unwrap();
        }

        assert!(hash_tree(&root).is_err());
    }

    #[test]
    fn plugin_mcp_validation_rejects_opaque_secrets_before_lock_hashing() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().join("source");
        fs::create_dir(&root).unwrap();
        let mcp_path = root.join(".mcp.json");
        let write_mcp = |argument: &str, auth: &str| {
            let declaration = serde_json::json!({
                "mcpServers": {
                    "remote": {
                        "command": "fixture-mcp",
                        "args": ["--token", argument],
                        "url": format!("https://example.invalid/mcp?auth={auth}")
                    }
                }
            });
            fs::write(&mcp_path, serde_json::to_vec(&declaration).unwrap()).unwrap();
        };

        write_mcp("PLUGIN_HASH_ARG_CANARY", "${PLUGIN_AUTH_REFERENCE}");
        let argument_error = read_plugin_mcp(&root).unwrap_err().to_string();
        assert!(!argument_error.contains("PLUGIN_HASH_ARG_CANARY"));

        write_mcp("${PLUGIN_TOKEN_REFERENCE}", "PLUGIN_HASH_URL_CANARY");
        let url_error = read_plugin_mcp(&root).unwrap_err().to_string();
        assert!(!url_error.contains("PLUGIN_HASH_URL_CANARY"));

        write_mcp(
            "${PLUGIN_TOKEN_REFERENCE}",
            "PLUGIN_HASH_URL_CANARY${OPTIONAL_SUFFIX}",
        );
        let url_error = read_plugin_mcp(&root).unwrap_err().to_string();
        assert!(!url_error.contains("PLUGIN_HASH_URL_CANARY"));

        write_mcp(
            "${PLUGIN_TOKEN_REFERENCE}",
            "LITERAL${PLUGIN_AUTH_REFERENCE}",
        );
        assert!(read_plugin_mcp(&root).is_err());

        write_mcp("${PLUGIN_TOKEN_REFERENCE}", "${PLUGIN_AUTH_REFERENCE}");
        assert!(read_plugin_mcp(&root).is_ok());

        write_mcp(
            "${PLUGIN_TOKEN_REFERENCE}",
            "%24%7BPLUGIN_AUTH_REFERENCE%7D",
        );
        assert!(read_plugin_mcp(&root).is_ok());
    }

    #[test]
    fn plugin_mcp_validation_error_does_not_include_sensitive_key_or_value() {
        let server = McpServerConfig {
            command: None,
            args: Vec::new(),
            env: BTreeMap::from([(
                "PLUGIN_VALIDATION_SECRET_KEY".into(),
                "PLUGIN_VALIDATION_SECRET_CANARY".into(),
            )]),
            url: None,
            headers: BTreeMap::new(),
            transport_type: None,
            disabled: false,
        };

        let error = validate_plugin_mcp_server("fixture", &server)
            .unwrap_err()
            .to_string();

        assert!(!error.contains("PLUGIN_VALIDATION_SECRET_KEY"));
        assert!(!error.contains("PLUGIN_VALIDATION_SECRET_CANARY"));
    }

    #[cfg(unix)]
    #[test]
    fn skill_discovery_rejects_a_symlinked_skills_directory() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new().unwrap();
        let plugin = temp.path().join("plugin");
        let external = temp.path().join("external-skills");
        fs::create_dir_all(&plugin).unwrap();
        fs::create_dir_all(external.join("review")).unwrap();
        fs::write(external.join("review/SKILL.md"), "name: review\n").unwrap();
        symlink(&external, plugin.join("skills")).unwrap();

        let error = discover_skills(&plugin).unwrap_err();
        assert!(format!("{error:#}").contains("failed to open plugin skills directory"));
        assert!(!format!("{error:#}").contains(plugin.to_str().unwrap()));
    }

    #[tokio::test]
    async fn mutable_git_reference_resolves_to_a_commit_shape() {
        assert_eq!(
            resolve_git_reference(
                "https://github.com/example/repo",
                "0123456789abcdef0123456789abcdef01234567"
            )
            .await
            .unwrap(),
            "0123456789abcdef0123456789abcdef01234567"
        );
        assert!(
            resolve_git_reference("https://gitlab.com/example/repo", "main")
                .await
                .is_err()
        );
        assert!(
            resolve_git_reference("https://github.com/example/repo", "HEAD")
                .await
                .is_err()
        );
    }

    #[test]
    fn apply_requires_a_local_snapshot_for_locked_git_sources() {
        let temp = TempDir::new().unwrap();
        let agents = temp.path().join(".agents");
        fs::create_dir_all(&agents).unwrap();
        let config_path = agents.join("agentsync.toml");
        let selection = PluginSelection {
            marketplace: "internal".to_string(),
            plugin: "engineering".to_string(),
        };
        let config = PluginsConfig {
            enabled: true,
            lockfile: "plugins.lock.toml".to_string(),
            marketplaces: BTreeMap::new(),
            allowed_mcp: Vec::new(),
            skill_subsets: BTreeMap::new(),
            selections: vec![selection.clone()],
        };
        let manager = PluginManager::new(temp.path().to_path_buf(), config_path, config);
        let mut plugin = sample_locked_plugin(&selection.marketplace, &selection.plugin);
        plugin.source.kind = LockedSourceKind::Git;
        plugin.source.location = "https://github.com/example/repo".to_string();
        plugin.source.revision = "0123456789abcdef0123456789abcdef01234567".to_string();
        plugin.provenance.resolved_revision = plugin.source.revision.clone();
        let mut lock = PluginLock::default();
        lock.plugins.insert(plugin.key(), plugin);
        lock.save_atomic(&manager.lock_path().unwrap()).unwrap();

        let error = manager
            .apply(true)
            .expect_err("apply must not fetch a Git source");
        let message = error.to_string();
        assert!(
            message.contains("offline Git plugin source snapshot"),
            "{message}"
        );
        assert!(
            message.contains("plugin restore"),
            "missing-cache errors must name restore, got: {message}"
        );
        assert!(
            !message.contains("plugin update"),
            "missing-cache errors must not recommend update, got: {message}"
        );
    }

    #[test]
    fn git_snapshot_read_rejects_symlink_root() {
        let temp = TempDir::new().unwrap();
        let agents = temp.path().join(".agents");
        fs::create_dir_all(&agents).unwrap();
        let config_path = agents.join("agentsync.toml");
        let selection = PluginSelection {
            marketplace: "internal".to_string(),
            plugin: "engineering".to_string(),
        };
        let config = PluginsConfig {
            enabled: true,
            lockfile: "plugins.lock.toml".to_string(),
            marketplaces: BTreeMap::new(),
            allowed_mcp: Vec::new(),
            skill_subsets: BTreeMap::new(),
            selections: vec![selection.clone()],
        };
        let manager = PluginManager::new(temp.path().to_path_buf(), config_path, config);
        let mut plugin = sample_locked_plugin(&selection.marketplace, &selection.plugin);
        plugin.source.kind = LockedSourceKind::Git;
        plugin.source.location = "https://github.com/example/repo".to_string();
        plugin.source.revision = "0123456789abcdef0123456789abcdef01234567".to_string();
        plugin.provenance.resolved_revision = plugin.source.revision.clone();
        let mut lock = PluginLock::default();
        lock.plugins.insert(plugin.key(), plugin.clone());
        lock.save_atomic(&manager.lock_path().unwrap()).unwrap();

        let destination = manager.git_source_cache_path(&plugin.source).unwrap();
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        let target = temp.path().join("outside-snapshot");
        fs::create_dir_all(&target).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&target, &destination).unwrap();
            let error = manager
                .apply(true)
                .expect_err("symlinked Git snapshot must be rejected");
            assert!(error.to_string().contains("symlink"), "got: {}", error);
        }
    }

    fn marketplace_fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/plugin-marketplace")
    }

    fn copy_tree(source: &Path, target: &Path) {
        fs::create_dir_all(target).unwrap();
        for entry in fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            let source_path = entry.path();
            let target_path = target.join(entry.file_name());
            if source_path.is_dir() {
                copy_tree(&source_path, &target_path);
            } else {
                fs::create_dir_all(target_path.parent().unwrap()).unwrap();
                fs::copy(source_path, target_path).unwrap();
            }
        }
    }

    fn git_locked_manager(
        fetcher_root: PathBuf,
    ) -> (TempDir, PluginManager, PluginSelection, PathBuf, PathBuf) {
        let project = TempDir::new().unwrap();
        let agents = project.path().join(".agents");
        fs::create_dir_all(&agents).unwrap();
        let config_path = agents.join("agentsync.toml");
        let config_body = r#"
[plugins]
enabled = true
lockfile = "plugins.lock.toml"

[plugins.marketplaces.internal]
source = "https://github.com/other/repo"
reference = "main"

[[plugins.selections]]
marketplace = "internal"
plugin = "engineering"
"#;
        fs::write(&config_path, config_body).unwrap();
        let selection = PluginSelection {
            marketplace: "internal".to_string(),
            plugin: "engineering".to_string(),
        };
        let discovered = discover_plugin(&fetcher_root, "internal", "engineering").unwrap();
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let locked = discovered
            .to_locked_plugin(
                "internal",
                "engineering",
                &ResolvedMarketplaceSource {
                    root: fetcher_root.clone(),
                    locked_source: LockedSource {
                        kind: LockedSourceKind::Git,
                        location: "https://github.com/example/repo".to_string(),
                        revision: sha.to_string(),
                    },
                    temp: None,
                },
            )
            .unwrap();
        let config = PluginsConfig {
            enabled: true,
            lockfile: "plugins.lock.toml".to_string(),
            marketplaces: BTreeMap::from([(
                "internal".to_string(),
                MarketplaceConfig {
                    source: "https://github.com/other/repo".to_string(),
                    reference: Some("main".to_string()),
                },
            )]),
            allowed_mcp: Vec::new(),
            skill_subsets: BTreeMap::new(),
            selections: vec![selection.clone()],
        };
        let fixture = fetcher_root.clone();
        let manager = PluginManager::new(project.path().to_path_buf(), config_path.clone(), config)
            .with_git_snapshot_fetcher(move |_source| {
                let temp = TempDir::new()?;
                copy_tree(&fixture, temp.path());
                Ok(temp)
            });
        let mut lock = PluginLock::default();
        lock.plugins.insert(locked.key(), locked);
        lock.save_atomic(&manager.lock_path().unwrap()).unwrap();
        (
            project,
            manager,
            selection,
            config_path,
            agents.join("plugins.lock.toml"),
        )
    }

    #[test]
    fn restore_fetches_locked_sha_without_writing_lock_or_config() {
        let fixture = marketplace_fixture();
        let (project, manager, selection, config_path, lock_path) = git_locked_manager(fixture);
        let config_before = fs::read(&config_path).unwrap();
        let lock_before = fs::read(&lock_path).unwrap();

        let first = manager.restore(Some(&selection)).unwrap();
        assert_eq!(first.created, 1);
        assert_eq!(first.updated, 0);
        assert_eq!(first.skipped, 0);

        let second = manager.restore(Some(&selection)).unwrap();
        assert_eq!(second.created, 0);
        assert_eq!(second.updated, 0);
        assert_eq!(second.skipped, 1);

        assert_eq!(fs::read(&config_path).unwrap(), config_before);
        assert_eq!(fs::read(&lock_path).unwrap(), lock_before);
        let lock = PluginLock::load(&lock_path).unwrap();
        let locked = lock.plugins.get("internal/engineering").unwrap();
        assert!(
            manager
                .git_source_cache_path(&locked.source)
                .unwrap()
                .join(".agents/plugins/marketplace.json")
                .is_file()
        );
        let _ = project;
    }

    #[test]
    fn restore_uses_lock_location_not_config_marketplace_source() {
        let fixture = marketplace_fixture();
        let (_project, manager, selection, _, lock_path) = git_locked_manager(fixture);
        let fetched = std::sync::Arc::new(std::sync::Mutex::new(None));
        let fixture = marketplace_fixture();
        let config = manager.config.clone();
        let manager = PluginManager::new(
            manager.project_root.clone(),
            manager.config_path.clone(),
            config,
        )
        .with_git_snapshot_fetcher({
            let captured = fetched.clone();
            move |source| {
                *captured.lock().unwrap() = Some(source.location.clone());
                let temp = TempDir::new()?;
                copy_tree(&fixture, temp.path());
                Ok(temp)
            }
        });
        manager.restore(Some(&selection)).unwrap();
        let lock = PluginLock::load(&lock_path).unwrap();
        assert_eq!(
            lock.plugins["internal/engineering"].source.location,
            "https://github.com/example/repo"
        );
        assert_eq!(
            fetched.lock().unwrap().as_deref(),
            Some("https://github.com/example/repo")
        );
    }

    #[test]
    fn apply_restores_missing_git_snapshot_without_changing_lock() {
        let fixture = marketplace_fixture();
        let (_project, manager, _, config_path, lock_path) = git_locked_manager(fixture);
        let config_before = fs::read(&config_path).unwrap();
        let lock_before = fs::read(&lock_path).unwrap();

        let result = manager.apply(false).unwrap();
        assert!(result.created > 0 || result.updated > 0);
        assert_eq!(fs::read(&config_path).unwrap(), config_before);
        assert_eq!(fs::read(&lock_path).unwrap(), lock_before);
        assert!(
            manager
                .project_root
                .join(".agents/skills/review/SKILL.md")
                .is_file()
        );
    }

    #[test]
    fn apply_offline_does_not_restore_missing_snapshot() {
        let fixture = marketplace_fixture();
        let (_project, manager, _, config_path, lock_path) = git_locked_manager(fixture);
        let lock_before = fs::read(&lock_path).unwrap();
        let config_before = fs::read(&config_path).unwrap();
        let error = manager
            .apply_with(PluginApplyMode {
                dry_run: false,
                offline: true,
            })
            .expect_err("offline apply must not restore");
        let message = error.to_string();
        assert!(message.contains("plugin restore"), "{message}");
        assert!(!message.contains("plugin update"), "{message}");
        assert_eq!(fs::read(&lock_path).unwrap(), lock_before);
        assert_eq!(fs::read(&config_path).unwrap(), config_before);
    }

    #[test]
    fn stale_plugin_mcp_approval_fails_before_snapshot_restore() {
        let fixture = marketplace_fixture();
        let (_project, manager, _, _, _) = git_locked_manager(fixture);
        let mut config = manager.config.clone();
        config.allowed_mcp = vec!["plugin/internal/engineering/missing".to_string()];
        let fetched = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let observed = fetched.clone();
        let manager = PluginManager::new(
            manager.project_root.clone(),
            manager.config_path.clone(),
            config,
        )
        .with_git_snapshot_fetcher(move |_source| {
            observed.store(true, std::sync::atomic::Ordering::SeqCst);
            bail!("fetch must not run for stale approval")
        });
        let apply_error = manager.apply(false).expect_err("stale approval must fail");
        assert!(apply_error.to_string().contains("stale or unknown"));
        let status_error = manager
            .status_report()
            .expect_err("stale approval must fail in status");
        assert!(status_error.to_string().contains("stale"));
        assert!(!fetched.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn apply_does_not_repair_invalid_snapshot_but_restore_does() {
        let fixture = marketplace_fixture();
        let (_project, manager, selection, _, lock_path) = git_locked_manager(fixture.clone());
        let lock = PluginLock::load(&lock_path).unwrap();
        let locked = lock.plugins["internal/engineering"].clone();
        let destination = manager.git_source_cache_path(&locked.source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::write(destination.join("junk"), "corrupt").unwrap();

        manager
            .apply(false)
            .expect_err("apply must not repair invalid snapshots");

        let repaired = manager.restore(Some(&selection)).unwrap();
        assert_eq!(repaired.updated, 1);
        assert_eq!(repaired.created, 0);
        assert_eq!(repaired.skipped, 0);
        assert!(
            destination
                .join(".agents/plugins/marketplace.json")
                .is_file()
        );
    }

    #[test]
    fn git_snapshot_write_rejects_symlinked_cache_parent() {
        let fixture = marketplace_fixture();
        let (_project, manager, selection, _, _) = git_locked_manager(fixture);
        let lock = manager.load_lock().unwrap();
        let locked = lock.plugins["internal/engineering"].clone();
        let destination = manager.git_source_cache_path(&locked.source).unwrap();
        let parent = destination.parent().unwrap();
        let outside = manager.project_root.join("outside-cache");
        fs::create_dir_all(&outside).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, parent).unwrap();
            let error = manager
                .restore(Some(&selection))
                .expect_err("symlinked cache parent must be rejected");
            assert!(error.to_string().contains("symlink"), "got: {error}");
        }
    }

    #[test]
    fn allowed_mcp_validation_rejects_malformed_duplicate_and_wildcard_entries() {
        let config = PluginsConfig {
            allowed_mcp: vec!["plugin/internal/engineering/safe-fixture".to_string()],
            ..PluginsConfig::default()
        };
        assert!(config.validate().is_ok());

        let duplicate = PluginsConfig {
            allowed_mcp: vec![
                "plugin/internal/engineering/safe-fixture".to_string(),
                "plugin/internal/engineering/safe-fixture".to_string(),
            ],
            ..PluginsConfig::default()
        };
        assert!(duplicate.validate().is_err());

        for invalid in [
            "plugin/internal/engineering",
            "plugin/internal/engineering/*",
            "plugin/internal/engineering/safe-fixture/extra",
            "plugins/internal/engineering/safe-fixture",
            "plugin/internal/engineering/safe_fixture?",
        ] {
            let invalid_config = PluginsConfig {
                allowed_mcp: vec![invalid.to_string()],
                ..PluginsConfig::default()
            };
            assert!(
                invalid_config.validate().is_err(),
                "accepted invalid approval: {invalid}"
            );
        }
    }

    #[test]
    fn status_report_returns_empty_when_plugins_are_disabled_or_unselected() {
        let temp = TempDir::new().unwrap();
        let config_path = temp.path().join(".agents/agentsync.toml");
        let disabled = PluginManager::new(
            temp.path().to_path_buf(),
            config_path.clone(),
            PluginsConfig::default(),
        );
        assert_eq!(disabled.status_report().unwrap().status, "ok");

        let config = PluginsConfig {
            enabled: true,
            ..PluginsConfig::default()
        };
        let unselected = PluginManager::new(temp.path().to_path_buf(), config_path, config);
        assert!(unselected.status_report().unwrap().servers.is_empty());
    }

    #[test]
    fn audit_snapshot_inventory_rejects_too_many_selected_plugins_before_lock_access() {
        let temp = TempDir::new().unwrap();
        let config_path = temp.path().join(".agents/agentsync.toml");
        let selections = (0..=MAX_PLUGIN_AUDIT_TARGETS)
            .map(|index| PluginSelection {
                marketplace: "internal".to_string(),
                plugin: format!("fixture-{index}"),
            })
            .collect();
        let config = PluginsConfig {
            enabled: true,
            marketplaces: BTreeMap::from([(
                "internal".to_string(),
                MarketplaceConfig {
                    source: "../marketplace".to_string(),
                    reference: None,
                },
            )]),
            selections,
            ..PluginsConfig::default()
        };
        let manager = PluginManager::new(temp.path().to_path_buf(), config_path, config);

        let error = manager.inspect_audit_snapshots_read_only(None).unwrap_err();

        assert!(error.to_string().contains("inventory exceeds"));

        let status_error = manager.inspect_status_report_read_only().unwrap_err();
        assert!(status_error.to_string().contains("inventory exceeds"));
    }

    #[test]
    fn status_report_covers_git_pending_and_raw_server_declaration() {
        let fixture = marketplace_fixture();
        let (_project, manager, selection, _, _) = git_locked_manager(fixture);
        manager.restore(Some(&selection)).unwrap();

        let report = manager.status_report().unwrap();
        assert_eq!(report.status, "ok");
        assert_eq!(report.skills, 1);
        assert_eq!(report.servers.len(), 1);
        assert!(matches!(
            report.servers[0].approval,
            PluginMcpApproval::Pending
        ));
        assert_eq!(
            report.servers[0].server.command.as_deref(),
            Some("/bin/false")
        );
        assert_eq!(report.servers[0].server.env["FIXTURE"], "true");
    }

    #[cfg(unix)]
    #[test]
    fn status_report_rejects_symlinked_skills_before_discovery() {
        use std::os::unix::fs::symlink;

        let fixture = marketplace_fixture();
        let (project, manager, selection, _, _) = git_locked_manager(fixture);
        manager.restore(Some(&selection)).unwrap();
        let lock = PluginLock::load(&manager.lock_path().unwrap()).unwrap();
        let locked = lock.plugins.get(&selection.key()).unwrap();
        let snapshot = manager.git_source_cache_path(&locked.source).unwrap();
        let skills = snapshot.join("plugins/engineering/skills");
        let external = project.path().join("outside-skills");
        fs::remove_dir_all(&skills).unwrap();
        fs::create_dir_all(external.join("review")).unwrap();
        fs::write(
            external.join("review/SKILL.md"),
            "api_key: OUTSIDE_CANARY\n",
        )
        .unwrap();
        symlink(&external, &skills).unwrap();

        let error = manager.inspect_status_report_read_only().unwrap_err();
        let error_message = format!("{error:#}").to_ascii_lowercase();

        assert!(
            error_message.contains("not a directory") || error_message.contains("symlink"),
            "{error:#}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn status_report_rejects_symlinked_local_source_ancestors() {
        use std::os::unix::fs::symlink;

        let project = TempDir::new().unwrap();
        let source_root = project.path().join("external/marketplace");
        copy_tree(&marketplace_fixture(), &source_root);
        std::fs::create_dir_all(project.path().join(".agents")).unwrap();
        symlink(
            project.path().join("external"),
            project.path().join("marketplace-link"),
        )
        .unwrap();
        let config_path = project.path().join(".agents/agentsync.toml");
        fs::write(
            &config_path,
            r#"
[plugins]
enabled = true
lockfile = "plugins.lock.toml"

[plugins.marketplaces.internal]
source = "../marketplace-link/marketplace"
reference = "main"

[[plugins.selections]]
marketplace = "internal"
plugin = "engineering"
"#,
        )
        .unwrap();
        let config = PluginsConfig {
            enabled: true,
            lockfile: "plugins.lock.toml".to_string(),
            marketplaces: BTreeMap::from([(
                "internal".to_string(),
                MarketplaceConfig {
                    source: "../marketplace-link/marketplace".to_string(),
                    reference: Some("main".to_string()),
                },
            )]),
            allowed_mcp: Vec::new(),
            skill_subsets: BTreeMap::new(),
            selections: vec![PluginSelection {
                marketplace: "internal".to_string(),
                plugin: "engineering".to_string(),
            }],
        };
        let manager = PluginManager::new(project.path().to_path_buf(), config_path, config);
        let add_error = manager
            .add(&PluginSelection {
                marketplace: "internal".to_string(),
                plugin: "engineering".to_string(),
            })
            .unwrap_err();
        assert!(format!("{add_error:#}").contains("local plugin source contains a symlink"));

        let crafted_source = ResolvedMarketplaceSource {
            root: source_root.clone(),
            locked_source: LockedSource {
                kind: LockedSourceKind::Local,
                location: "../marketplace-link/marketplace".to_string(),
                revision: format!("local:{}", hash_tree(&source_root).unwrap()),
            },
            temp: None,
        };
        let discovered = discover_plugin(&source_root, "internal", "engineering").unwrap();
        let locked = discovered
            .to_locked_plugin("internal", "engineering", &crafted_source)
            .unwrap();
        let mut lock = PluginLock::default();
        lock.plugins
            .insert("internal/engineering".to_string(), locked);
        lock.save_atomic(&manager.lock_path().unwrap()).unwrap();

        let error = manager.inspect_status_report_read_only().unwrap_err();

        assert!(format!("{error:#}").contains("local plugin source contains a symlink"));
    }

    #[test]
    fn audit_snapshots_reject_local_plugin_sources_outside_project_root() {
        let temp = TempDir::new().unwrap();
        let project_root = temp.path().join("project");
        let source_root = temp.path().join("outside");
        copy_tree(&marketplace_fixture(), &source_root);
        let config_path = project_root.join(".agents/agentsync.toml");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();
        fs::write(
            &config_path,
            r#"
[plugins]
enabled = true
lockfile = "plugins.lock.toml"

[plugins.marketplaces.internal]
source = "../../outside"
reference = "main"

[[plugins.selections]]
marketplace = "internal"
plugin = "engineering"
"#,
        )
        .unwrap();
        let selection = PluginSelection {
            marketplace: "internal".to_string(),
            plugin: "engineering".to_string(),
        };
        let config = PluginsConfig {
            enabled: true,
            lockfile: "plugins.lock.toml".to_string(),
            marketplaces: BTreeMap::from([(
                "internal".to_string(),
                MarketplaceConfig {
                    source: "../../outside".to_string(),
                    reference: Some("main".to_string()),
                },
            )]),
            allowed_mcp: Vec::new(),
            skill_subsets: BTreeMap::new(),
            selections: vec![selection.clone()],
        };
        let manager = PluginManager::new(project_root, config_path, config);
        let add_error = manager.add(&selection).unwrap_err();
        assert!(format!("{add_error:#}").contains("project boundary"));

        let crafted_source = ResolvedMarketplaceSource {
            root: source_root.clone(),
            locked_source: LockedSource {
                kind: LockedSourceKind::Local,
                location: "../../outside".to_string(),
                revision: format!("local:{}", hash_tree(&source_root).unwrap()),
            },
            temp: None,
        };
        let discovered = discover_plugin(&source_root, "internal", "engineering").unwrap();
        let locked = discovered
            .to_locked_plugin("internal", "engineering", &crafted_source)
            .unwrap();
        let mut lock = PluginLock::default();
        lock.plugins
            .insert("internal/engineering".to_string(), locked);
        lock.save_atomic(&manager.lock_path().unwrap()).unwrap();

        let error = manager.inspect_audit_snapshots_read_only(None).unwrap_err();

        assert!(format!("{error:#}").contains("project boundary"));
    }

    #[test]
    fn stale_approvals_fail_before_lock_or_snapshot_access() {
        let temp = TempDir::new().unwrap();
        let config_path = temp.path().join(".agents/agentsync.toml");
        let config = PluginsConfig {
            enabled: true,
            allowed_mcp: vec!["plugin/internal/engineering/safe-fixture".to_string()],
            ..PluginsConfig::default()
        };
        let manager = PluginManager::new(temp.path().to_path_buf(), config_path, config);

        assert!(
            manager
                .status_report()
                .unwrap_err()
                .to_string()
                .contains("stale")
        );
        assert!(
            manager
                .apply(false)
                .unwrap_err()
                .to_string()
                .contains("stale")
        );
    }

    #[test]
    fn status_report_covers_allowed_server_declaration() {
        let fixture = marketplace_fixture();
        let (_project, mut manager, selection, _, _) = git_locked_manager(fixture);
        manager.config.allowed_mcp = vec!["plugin/internal/engineering/safe-fixture".to_string()];
        manager.restore(Some(&selection)).unwrap();
        let report = manager.status_report().unwrap();
        assert!(matches!(
            report.servers[0].approval,
            PluginMcpApproval::Allowed
        ));
    }

    #[test]
    fn snapshot_status_validation_rejects_each_locked_drift_kind() {
        let root = marketplace_fixture();
        let source = ResolvedMarketplaceSource {
            root: root.clone(),
            locked_source: LockedSource {
                kind: LockedSourceKind::Local,
                location: "../marketplace".to_string(),
                revision: "local:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                    .to_string(),
            },
            temp: None,
        };
        let discovered = discover_plugin(&root, "internal", "engineering").unwrap();
        let locked = discovered
            .to_locked_plugin("internal", "engineering", &source)
            .unwrap();

        let mut content_drift = locked.clone();
        content_drift.content_sha256 = "f".repeat(64);
        assert!(ensure_snapshot_discovery_matches_lock(&discovered, &content_drift).is_err());

        let mut unsupported = discover_plugin(&root, "internal", "engineering").unwrap();
        unsupported.unsupported_components.push("hooks".to_string());
        assert!(ensure_snapshot_discovery_matches_lock(&unsupported, &locked).is_err());

        let mut mcp_drift = locked.clone();
        mcp_drift.mcp_servers.push("different".to_string());
        assert!(ensure_snapshot_discovery_matches_lock(&discovered, &mcp_drift).is_err());

        let mut skill_set_drift = locked.clone();
        skill_set_drift.skills.clear();
        assert!(ensure_snapshot_discovery_matches_lock(&discovered, &skill_set_drift).is_err());

        let mut skill_content_drift = locked;
        skill_content_drift.skills[0].content_sha256 = "f".repeat(64);
        assert!(ensure_snapshot_discovery_matches_lock(&discovered, &skill_content_drift).is_err());
    }

    #[test]
    fn snapshot_discovery_requires_locked_provenance_paths() {
        let root = marketplace_fixture();
        let source = ResolvedMarketplaceSource {
            root: root.clone(),
            locked_source: LockedSource {
                kind: LockedSourceKind::Local,
                location: "../marketplace".to_string(),
                revision: "local:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                    .to_string(),
            },
            temp: None,
        };
        let discovered = discover_plugin(&root, "internal", "engineering").unwrap();
        let locked = discovered
            .to_locked_plugin("internal", "engineering", &source)
            .unwrap();

        assert!(ensure_snapshot_discovery_matches_lock(&discovered, &locked).is_ok());

        let mut different_plugin_path = locked.clone();
        different_plugin_path.provenance.plugin_path = "plugins/other".to_string();
        assert!(
            ensure_snapshot_discovery_matches_lock(&discovered, &different_plugin_path).is_err()
        );

        let mut different_manifest = locked;
        different_manifest.provenance.marketplace_manifest =
            ".claude-plugin/marketplace.json".to_string();
        assert!(ensure_snapshot_discovery_matches_lock(&discovered, &different_manifest).is_err());
    }

    #[test]
    fn path_validation_rejects_traversal_and_absolute_paths() {
        assert!(validate_relative_path("../outside").is_err());
        assert!(validate_relative_path("/outside").is_err());
        assert!(validate_relative_path(r"\outside").is_err());
        assert!(validate_relative_path(r"C:\outside").is_err());
        assert!(normalize_relative_path("./skills/demo").is_ok());
    }

    #[test]
    fn plugin_lock_validation_rejects_inconsistent_entries() {
        let invalid = |lock: PluginLock| assert!(lock.validate().is_err());

        let lock = PluginLock {
            schema_version: "v2".to_string(),
            ..PluginLock::default()
        };
        invalid(lock);

        let mut lock = PluginLock::default();
        lock.plugins.insert(
            "wrong/key".to_string(),
            sample_locked_plugin("internal", "engineering"),
        );
        invalid(lock);

        let mut plugin = sample_locked_plugin("internal", "engineering");
        plugin.marketplace = "../internal".to_string();
        let mut lock = PluginLock::default();
        lock.plugins.insert(plugin.key(), plugin);
        invalid(lock);

        let mut plugin = sample_locked_plugin("internal", "engineering");
        plugin.source.location = "https://example.com/plugin".to_string();
        let mut lock = PluginLock::default();
        lock.plugins.insert(plugin.key(), plugin);
        invalid(lock);

        let mut plugin = sample_locked_plugin("internal", "engineering");
        plugin.provenance.content_sha256 = "f".repeat(64);
        let mut lock = PluginLock::default();
        lock.plugins.insert(plugin.key(), plugin);
        invalid(lock);

        let mut plugin = sample_locked_plugin("internal", "engineering");
        plugin.skills.push(plugin.skills[0].clone());
        let mut lock = PluginLock::default();
        lock.plugins.insert(plugin.key(), plugin);
        invalid(lock);

        let mut plugin = sample_locked_plugin("internal", "engineering");
        plugin.mcp_servers.push(String::new());
        let mut lock = PluginLock::default();
        lock.plugins.insert(plugin.key(), plugin);
        invalid(lock);

        let mut plugin = sample_locked_plugin("internal", "engineering");
        plugin.unsupported_components.push("hooks".to_string());
        let mut lock = PluginLock::default();
        lock.plugins.insert(plugin.key(), plugin);
        invalid(lock);
    }

    #[test]
    fn plugin_source_and_url_helpers_cover_supported_and_rejected_shapes() {
        assert_eq!(
            parse_plugin_source(&serde_json::json!("./plugin")).unwrap(),
            Some("./plugin".to_string())
        );
        assert_eq!(
            parse_plugin_source(&serde_json::json!({"path": "./plugin"})).unwrap(),
            Some("./plugin".to_string())
        );
        assert_eq!(
            parse_plugin_source(&serde_json::json!({"source": "./plugin"})).unwrap(),
            Some("./plugin".to_string())
        );
        assert_eq!(parse_plugin_source(&serde_json::json!(true)).unwrap(), None);

        assert!(is_local_source("../marketplace"));
        assert!(is_local_source("C:\\marketplace"));
        assert!(!is_local_source("https://github.com/example/repo"));
        assert_eq!(
            github_repo_parts("https://github.com/example/repo.git").unwrap(),
            ("example".to_string(), "repo".to_string())
        );
        assert_eq!(
            github_archive_url(
                "https://github.com/example/repo",
                "0123456789abcdef0123456789abcdef01234567"
            )
            .unwrap(),
            "https://github.com/example/repo/archive/0123456789abcdef0123456789abcdef01234567.zip"
        );
        assert!(github_repo_parts("https://gitlab.com/example/repo").is_err());
        assert!(github_repo_parts("http://github.com/example/repo").is_err());
        assert!(github_repo_parts("https://github.com/example/repo/extra").is_err());
        assert!(github_archive_url("https://github.com/example/repo", "short").is_err());

        let temp = TempDir::new().unwrap();
        let config_path = temp.path().join(".agents/agentsync.toml");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();
        let local = MarketplaceConfig {
            source: "../marketplace".to_string(),
            reference: None,
        };
        assert!(resolve_marketplace_source(temp.path(), &config_path, &local, false).is_err());
        let marketplace_file = temp.path().join("marketplace-file");
        fs::write(&marketplace_file, "not a directory").unwrap();
        let local_file = MarketplaceConfig {
            source: "../marketplace-file".to_string(),
            reference: None,
        };
        assert!(resolve_marketplace_source(temp.path(), &config_path, &local_file, true).is_err());
        let missing_reference = MarketplaceConfig {
            source: "https://github.com/example/repo".to_string(),
            reference: None,
        };
        assert!(
            resolve_marketplace_source(temp.path(), &config_path, &missing_reference, true)
                .is_err()
        );
        let blocked_network = MarketplaceConfig {
            source: "https://gitlab.com/example/repo".to_string(),
            reference: Some("main".to_string()),
        };
        assert!(
            resolve_marketplace_source(temp.path(), &config_path, &blocked_network, false).is_err()
        );
        let file_url = MarketplaceConfig {
            source: "file://../marketplace".to_string(),
            reference: None,
        };
        assert!(resolve_marketplace_source(temp.path(), &config_path, &file_url, true).is_err());

        assert!(
            validate_source(&LockedSource {
                kind: LockedSourceKind::Local,
                location: "/absolute".to_string(),
                revision: "local:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                    .to_string(),
            })
            .is_err()
        );
        assert!(
            validate_source(&LockedSource {
                kind: LockedSourceKind::Local,
                location: "../marketplace".to_string(),
                revision: "local:short".to_string(),
            })
            .is_err()
        );
        assert!(
            validate_source(&LockedSource {
                kind: LockedSourceKind::Git,
                location: "http://github.com/example/repo".to_string(),
                revision: "short".to_string(),
            })
            .is_err()
        );
    }

    #[test]
    fn resolve_marketplace_source_enforces_project_boundary_and_symlinks() {
        let workspace = TempDir::new().unwrap();
        let project_root = workspace.path().join("project");
        let outside = workspace.path().join("outside-marketplace");
        let inside = project_root.join("marketplace");
        copy_tree(&marketplace_fixture(), &outside);
        copy_tree(&marketplace_fixture(), &inside);

        let config_path = project_root.join(".agents/agentsync.toml");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();

        let valid = MarketplaceConfig {
            source: "../marketplace".to_string(),
            reference: None,
        };
        let resolved =
            resolve_marketplace_source(&project_root, &config_path, &valid, false).unwrap();
        assert_eq!(resolved.root(), inside.canonicalize().unwrap());

        let traversal = MarketplaceConfig {
            source: "../../outside-marketplace".to_string(),
            reference: None,
        };
        let error = resolve_marketplace_source(&project_root, &config_path, &traversal, false)
            .err()
            .expect("traversal source should be rejected");
        assert!(format!("{error:#}").contains("local plugin source escaped project boundary"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(&outside, project_root.join(".agents/linked-mp")).unwrap();
            let symlinked = MarketplaceConfig {
                source: "linked-mp".to_string(),
                reference: None,
            };
            let error = resolve_marketplace_source(&project_root, &config_path, &symlinked, false)
                .err()
                .expect("symlinked source should be rejected");
            assert!(format!("{error:#}").contains("local plugin source contains a symlink"));
        }
    }

    #[test]
    fn materialize_source_enforces_project_boundary_and_symlinks() {
        let workspace = TempDir::new().unwrap();
        let project_root = workspace.path().join("project");
        let outside = workspace.path().join("outside-marketplace");
        let inside = project_root.join("marketplace");
        copy_tree(&marketplace_fixture(), &outside);
        copy_tree(&marketplace_fixture(), &inside);

        let config_path = project_root.join(".agents/agentsync.toml");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();
        let manager = PluginManager::new(
            project_root.clone(),
            config_path,
            PluginsConfig {
                enabled: true,
                ..PluginsConfig::default()
            },
        );

        let valid = LockedSource {
            kind: LockedSourceKind::Local,
            location: "../marketplace".to_string(),
            revision: format!("local:{}", hash_tree(&inside).unwrap()),
        };
        let resolved = manager.materialize_source(&valid).unwrap();
        assert_eq!(resolved.root(), inside.canonicalize().unwrap());

        let outside_revision = format!("local:{}", hash_tree(&outside).unwrap());
        let traversal = LockedSource {
            kind: LockedSourceKind::Local,
            location: "../../outside-marketplace".to_string(),
            revision: outside_revision.clone(),
        };
        let error = manager
            .materialize_source(&traversal)
            .err()
            .expect("traversal locked source should be rejected");
        assert!(format!("{error:#}").contains("local plugin source escaped project boundary"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(&outside, project_root.join(".agents/linked-mp")).unwrap();
            let symlinked = LockedSource {
                kind: LockedSourceKind::Local,
                location: "linked-mp".to_string(),
                revision: outside_revision,
            };
            let error = manager
                .materialize_source(&symlinked)
                .err()
                .expect("symlinked locked source should be rejected");
            assert!(format!("{error:#}").contains("local plugin source contains a symlink"));
        }
    }

    #[test]
    fn discovery_supports_claude_manifest_path_entries_and_empty_plugins() {
        let temp = TempDir::new().unwrap();
        let root = temp.path();
        let plugin_root = root.join("plugins/empty");
        fs::create_dir_all(plugin_root.join(".claude-plugin")).unwrap();
        fs::create_dir_all(root.join(".claude-plugin")).unwrap();
        fs::write(
            root.join(".claude-plugin/marketplace.json"),
            serde_json::to_vec(&serde_json::json!({
                "plugins": [{"name": "empty", "path": "./plugins/empty", "version": "2.0.0"}]
            }))
            .unwrap(),
        )
        .unwrap();

        let discovered = discover_plugin(root, "internal", "empty").unwrap();
        assert_eq!(discovered.version.as_deref(), Some("2.0.0"));
        assert_eq!(
            discovered.marketplace_manifest,
            ".claude-plugin/marketplace.json"
        );
        assert!(discovered.skills.is_empty());
        assert!(discovered.mcp_servers.is_empty());

        let plugin_manifest = serde_json::json!({"version": "3.0.0"});
        fs::write(
            plugin_root.join(".claude-plugin/plugin.json"),
            serde_json::to_vec(&plugin_manifest).unwrap(),
        )
        .unwrap();
        let discovered = discover_plugin(root, "internal", "empty").unwrap();
        assert_eq!(discovered.version.as_deref(), Some("3.0.0"));
    }

    #[test]
    fn discovery_rejects_invalid_skill_and_mcp_declarations() {
        let temp = TempDir::new().unwrap();
        let root = temp.path();
        let plugin_root = root.join("plugin");
        fs::create_dir_all(plugin_root.join("skills/missing")).unwrap();
        assert!(discover_skills(&plugin_root).is_err());
        let bad_root = root.join("bad-plugin");
        fs::create_dir_all(&bad_root).unwrap();
        fs::write(bad_root.join("skills"), "not a directory").unwrap();
        assert!(discover_skills(&bad_root).is_err());
        let mixed_root = root.join("mixed-plugin/skills");
        fs::create_dir_all(mixed_root.join("valid")).unwrap();
        fs::write(mixed_root.join("file.txt"), "ignored").unwrap();
        fs::write(
            mixed_root.join("valid/SKILL.md"),
            "---\nname: Valid\n---\nbody\n",
        )
        .unwrap();
        assert_eq!(
            discover_skills(mixed_root.parent().unwrap()).unwrap().len(),
            1
        );

        fs::write(plugin_root.join(".mcp.json"), "{}").unwrap();
        assert!(read_plugin_mcp(&plugin_root).is_err());
        fs::write(
            plugin_root.join(".mcp.json"),
            serde_json::to_vec(&serde_json::json!({"mcpServers": {"bad/name": {}}})).unwrap(),
        )
        .unwrap();
        assert!(read_plugin_mcp(&plugin_root).is_err());
    }

    #[test]
    fn plugin_mcp_rejects_literal_credentials_but_accepts_environment_references() {
        let temp = TempDir::new().unwrap();
        let root = temp.path();
        fs::write(
            root.join(".mcp.json"),
            serde_json::to_vec(&serde_json::json!({
                "mcpServers": {
                    "unsafe": {
                        "command": "tool",
                        "env": {"API_TOKEN": "literal-token"}
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(read_plugin_mcp(root).is_err());

        fs::write(
            root.join(".mcp.json"),
            serde_json::to_vec(&serde_json::json!({
                "mcpServers": {
                    "unsafe-header": {
                        "command": "tool",
                        "headers": {"Authorization": "literal-${API_TOKEN}"}
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(read_plugin_mcp(root).is_err());

        fs::write(
            root.join(".mcp.json"),
            serde_json::to_vec(&serde_json::json!({
                "mcpServers": {
                    "safe": {
                        "command": "tool",
                        "env": {"API_TOKEN": "${API_TOKEN}"},
                        "headers": {"Authorization": "Bearer ${API_TOKEN}"}
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(read_plugin_mcp(root).is_ok());
    }

    #[test]
    fn plugin_mcp_rejects_partial_environment_references() {
        assert!(is_environment_reference("$API_TOKEN"));
        assert!(is_environment_reference("${API_TOKEN}"));
        assert!(!is_environment_reference("literal-${API_TOKEN}"));
        assert!(!is_environment_reference("${API_TOKEN}-suffix"));

        assert!(is_header_environment_reference("Bearer ${API_TOKEN}"));
        assert!(!is_header_environment_reference(
            "literal Bearer ${API_TOKEN}"
        ));
        assert!(!is_header_environment_reference(
            "Bearer ${API_TOKEN}-suffix"
        ));
    }

    #[test]
    fn plugin_source_hash_rejects_excessive_file_count() {
        let temp = TempDir::new().unwrap();
        for index in 0..=MAX_PLUGIN_FILES {
            fs::write(temp.path().join(format!("file-{index}")), []).unwrap();
        }
        let error = hash_tree(temp.path()).unwrap_err();
        assert!(error.to_string().contains("too many files"));
    }

    #[test]
    fn plugin_source_hash_rejects_excessive_content_size() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("large-file");
        let file = fs::File::create(path).unwrap();
        file.set_len(MAX_PLUGIN_CONTENT_SIZE + 1).unwrap();
        let error = hash_tree(temp.path()).unwrap_err();
        assert!(error.to_string().contains("content is too large"));
    }

    #[test]
    fn plugin_tree_hash_streams_large_files_and_captures_audit_within_bounds() {
        use std::io::{Seek, SeekFrom, Write};

        let temp = TempDir::new().unwrap();
        let source_root = temp.path().join("source");
        let plugin_root = source_root.join("plugin");
        fs::create_dir_all(&plugin_root).unwrap();
        let large_file = plugin_root.join("large.bin");
        fs::File::create(&large_file)
            .unwrap()
            .set_len(DEFAULT_MAX_FILE_SIZE as u64 + 1)
            .unwrap();
        let lock_named_file = plugin_root.join("cache.lock");
        fs::write(&lock_named_file, "plugin cache bytes").unwrap();

        let source_directory = open_root_directory(&source_root).unwrap();
        let mut budget = PluginAuditCaptureBudget::default();
        let (source_hash, plugin_hash, files) = hash_tree_directory_with_capture(
            &source_directory,
            Some(Path::new("plugin")),
            Some(&mut budget),
        )
        .unwrap();

        assert_eq!(source_hash, hash_tree(&source_root).unwrap());
        assert_eq!(
            plugin_hash.as_deref(),
            Some(hash_tree(&plugin_root).unwrap().as_str())
        );
        assert_eq!(files.files_discovered, 2);
        let large = files
            .entries
            .iter()
            .find(|file| file.path == Path::new("large.bin"))
            .unwrap();
        assert_eq!(large.skip_reason, Some(ScanErrorCode::MaxFileSizeExceeded));
        assert!(large.content.is_none());
        let lock_named = files
            .entries
            .iter()
            .find(|file| file.path == Path::new("cache.lock"))
            .unwrap();
        assert_eq!(
            lock_named.content.as_deref(),
            Some(b"plugin cache bytes".as_slice())
        );
        assert!(
            files
                .entries
                .iter()
                .filter_map(|file| file.content.as_ref())
                .map(Vec::len)
                .sum::<usize>()
                <= DEFAULT_MAX_CONTENT_SIZE
        );

        let original_plugin_hash = plugin_hash.unwrap();
        fs::write(&lock_named_file, "changed plugin cache bytes").unwrap();
        let changed_lock_hash = hash_tree(&plugin_root).unwrap();
        assert_ne!(original_plugin_hash, changed_lock_hash);
        let mut large_file_handle = fs::OpenOptions::new()
            .write(true)
            .open(&large_file)
            .unwrap();
        large_file_handle
            .seek(SeekFrom::Start(DEFAULT_MAX_FILE_SIZE as u64))
            .unwrap();
        large_file_handle.write_all(b"x").unwrap();
        let changed_large_hash = hash_tree(&plugin_root).unwrap();
        assert_ne!(changed_lock_hash, changed_large_hash);
    }

    #[test]
    fn plugin_audit_capture_budget_is_shared_across_snapshots() {
        let temp = TempDir::new().unwrap();
        let make_source = |name: &str, content: &str| {
            let source = temp.path().join(name);
            fs::create_dir_all(source.join("plugin")).unwrap();
            fs::write(source.join("plugin/file.txt"), content).unwrap();
            source
        };
        let first_source = make_source("first", "abc");
        let second_source = make_source("second", "def");
        let third_source = make_source("third", "g");
        let mut budget = PluginAuditCaptureBudget {
            files_remaining: 2,
            content_bytes_remaining: 4,
            file_limit_error_emitted: false,
        };

        let (_, _, first) = hash_tree_directory_with_capture(
            &open_root_directory(&first_source).unwrap(),
            Some(Path::new("plugin")),
            Some(&mut budget),
        )
        .unwrap();
        let (_, _, second) = hash_tree_directory_with_capture(
            &open_root_directory(&second_source).unwrap(),
            Some(Path::new("plugin")),
            Some(&mut budget),
        )
        .unwrap();
        let (_, _, third) = hash_tree_directory_with_capture(
            &open_root_directory(&third_source).unwrap(),
            Some(Path::new("plugin")),
            Some(&mut budget),
        )
        .unwrap();

        assert_eq!(first.entries[0].content.as_deref(), Some(b"abc".as_slice()));
        assert_eq!(
            second.entries[0].skip_reason,
            Some(ScanErrorCode::MaxContentSizeExceeded)
        );
        assert!(second.entries[0].content.is_none());
        assert!(third.entries.is_empty());
        assert_eq!(third.files_discovered, 1);
        assert_eq!(third.files_omitted, 1);
        assert_eq!(third.file_limit_error_path, Some(PathBuf::from("file.txt")));
    }

    #[cfg(unix)]
    #[test]
    fn plugin_hash_uses_native_relative_paths_and_rejects_ambiguous_keys() {
        use std::ffi::OsString;

        let temp = TempDir::new().unwrap();
        let root = temp.path().join("source");
        fs::create_dir(&root).unwrap();
        fs::write(root.join(OsString::from("literal\\backslash")), b"one").unwrap();

        assert!(hash_tree(&root).is_ok());

        fs::create_dir(root.join("literal")).unwrap();
        fs::write(root.join("literal/backslash"), b"two").unwrap();
        let error = hash_tree(&root).unwrap_err();

        assert!(error.to_string().contains("ambiguous"));
    }

    #[test]
    fn plugin_manager_covers_offline_and_source_cache_paths() {
        let temp = TempDir::new().unwrap();
        let agents = temp.path().join(".agents");
        let marketplace = temp.path().join("marketplace");
        fs::create_dir_all(&agents).unwrap();
        fs::create_dir_all(&marketplace).unwrap();
        fs::write(marketplace.join("README.md"), "snapshot").unwrap();
        let config_path = agents.join("agentsync.toml");

        let disabled = PluginManager::new(
            temp.path().to_path_buf(),
            config_path.clone(),
            PluginsConfig::default(),
        );
        assert_eq!(disabled.apply(false).unwrap().skipped, 0);

        let selection = PluginSelection {
            marketplace: "internal".to_string(),
            plugin: "engineering".to_string(),
        };
        let config = PluginsConfig {
            enabled: true,
            lockfile: "plugins.lock.toml".to_string(),
            marketplaces: BTreeMap::new(),
            allowed_mcp: Vec::new(),
            skill_subsets: BTreeMap::new(),
            selections: vec![selection.clone()],
        };
        let manager = PluginManager::new(temp.path().to_path_buf(), config_path, config);
        assert!(manager.apply(false).is_err());
        PluginLock::default()
            .save_atomic(&manager.lock_path().unwrap())
            .unwrap();
        assert!(manager.apply(false).is_err());

        let revision = format!("local:{}", hash_tree(&marketplace).unwrap());
        let local = LockedSource {
            kind: LockedSourceKind::Local,
            location: "../marketplace".to_string(),
            revision,
        };
        let resolved = manager.materialize_source(&local).unwrap();
        assert_eq!(resolved.root(), marketplace.canonicalize().unwrap());
        assert!(
            manager
                .cache_marketplace_source(&ResolvedMarketplaceSource {
                    root: marketplace.clone(),
                    locked_source: local.clone(),
                    temp: None,
                })
                .is_ok()
        );
        assert!(manager.git_source_cache_path(&local).is_err());

        let git = LockedSource {
            kind: LockedSourceKind::Git,
            location: "https://github.com/example/repo".to_string(),
            revision: "0123456789abcdef0123456789abcdef01234567".to_string(),
        };
        let source = ResolvedMarketplaceSource {
            root: marketplace.clone(),
            locked_source: git.clone(),
            temp: None,
        };
        manager.cache_marketplace_source(&source).unwrap();
        let cache = manager.git_source_cache_path(&git).unwrap();
        assert!(cache.join("README.md").is_file());
        manager.cache_marketplace_source(&source).unwrap();
        assert!(manager.materialize_source(&git).unwrap().root().is_dir());

        let missing = LockedSource {
            kind: LockedSourceKind::Local,
            location: "../missing".to_string(),
            revision: "local:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                .to_string(),
        };
        assert!(manager.materialize_source(&missing).is_err());
        let file_source = temp.path().join("file-source");
        fs::write(&file_source, "file").unwrap();
        let file_source = LockedSource {
            kind: LockedSourceKind::Local,
            location: "../file-source".to_string(),
            revision: "local:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                .to_string(),
        };
        assert!(manager.materialize_source(&file_source).is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let symlinked_git = LockedSource {
                kind: LockedSourceKind::Git,
                location: "https://github.com/example/other-repo".to_string(),
                revision: "0123456789abcdef0123456789abcdef01234568".to_string(),
            };
            let destination = manager.git_source_cache_path(&symlinked_git).unwrap();
            fs::create_dir_all(destination.parent().unwrap()).unwrap();
            symlink(&marketplace, &destination).unwrap();
            assert!(
                manager
                    .cache_marketplace_source(&ResolvedMarketplaceSource {
                        root: marketplace.clone(),
                        locked_source: symlinked_git,
                        temp: None,
                    })
                    .is_err()
            );
        }
    }

    #[test]
    fn discovery_rejects_missing_and_unsafe_marketplace_shapes() {
        let temp = TempDir::new().unwrap();
        let root = temp.path();
        assert!(discover_plugin(root, "internal", "missing").is_err());

        fs::create_dir_all(root.join(".agents/plugins")).unwrap();
        fs::write(root.join(".agents/plugins/marketplace.json"), "{}").unwrap();
        assert!(discover_plugin(root, "internal", "missing").is_err());

        fs::write(
            root.join(".agents/plugins/marketplace.json"),
            serde_json::to_vec(&serde_json::json!({
                "plugins": [
                    {"name": "missing-source"},
                    {"name": "traversal", "source": "../outside"},
                    {"name": "file", "source": "./file"},
                    {"name": "bad-manifest", "source": "./bad-manifest"}
                ]
            }))
            .unwrap(),
        )
        .unwrap();
        fs::write(root.join("file"), "not a directory").unwrap();
        fs::create_dir_all(root.join("bad-manifest/.claude-plugin")).unwrap();
        fs::write(
            root.join("bad-manifest/.claude-plugin/plugin.json"),
            "invalid json",
        )
        .unwrap();
        assert!(discover_plugin(root, "internal", "missing-source").is_err());
        assert!(discover_plugin(root, "internal", "traversal").is_err());
        assert!(discover_plugin(root, "internal", "file").is_err());
        assert!(discover_plugin(root, "internal", "bad-manifest").is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let real_plugin = root.join("real-plugin");
            fs::create_dir_all(&real_plugin).unwrap();
            symlink(&real_plugin, root.join("symlink-plugin")).unwrap();
            fs::write(
                root.join(".agents/plugins/marketplace.json"),
                serde_json::to_vec(&serde_json::json!({
                    "plugins": [{"name": "symlink", "source": "./symlink-plugin"}]
                }))
                .unwrap(),
            )
            .unwrap();
            assert!(discover_plugin(root, "internal", "symlink").is_err());
        }
    }

    #[test]
    fn discovery_records_unsupported_plugin_components_without_executing_them() {
        let temp = TempDir::new().unwrap();
        let root = temp.path();
        let plugin = root.join("plugin");
        fs::create_dir_all(plugin.join(".claude-plugin")).unwrap();
        fs::create_dir_all(plugin.join("hooks")).unwrap();
        fs::write(
            root.join("marketplace.json"),
            serde_json::to_vec(&serde_json::json!({
                "plugins": [{"name": "unsafe", "source": "./plugin"}]
            }))
            .unwrap(),
        )
        .unwrap();
        fs::write(
            plugin.join(".claude-plugin/plugin.json"),
            serde_json::to_vec(&serde_json::json!({
                "agents": [],
                "mcpServers": {}
            }))
            .unwrap(),
        )
        .unwrap();
        let discovered = discover_plugin(root, "internal", "unsafe");
        assert!(discovered.is_err(), "the preferred manifest is absent");

        fs::create_dir_all(root.join(".agents/plugins")).unwrap();
        fs::copy(
            root.join("marketplace.json"),
            root.join(".agents/plugins/marketplace.json"),
        )
        .unwrap();
        let discovered = discover_plugin(root, "internal", "unsafe").unwrap();
        assert!(
            discovered
                .unsupported_components
                .iter()
                .any(|component| component == "hooks")
        );
        assert!(
            discovered
                .unsupported_components
                .iter()
                .any(|component| component == "plugin.json:agents")
        );
        assert!(
            discovered
                .unsupported_components
                .iter()
                .any(|component| component == "plugin.json:mcpServers")
        );
    }

    #[test]
    fn helper_transactions_cover_owner_and_config_edge_cases() {
        let temp = TempDir::new().unwrap();
        let registry_path = temp.path().join("registry.json");
        let owner = crate::skills::registry::PluginOwner {
            marketplace: "internal".to_string(),
            plugin: "engineering".to_string(),
            revision: "revision".to_string(),
        };
        let other_owner = crate::skills::registry::PluginOwner {
            marketplace: "other".to_string(),
            plugin: "plugin".to_string(),
            revision: "other-revision".to_string(),
        };
        assert!(remove_plugin_owner_entries_atomic(&registry_path, &[], &owner).is_ok());
        assert!(remove_plugin_owner_entries_atomic(&registry_path, &["demo"], &owner).is_ok());

        fs::write(
            &registry_path,
            serde_json::to_vec(&serde_json::json!({
                "schemaVersion": 1,
                "last_updated": null,
                "skills": null
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(remove_plugin_owner_entries_atomic(&registry_path, &["demo"], &owner).is_ok());
        let locked = sample_locked_plugin("internal", "engineering");
        assert!(
            register_deduplicated_plugin_owner(
                &registry_path,
                "demo",
                &locked,
                "f".repeat(64).as_str()
            )
            .is_ok()
        );

        let entry = crate::skills::registry::SkillEntry {
            name: None,
            version: None,
            description: None,
            provider: None,
            source: None,
            installed_at: None,
            files: None,
            manifest_hash: None,
            marketplace: Some(owner.marketplace.clone()),
            plugin: Some(owner.plugin.clone()),
            plugin_revision: Some(owner.revision.clone()),
            content_sha256: None,
            plugin_owners: Some(vec![owner.clone(), other_owner.clone()]),
        };
        crate::skills::registry::update_registry_entry(&registry_path, "demo", entry).unwrap();
        assert!(remove_plugin_owner_entries_atomic(&registry_path, &["missing"], &owner).is_ok());
        assert!(remove_plugin_owner_entries_atomic(&registry_path, &["demo"], &owner).is_ok());
        let registry = crate::skills::registry::read_registry(&registry_path).unwrap();
        let remaining = registry.skills.unwrap().remove("demo").unwrap();
        assert_eq!(remaining.plugin_owners.unwrap(), vec![other_owner.clone()]);
        assert_eq!(remaining.marketplace.as_deref(), Some("other"));

        let empty_entry = crate::skills::registry::SkillEntry {
            name: None,
            version: None,
            description: None,
            provider: None,
            source: None,
            installed_at: None,
            files: None,
            manifest_hash: None,
            marketplace: None,
            plugin: None,
            plugin_revision: None,
            content_sha256: None,
            plugin_owners: Some(Vec::new()),
        };
        assert!(entry_plugin_owners(&empty_entry).is_empty());

        let config_path = temp.path().join("agentsync.toml");
        fs::write(
            &config_path,
            "[plugins]\nenabled = true\n\n[[plugins.selections]]\nmarketplace = \"other\"\nplugin = \"plugin\"\n",
        )
        .unwrap();
        let selection = PluginSelection {
            marketplace: "internal".to_string(),
            plugin: "engineering".to_string(),
        };
        add_selection_to_config(&config_path, &selection).unwrap();
        add_selection_to_config(&config_path, &selection).unwrap();
        let nonmatching = PluginSelection {
            marketplace: "missing".to_string(),
            plugin: "plugin".to_string(),
        };
        let error = remove_selection_from_config(&config_path, &nonmatching).unwrap_err();
        assert!(error.to_string().contains("selection not found"));
        remove_selection_from_config(&config_path, &selection).unwrap();
        assert!(
            !fs::read_to_string(&config_path)
                .unwrap()
                .contains("marketplace = \"internal\"")
        );
        let missing_config = temp.path().join("missing-config.toml");
        assert!(add_selection_to_config(&missing_config, &selection).is_err());
        assert!(remove_selection_from_config(&missing_config, &selection).is_err());
        fs::write(&missing_config, "[[plugins.selections]]\nmarketplace = [").unwrap();
        assert!(remove_selection_from_config(&missing_config, &selection).is_err());
        let no_newline_config = temp.path().join("no-newline.toml");
        fs::write(&no_newline_config, "[plugins]\nenabled = true").unwrap();
        add_selection_to_config(&no_newline_config, &selection).unwrap();
        let preserved_config = temp.path().join("preserved-config.toml");
        fs::write(
            &preserved_config,
            "# keep this comment\n[plugins]\nenabled = true\n\n[[plugins.selections]]\n# keep this entry comment\nmarketplace = \"other\"\nplugin = \"plugin\"\n",
        )
        .unwrap();
        add_selection_to_config(&preserved_config, &selection).unwrap();
        let preserved = fs::read_to_string(&preserved_config).unwrap();
        assert!(preserved.contains("# keep this comment"));
        assert!(preserved.contains("# keep this entry comment"));
        assert_eq!(preserved.matches("[[plugins.selections]]").count(), 2);

        let rollback_path = temp.path().join("rollback.lock");
        rollback_plugin_lock(&rollback_path, None).unwrap();
        fs::write(&rollback_path, "stale").unwrap();
        rollback_plugin_lock(&rollback_path, None).unwrap();
        PluginLock::default().save_atomic(&rollback_path).unwrap();
        rollback_plugin_lock(&rollback_path, Some(&PluginLock::default())).unwrap();

        let removable_file = temp.path().join("removable-file");
        fs::write(&removable_file, "file").unwrap();
        remove_path_safely(&removable_file).unwrap();
        let removable_dir = temp.path().join("removable-dir");
        fs::create_dir_all(&removable_dir).unwrap();
        remove_path_safely(&removable_dir).unwrap();
        let copy_source = temp.path().join("copy-source");
        let copy_target = temp.path().join("copy-target");
        fs::create_dir_all(copy_source.join("nested")).unwrap();
        fs::write(copy_source.join("nested/file"), "content").unwrap();
        copy_directory_without_symlinks(&copy_source, &copy_target).unwrap();
        assert!(copy_target.join("nested/file").is_file());
        let missing_registry = temp.path().join("missing-registry.json");
        assert!(
            register_deduplicated_plugin_owner(
                &missing_registry,
                "demo",
                &sample_locked_plugin("internal", "engineering"),
                "f".repeat(64).as_str()
            )
            .is_ok()
        );
    }

    #[cfg(unix)]
    #[test]
    fn materialization_rejects_symlinked_and_non_directory_destinations() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new().unwrap();
        let source = temp.path().join("source/demo");
        fs::create_dir_all(&source).unwrap();
        fs::write(
            source.join("SKILL.md"),
            "---\nname: Demo\ndescription: Demo\n---\nbody\n",
        )
        .unwrap();
        let hash = hash_tree(&source).unwrap();
        let skill = DiscoveredSkill {
            id: "demo".to_string(),
            path: source,
            relative_path: "skills/demo".to_string(),
            content_sha256: hash,
        };
        let locked = sample_locked_plugin("internal", "engineering");

        let project_root = temp.path().join("symlink-root");
        fs::create_dir_all(project_root.join(".agents")).unwrap();
        fs::create_dir_all(project_root.join("real-skills")).unwrap();
        symlink(
            project_root.join("real-skills"),
            project_root.join(".agents/skills"),
        )
        .unwrap();
        assert!(
            materialize_skill(
                &project_root,
                &locked,
                &skill,
                &mut PluginApplyResult::default()
            )
            .is_err()
        );

        let project_root = temp.path().join("symlink-target");
        fs::create_dir_all(project_root.join(".agents/skills")).unwrap();
        fs::create_dir_all(project_root.join("real-demo")).unwrap();
        symlink(
            project_root.join("real-demo"),
            project_root.join(".agents/skills/demo"),
        )
        .unwrap();
        assert!(
            materialize_skill(
                &project_root,
                &locked,
                &skill,
                &mut PluginApplyResult::default()
            )
            .is_err()
        );

        let skill_symlink_root = temp.path().join("skill-symlink");
        fs::create_dir_all(skill_symlink_root.join("skills")).unwrap();
        fs::create_dir_all(skill_symlink_root.join("real-skill")).unwrap();
        symlink(
            skill_symlink_root.join("real-skill"),
            skill_symlink_root.join("skills/link"),
        )
        .unwrap();
        assert!(discover_skills(&skill_symlink_root).is_err());

        let project_root = temp.path().join("file-target");
        fs::create_dir_all(project_root.join(".agents/skills")).unwrap();
        fs::write(project_root.join(".agents/skills/demo"), "file").unwrap();
        assert!(
            materialize_skill(
                &project_root,
                &locked,
                &skill,
                &mut PluginApplyResult::default()
            )
            .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn filesystem_helpers_reject_symlinks_and_register_plugin_owners() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new().unwrap();
        let source = temp.path().join("source");
        let target = temp.path().join("target");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("file.txt"), "content").unwrap();
        symlink(source.join("file.txt"), source.join("link.txt")).unwrap();
        assert!(copy_directory_without_symlinks(&source, &target).is_err());
        assert!(hash_tree(&source).is_err());

        let registry_path = temp.path().join("registry.json");
        crate::skills::registry::write_registry(&registry_path).unwrap();
        let hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let entry = crate::skills::registry::SkillEntry {
            name: None,
            version: None,
            description: None,
            provider: None,
            source: None,
            installed_at: None,
            files: None,
            manifest_hash: Some(hash.to_string()),
            marketplace: Some("legacy".to_string()),
            plugin: Some("old".to_string()),
            plugin_revision: Some("old-revision".to_string()),
            content_sha256: Some(hash.to_string()),
            plugin_owners: None,
        };
        crate::skills::registry::update_registry_entry(&registry_path, "demo", entry).unwrap();
        let locked = sample_locked_plugin("internal", "engineering");
        assert_eq!(
            entry_plugin_owners(
                &crate::skills::registry::read_registry(&registry_path)
                    .unwrap()
                    .skills
                    .unwrap()
                    .get("demo")
                    .unwrap()
                    .clone()
            )
            .len(),
            1
        );
        assert!(!entry_is_owned_by(
            &crate::skills::registry::read_registry(&registry_path)
                .unwrap()
                .skills
                .unwrap()
                .get("demo")
                .unwrap()
                .clone(),
            &locked
        ));
        assert!(
            register_deduplicated_plugin_owner(&registry_path, "missing", &locked, hash).is_ok()
        );
        assert!(
            register_deduplicated_plugin_owner(
                &registry_path,
                "demo",
                &locked,
                "f".repeat(64).as_str()
            )
            .is_ok()
        );
        assert!(register_deduplicated_plugin_owner(&registry_path, "demo", &locked, hash).is_ok());
        let registry = crate::skills::registry::read_registry(&registry_path).unwrap();
        assert_eq!(
            registry
                .skills
                .unwrap()
                .get("demo")
                .unwrap()
                .plugin_owners
                .as_ref()
                .unwrap()
                .len(),
            2
        );
    }

    fn sample_locked_plugin(marketplace: &str, plugin: &str) -> LockedPlugin {
        let revision = "local:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        LockedPlugin {
            marketplace: marketplace.to_string(),
            plugin: plugin.to_string(),
            version: Some("1.0.0".to_string()),
            source: LockedSource {
                kind: LockedSourceKind::Local,
                location: "../marketplace".to_string(),
                revision: revision.to_string(),
            },
            content_sha256: hash.to_string(),
            skills: vec![LockedSkill {
                id: "demo".to_string(),
                path: "skills/demo".to_string(),
                content_sha256: hash.to_string(),
            }],
            mcp_servers: vec!["filesystem".to_string()],
            unsupported_components: Vec::new(),
            provenance: PluginProvenance {
                marketplace_manifest: ".claude-plugin/marketplace.json".to_string(),
                plugin_path: "plugins/engineering".to_string(),
                resolved_revision: revision.to_string(),
                content_sha256: hash.to_string(),
            },
        }
    }
}
