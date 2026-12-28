//! Composable configuration profiles.
//!
//! Profiles allow named configuration overlays that compose with the base
//! `agentsync.toml`. Each profile is a TOML file in `.agents/profiles/*.toml`
//! and can extend or replace sections of the base config.
//!
//! Profiles support inheritance via the `extends` field, enabling layered
//! configuration (e.g., base → dev → team-specific).

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

use crate::config::{
    AgentConfig, AgentMcpConfig, AgentMcpServerOverride, Config, DEFAULT_SOURCE_DIR,
    McpMergeStrategy, McpServerConfig, ModuleMapping, SyncType, TargetConfig,
};
use crate::mcp_ownership::McpOwnershipStore;

/// Default directory for profile files relative to `.agents/`.
pub const PROFILES_DIR: &str = "profiles";

/// A named configuration profile that composes with base project config.
#[derive(Debug, Deserialize, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    /// Schema version for this profile document.
    pub schema_version: u32,
    /// Human-readable description of this profile.
    #[serde(default)]
    pub description: String,

    /// Another profile this profile extends. The extended profile is loaded
    /// and merged first, then this profile's values are layered on top.
    #[serde(default)]
    pub extends: Option<String>,

    /// Agents to override or add. Merges with base agents using additive
    /// semantics for new agents and field-level override for existing agents.
    #[serde(default)]
    pub agents: BTreeMap<String, ProfileAgentConfig>,

    /// MCP global settings override.
    #[serde(default)]
    pub mcp: Option<ProfileMcpGlobalConfig>,

    /// MCP servers to override or add.
    #[serde(default)]
    pub mcp_servers: BTreeMap<String, ProfileMcpServerConfig>,

    /// Gitignore settings override.
    #[serde(default)]
    pub gitignore: Option<ProfileGitignoreConfig>,

    /// If true, this profile replaces the entire agents map rather than merging.
    /// Defaults to false (additive merge).
    #[serde(default)]
    pub replace_agents: bool,

    /// If true, this profile replaces the entire mcp_servers map rather than merging.
    /// Defaults to false (additive merge).
    #[serde(default)]
    pub replace_mcp_servers: bool,

    /// Remove inherited agents by name.
    #[serde(default)]
    pub remove_agents: Vec<String>,

    /// Remove inherited targets, grouped by agent name.
    #[serde(default)]
    pub remove_targets: BTreeMap<String, Vec<String>>,

    /// Remove inherited MCP servers by name.
    #[serde(default)]
    pub remove_mcp_servers: Vec<String>,
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(deny_unknown_fields)]
/// Partial agent settings supplied by one profile.
pub struct ProfileAgentConfig {
    /// Optional enablement override. It cannot re-enable a disabled base agent.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Optional agent description override.
    #[serde(default)]
    pub description: Option<String>,
    /// Targets to add or replace for this agent.
    #[serde(default)]
    pub targets: BTreeMap<String, ProfileTargetConfig>,
    /// Optional per-agent MCP settings override.
    #[serde(default)]
    pub mcp: Option<ProfileMcpGlobalConfig>,
    /// Optional per-agent MCP server overrides.
    #[serde(default)]
    pub mcp_servers: BTreeMap<String, ProfileMcpServerConfig>,
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(deny_unknown_fields)]
/// Partial target settings supplied by one profile.
pub struct ProfileTargetConfig {
    /// Optional source path override.
    #[serde(default)]
    pub source: Option<String>,
    /// Optional destination path override.
    #[serde(default)]
    pub destination: Option<String>,
    /// Optional sync type override.
    #[serde(rename = "type", default)]
    pub sync_type: Option<SyncType>,
    /// Optional discovery pattern override.
    #[serde(default)]
    pub pattern: Option<String>,
    /// Clear an inherited `pattern`; cannot be combined with `pattern`.
    #[serde(default)]
    pub clear_pattern: bool,
    /// Optional exclusion list replacement.
    #[serde(default)]
    pub exclude: Option<Vec<String>>,
    /// Optional module-map list replacement.
    #[serde(default)]
    pub mappings: Option<Vec<ModuleMapping>>,
}

impl ProfileTargetConfig {
    fn has_overrides(&self) -> bool {
        self.source.is_some()
            || self.destination.is_some()
            || self.sync_type.is_some()
            || self.pattern.is_some()
            || self.clear_pattern
            || self.exclude.is_some()
            || self.mappings.is_some()
    }
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(deny_unknown_fields)]
/// Partial global MCP settings supplied by one profile.
pub struct ProfileMcpGlobalConfig {
    /// Optional global enablement override.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Optional server merge strategy override.
    #[serde(default)]
    pub merge_strategy: Option<McpMergeStrategy>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(deny_unknown_fields)]
/// Partial MCP server fields supplied by one profile.
pub struct ProfileMcpServerConfig {
    /// Optional executable command.
    #[serde(default)]
    pub command: Option<String>,
    /// Optional replacement argument list.
    #[serde(default)]
    pub args: Option<Vec<String>>,
    /// Environment variables to merge.
    #[serde(default)]
    pub env: Option<BTreeMap<String, String>>,
    /// Optional transport URL override.
    #[serde(default)]
    pub url: Option<String>,
    /// Headers to merge.
    #[serde(default)]
    pub headers: Option<BTreeMap<String, String>>,
    /// Optional MCP transport type override.
    #[serde(rename = "type", default)]
    pub transport_type: Option<String>,
    /// Optional enablement override. It cannot re-enable a disabled base server.
    #[serde(default)]
    pub disabled: Option<bool>,
}

impl std::fmt::Debug for ProfileMcpServerConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let command = self.command.as_ref().map(|command| {
            crate::secrets::redact_args(std::slice::from_ref(command))
                .into_iter()
                .next()
                .unwrap_or_default()
        });
        let args = self
            .args
            .as_ref()
            .map(|args| crate::secrets::redact_args(args));
        let env = self
            .env
            .as_ref()
            .map(|env| format!("<redacted: {} entries>", env.len()));
        let url = self.url.as_deref().map(crate::secrets::redact_url);
        let headers = self
            .headers
            .as_ref()
            .map(|headers| format!("<redacted: {} entries>", headers.len()));

        formatter
            .debug_struct("ProfileMcpServerConfig")
            .field("command", &command)
            .field("args", &args)
            .field("env", &env)
            .field("url", &url)
            .field("headers", &headers)
            .field("transport_type", &self.transport_type)
            .field("disabled", &self.disabled)
            .finish()
    }
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(deny_unknown_fields)]
/// Partial Gitignore settings supplied by one profile.
pub struct ProfileGitignoreConfig {
    /// Optional enablement override.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Optional managed block marker override.
    #[serde(default)]
    pub marker: Option<String>,
    /// Optional entry list override.
    #[serde(default)]
    pub entries: Option<Vec<String>>,
    /// Optional local-exclude override.
    #[serde(default)]
    pub local: Option<bool>,
}

/// Result of applying a profile to a base config.
#[derive(Debug, Clone)]
pub struct ProfileApplyResult {
    /// The merged configuration.
    pub config: Config,
    /// Profiles that were applied in order (first = base-most).
    pub applied_profiles: Vec<String>,
    /// Warnings during merge (e.g., deprecated fields, conflicts).
    pub warnings: Vec<String>,
    /// Profile that last defined each resolved key.
    pub origins: BTreeMap<String, String>,
}

/// Load a profile by name from the profiles directory.
pub fn load_profile(profiles_dir: &Path, name: &str) -> Result<Profile> {
    load_profile_document(profiles_dir, name).map(|(profile, _, _)| profile)
}

fn load_profile_document(
    profiles_dir: &Path,
    name: &str,
) -> Result<(Profile, toml::Value, PathBuf)> {
    let profile_path = profile_path(profiles_dir, name)?;
    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- profile_path validates a single name, rejects symlinks, and checks canonical containment under profiles_dir.
    let content = fs::read_to_string(&profile_path)
        .with_context(|| format!("Failed to read profile file: {}", profile_path.display()))?;
    let document: toml::Value = toml::from_str(&content)
        .with_context(|| format!("Failed to parse profile file: {}", profile_path.display()))?;
    let profile: Profile = document
        .clone()
        .try_into()
        .with_context(|| format!("Failed to parse profile file: {}", profile_path.display()))?;
    anyhow::ensure!(
        profile.schema_version == 1,
        "Unsupported profile schema_version {} in {}; supported version is 1",
        profile.schema_version,
        profile_path.display()
    );
    Ok((profile, document, profile_path))
}

fn profile_path(profiles_dir: &Path, name: &str) -> Result<PathBuf> {
    anyhow::ensure!(
        !name.is_empty()
            && name != "."
            && name != ".."
            && !name.contains('/')
            && !name.contains('\\')
            && !name.contains(':')
            && !name.contains('\0'),
        "Invalid profile name '{name}': expected one file name"
    );
    let profiles_root = profiles_dir
        .canonicalize()
        .with_context(|| format!("Profile directory not found: {}", profiles_dir.display()))?;
    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- name has no separators, drive prefix, dot component, or NUL; the candidate is then checked as a regular non-symlink file and canonicalized under profiles_root.
    let candidate = profiles_dir.join(format!("{name}.toml"));
    let metadata = fs::symlink_metadata(&candidate)
        .with_context(|| format!("Profile '{name}' not found in {}", profiles_dir.display()))?;
    anyhow::ensure!(
        !metadata.file_type().is_symlink() && metadata.is_file(),
        "Profile '{name}' must be a regular file inside {}",
        profiles_dir.display()
    );
    let canonical = candidate
        .canonicalize()
        .with_context(|| format!("Failed to resolve profile path: {}", candidate.display()))?;
    anyhow::ensure!(
        canonical.starts_with(&profiles_root),
        "Profile '{name}' resolves outside {}",
        profiles_dir.display()
    );
    Ok(candidate)
}

/// List all available profiles in the profiles directory.
pub fn list_profiles(profiles_dir: &Path) -> Result<Vec<String>> {
    let mut profiles = Vec::new();
    if !profiles_dir.exists() {
        return Ok(profiles);
    }
    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- CLI callers derive this fixed .agents/profiles path from the project root and validate canonical containment before listing.
    for entry in fs::read_dir(profiles_dir).with_context(|| {
        format!(
            "Failed to read profiles directory: {}",
            profiles_dir.display()
        )
    })? {
        // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- profiles_dir is fixed location within .agents/profiles/
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("toml")
            && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
        {
            profiles.push(stem.to_string());
        }
    }
    profiles.sort();
    Ok(profiles)
}

/// Resolve a profile chain (following `extends`) and return the ordered list
/// of profile names from base to leaf.
fn resolve_profile_chain(profiles_dir: &Path, name: &str) -> Result<Vec<String>> {
    let mut chain = Vec::new();
    let mut current: Option<String> = Some(name.to_string());
    let mut visited = BTreeSet::new();

    while let Some(profile_name) = current {
        if !visited.insert(profile_name.clone()) {
            anyhow::bail!(
                "Cycle detected in profile chain: '{}' appears twice",
                profile_name
            );
        }

        let profile = load_profile(profiles_dir, &profile_name)
            .with_context(|| format!("Failed to load profile: {}", profile_name))?;
        chain.push(profile_name.clone());

        current = profile.extends;
    }

    // Reverse so the base is first
    chain.reverse();
    Ok(chain)
}

/// Apply a named profile to a base config, following the extends chain.
pub fn apply_profile(
    base: &Config,
    profiles_dir: &Path,
    profile_name: &str,
) -> Result<ProfileApplyResult> {
    let parent = profiles_dir.parent().unwrap_or(profiles_dir);
    let project_root =
        if parent.file_name().and_then(|name| name.to_str()) == Some(DEFAULT_SOURCE_DIR) {
            parent.parent().unwrap_or(parent)
        } else {
            parent
        };
    let project_root = absolute_lexical_path(project_root)?;
    apply_profiles(
        base,
        profiles_dir,
        &[profile_name.to_string()],
        &project_root,
    )
}

/// Resolve the base project config and its explicitly selected profiles.
pub fn resolve_project_config(config_path: &Path) -> Result<ProfileApplyResult> {
    resolve_project_config_with_loader(config_path, Config::load)
}

/// Resolve the project config and profiles while omitting adapter-only definitions.
///
/// This is for recovery and commands whose behavior does not consume adapter definitions.
pub fn resolve_project_config_without_agent_definitions(
    config_path: &Path,
) -> Result<ProfileApplyResult> {
    resolve_project_config_with_loader(config_path, Config::load_without_agent_definitions)
}

fn resolve_project_config_with_loader(
    config_path: &Path,
    load_config: fn(&Path) -> Result<Config>,
) -> Result<ProfileApplyResult> {
    let (base, project_root, _, source_root) =
        load_project_config_with_loader(config_path, load_config)?;
    let profiles_dir = profiles_dir_for_project(&project_root);
    apply_profiles_with_source_root(
        &base,
        &profiles_dir,
        &base.profiles.active,
        &project_root,
        &source_root,
    )
}

/// Verify that the project profile directory does not resolve outside the project root.
pub fn validate_profile_directory_in_project(
    project_root: &Path,
    profiles_dir: &Path,
) -> Result<()> {
    if !profiles_dir.exists() {
        return Ok(());
    }
    let canonical_root = project_root
        .canonicalize()
        .with_context(|| format!("Project root not found: {}", project_root.display()))?;
    let canonical_profiles = profiles_dir
        .canonicalize()
        .with_context(|| format!("Profile directory not found: {}", profiles_dir.display()))?;
    anyhow::ensure!(
        canonical_profiles.starts_with(&canonical_root),
        "Profile directory resolves outside the project root: {}",
        profiles_dir.display()
    );
    Ok(())
}

/// Validate one profile against the project base config without writing.
pub fn validate_project_profile(config_path: &Path, profile_name: &str) -> Result<()> {
    let (base, project_root, _, source_root) = load_project_config(config_path)?;
    let profiles_dir = profiles_dir_for_project(&project_root);
    apply_profiles_with_source_root(
        &base,
        &profiles_dir,
        &[profile_name.to_string()],
        &project_root,
        &source_root,
    )?;
    Ok(())
}

/// Persist an explicit profile selection after validating the complete resolution.
pub fn set_active_profiles(config_path: &Path, selected_profiles: &[String]) -> Result<()> {
    let project_root = absolute_lexical_path(&Config::project_root(config_path))?;
    let canonical_root = project_root
        .canonicalize()
        .with_context(|| format!("Project root not found: {}", project_root.display()))?;
    let canonical_config_path = config_path
        .canonicalize()
        .with_context(|| format!("Failed to resolve config path: {}", config_path.display()))?;
    anyhow::ensure!(
        canonical_config_path.starts_with(&canonical_root),
        "Config file resolves outside the project root: {}",
        config_path.display()
    );
    let metadata = fs::symlink_metadata(config_path)
        .with_context(|| format!("Failed to inspect config file: {}", config_path.display()))?;
    anyhow::ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink(),
        "Refusing to update config file that is not a regular file: {}",
        config_path.display()
    );
    let ownership_store = McpOwnershipStore::open(&canonical_root)?;
    let _config_lock = ownership_store.lock_config_path(&canonical_config_path)?;
    let base = Config::load(&canonical_config_path)?;
    let source_root = absolute_lexical_path(&base.source_dir(config_path))?;
    if !selected_profiles.is_empty() {
        let profiles_dir = profiles_dir_for_project(&project_root);
        apply_profiles_with_source_root(
            &base,
            &profiles_dir,
            selected_profiles,
            &project_root,
            &source_root,
        )?;
    }
    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- canonical_config_path is verified inside the canonical project root and is a regular non-symlink file.
    let content = fs::read_to_string(&canonical_config_path)
        .with_context(|| format!("Failed to read config file: {}", config_path.display()))?;
    let mut document = content
        .parse::<toml_edit::DocumentMut>()
        .with_context(|| format!("Failed to edit config file: {}", config_path.display()))?;

    if selected_profiles.is_empty() {
        if let Some(profiles_item) = document.as_table_mut().get_mut("profiles") {
            let is_empty = if let Some(profiles) = profiles_item.as_table_mut() {
                profiles.remove("active");
                profiles.is_empty()
            } else if let Some(profiles) = profiles_item.as_inline_table_mut() {
                profiles.remove("active");
                profiles.is_empty()
            } else {
                anyhow::bail!("The profiles config value must be a table");
            };
            if is_empty {
                document.as_table_mut().remove("profiles");
            }
        }
    } else {
        let profiles_item = document
            .as_table_mut()
            .entry("profiles")
            .or_insert(toml_edit::Item::Table(toml_edit::Table::new()));
        let mut active = toml_edit::Array::new();
        for name in selected_profiles {
            active.push(name.as_str());
        }
        if let Some(profiles) = profiles_item.as_table_mut() {
            profiles.insert("active", toml_edit::value(active));
        } else if let Some(profiles) = profiles_item.as_inline_table_mut() {
            profiles.insert("active", toml_edit::Value::Array(active));
        } else {
            anyhow::bail!("The profiles config value must be a table");
        }
    }

    let updated = document.to_string();
    if updated == content {
        return Ok(());
    }
    let parent = canonical_config_path
        .parent()
        .context("config file has no parent directory")?;
    let mut temporary = NamedTempFile::new_in(parent)
        .with_context(|| format!("Failed to stage config update in {}", parent.display()))?;
    temporary.write_all(updated.as_bytes())?;
    temporary
        .as_file()
        .set_permissions(metadata.permissions())?;
    temporary.as_file().sync_all()?;
    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- the target is the canonical project config path validated above; the staged file is created in the same parent and replaced atomically.
    temporary
        .persist(&canonical_config_path)
        .map_err(|error| error.error)
        .with_context(|| format!("Failed to atomically update {}", config_path.display()))?;
    Ok(())
}

fn load_project_config(config_path: &Path) -> Result<(Config, PathBuf, PathBuf, PathBuf)> {
    load_project_config_with_loader(config_path, Config::load)
}

fn load_project_config_with_loader(
    config_path: &Path,
    load_config: fn(&Path) -> Result<Config>,
) -> Result<(Config, PathBuf, PathBuf, PathBuf)> {
    let project_root = absolute_lexical_path(&Config::project_root(config_path))?;
    let canonical_root = project_root
        .canonicalize()
        .with_context(|| format!("Project root not found: {}", project_root.display()))?;
    let canonical_config_path = config_path
        .canonicalize()
        .with_context(|| format!("Failed to resolve config path: {}", config_path.display()))?;
    anyhow::ensure!(
        canonical_config_path.starts_with(&canonical_root),
        "Config file resolves outside the project root: {}",
        config_path.display()
    );
    let config = load_config(&canonical_config_path)?;
    let source_root = absolute_lexical_path(&config.source_dir(config_path))?;
    Ok((config, canonical_root, canonical_config_path, source_root))
}

fn apply_profiles(
    base: &Config,
    profiles_dir: &Path,
    selected_profiles: &[String],
    project_root: &Path,
) -> Result<ProfileApplyResult> {
    let project_root = absolute_lexical_path(project_root)?;
    let source_root = absolute_lexical_path(&project_root.join(&base.source_dir))?;
    apply_profiles_with_source_root(
        base,
        profiles_dir,
        selected_profiles,
        &project_root,
        &source_root,
    )
}

fn apply_profiles_with_source_root(
    base: &Config,
    profiles_dir: &Path,
    selected_profiles: &[String],
    project_root: &Path,
    base_source_root: &Path,
) -> Result<ProfileApplyResult> {
    if !selected_profiles.is_empty() {
        let canonical_project_root = project_root
            .canonicalize()
            .with_context(|| format!("Project root not found: {}", project_root.display()))?;
        let canonical_profiles_dir = profiles_dir
            .canonicalize()
            .with_context(|| format!("Profile directory not found: {}", profiles_dir.display()))?;
        anyhow::ensure!(
            canonical_profiles_dir.starts_with(&canonical_project_root),
            "Profile directory resolves outside the project root: {}",
            profiles_dir.display()
        );
    }

    let mut selected = BTreeSet::new();
    for name in selected_profiles {
        anyhow::ensure!(
            selected.insert(name),
            "Profile '{name}' is selected more than once"
        );
    }

    let mut current = base.clone();
    if !selected_profiles.is_empty() {
        rebase_effective_source_paths(&mut current, base_source_root, project_root)?;
    }
    let mut warnings = Vec::new();
    let mut applied_profiles = Vec::new();
    let mut origins = BTreeMap::new();
    let mut applied = BTreeSet::new();
    let mut profile_documents = Vec::new();
    let mut chains = Vec::new();

    for selected_name in selected_profiles {
        let chain = resolve_profile_chain(profiles_dir, selected_name)?;
        chains.push(chain.clone());
        for name in chain {
            if !applied.insert(name.clone()) {
                continue;
            }
            let (mut profile, mut document, path) = load_profile_document(profiles_dir, &name)
                .with_context(|| format!("Failed to load profile in chain: {name}"))?;
            resolve_profile_paths(&mut profile, &path, project_root)?;
            normalize_profile_document_paths(&mut document, &profile)?;
            profile_documents.push((name, profile, document));
        }
    }

    validate_profile_conflicts(&profile_documents, &chains)?;
    for (name, profile, _) in &profile_documents {
        record_profile_origins(profile, name, &mut origins);
        current = merge_profile(&current, base, profile, name, &mut warnings, project_root)?;
        applied_profiles.push(name.clone());
    }
    if !selected_profiles.is_empty() {
        finalize_effective_source_paths(&mut current, project_root)?;
    }

    Ok(ProfileApplyResult {
        config: current,
        applied_profiles,
        warnings,
        origins,
    })
}

fn rebase_effective_source_paths(
    config: &mut Config,
    base_source_root: &Path,
    project_root: &Path,
) -> Result<()> {
    let project_root = canonicalize_profile_path_with_missing_tail(project_root)?;
    for agent in config.agents.values_mut() {
        for target in agent.targets.values_mut() {
            let source_root = if target.sync_type == SyncType::NestedGlob {
                project_root.as_path()
            } else {
                base_source_root
            };
            let source = absolute_effective_source(&target.source, source_root)?;
            target.source = relative_path_from(&source, &project_root)?;
            for mapping in &mut target.mappings {
                let source = absolute_effective_source(&mapping.source, base_source_root)?;
                mapping.source = relative_path_from(&source, &project_root)?;
            }
        }
    }
    config.resolved_source_dir = Some(project_root);
    Ok(())
}

fn finalize_effective_source_paths(config: &mut Config, project_root: &Path) -> Result<()> {
    let project_root = canonicalize_profile_path_with_missing_tail(project_root)?;
    for agent in config.agents.values_mut() {
        for target in agent.targets.values_mut() {
            let source = absolute_effective_source(&target.source, &project_root)?;
            target.source = if let Some(source) = source.to_str() {
                source.to_string()
            } else {
                relative_path_from(&source, &project_root)?
            };
            for mapping in &mut target.mappings {
                let source = absolute_effective_source(&mapping.source, &project_root)?;
                mapping.source = if let Some(source) = source.to_str() {
                    source.to_string()
                } else {
                    relative_path_from(&source, &project_root)?
                };
            }
        }
    }
    config.resolved_source_dir = Some(project_root);
    Ok(())
}

fn absolute_effective_source(source: &str, source_root: &Path) -> Result<PathBuf> {
    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- profile sources are resolved and contained before merge; base paths retain existing config semantics and are revalidated by Linker before filesystem access.
    let path = Path::new(source);
    if path.is_absolute() {
        absolute_lexical_path(path)
    } else {
        absolute_lexical_path(&source_root.join(path))
    }
}

fn normalize_profile_document_paths(document: &mut toml::Value, profile: &Profile) -> Result<()> {
    for (agent_name, agent) in &profile.agents {
        if let Some(agent_document) = document
            .get_mut("agents")
            .and_then(|agents| agents.get_mut(agent_name))
            .and_then(toml::Value::as_table_mut)
        {
            if let Some(targets) = agent_document
                .get_mut("targets")
                .and_then(toml::Value::as_table_mut)
            {
                for (target_name, target) in &agent.targets {
                    let Some(target_document) = targets
                        .get_mut(target_name)
                        .and_then(toml::Value::as_table_mut)
                    else {
                        continue;
                    };
                    if let Some(source) = &target.source {
                        target_document
                            .insert("source".into(), toml::Value::String(source.clone()));
                    }
                    if let Some(destination) = &target.destination {
                        target_document.insert(
                            "destination".into(),
                            toml::Value::String(destination.clone()),
                        );
                    }
                    if let Some(mappings) = target.mappings.as_ref()
                        && let Some(mappings_document) = target_document
                            .get_mut("mappings")
                            .and_then(toml::Value::as_array_mut)
                    {
                        for (index, mapping) in mappings.iter().enumerate() {
                            if let Some(mapping_document) = mappings_document
                                .get_mut(index)
                                .and_then(toml::Value::as_table_mut)
                            {
                                mapping_document.insert(
                                    "source".into(),
                                    toml::Value::String(mapping.source.clone()),
                                );
                                mapping_document.insert(
                                    "destination".into(),
                                    toml::Value::String(mapping.destination.clone()),
                                );
                            }
                        }
                    }
                }
            }
            if let Some(servers) = agent_document
                .get_mut("mcp_servers")
                .and_then(toml::Value::as_table_mut)
            {
                for (server_name, server) in &agent.mcp_servers {
                    if let Some(command) = &server.command
                        && let Some(server_document) = servers
                            .get_mut(server_name)
                            .and_then(toml::Value::as_table_mut)
                    {
                        server_document
                            .insert("command".into(), toml::Value::String(command.clone()));
                    }
                }
            }
        }
    }
    if let Some(servers) = document
        .get_mut("mcp_servers")
        .and_then(toml::Value::as_table_mut)
    {
        for (server_name, server) in &profile.mcp_servers {
            if let Some(command) = &server.command
                && let Some(server_document) = servers
                    .get_mut(server_name)
                    .and_then(toml::Value::as_table_mut)
            {
                server_document.insert("command".into(), toml::Value::String(command.clone()));
            }
        }
    }
    Ok(())
}

fn validate_profile_conflicts(
    profiles: &[(String, Profile, toml::Value)],
    chains: &[Vec<String>],
) -> Result<()> {
    let mut ancestors = BTreeMap::<String, BTreeSet<String>>::new();
    for chain in chains {
        for (index, name) in chain.iter().enumerate() {
            ancestors
                .entry(name.clone())
                .or_default()
                .extend(chain[..index].iter().cloned());
        }
    }

    let values = profiles
        .iter()
        .map(|(name, _, document)| (name, profile_conflict_values(document)))
        .collect::<Vec<_>>();
    for left_index in 0..values.len() {
        for right_index in (left_index + 1)..values.len() {
            let (left_name, left_values) = &values[left_index];
            let (right_name, right_values) = &values[right_index];
            let related = ancestors
                .get(*left_name)
                .is_some_and(|parents| parents.contains(*right_name))
                || ancestors
                    .get(*right_name)
                    .is_some_and(|parents| parents.contains(*left_name));
            if related {
                continue;
            }
            for (key, left_value) in left_values {
                if right_values
                    .get(key)
                    .is_some_and(|right_value| right_value != left_value)
                {
                    anyhow::bail!(
                        "Conflicting profile key '{key}' is defined by active profiles '{left_name}' and '{right_name}'"
                    );
                }
            }
            validate_profile_replacement_conflicts(
                left_name,
                left_values,
                right_name,
                right_values,
            )?;
        }
    }
    Ok(())
}

fn profile_conflict_values(document: &toml::Value) -> BTreeMap<String, toml::Value> {
    fn flatten(value: &toml::Value, prefix: &str, values: &mut BTreeMap<String, toml::Value>) {
        if let Some(table) = value.as_table()
            && !table.is_empty()
        {
            for (key, child) in table {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten(child, &path, values);
            }
        } else if !prefix.is_empty() {
            values.insert(prefix.to_string(), value.clone());
        }
    }

    let mut values = BTreeMap::new();
    if let Some(table) = document.as_table() {
        for (key, value) in table {
            if !matches!(
                key.as_str(),
                "schema_version"
                    | "description"
                    | "extends"
                    | "remove_agents"
                    | "remove_targets"
                    | "remove_mcp_servers"
            ) {
                flatten(value, key, &mut values);
            }
        }
        if let Some(agents) = table.get("agents").and_then(toml::Value::as_table) {
            for (agent, value) in agents {
                values.insert(
                    format!("agents.{agent}.__entity__"),
                    toml::Value::Boolean(true),
                );
                if let Some(targets) = value.get("targets").and_then(toml::Value::as_table) {
                    for (target, target_value) in targets {
                        values.insert(
                            format!("agents.{agent}.targets.{target}.__entity__"),
                            toml::Value::Boolean(true),
                        );
                        if target_value
                            .get("clear_pattern")
                            .and_then(toml::Value::as_bool)
                            == Some(true)
                        {
                            values
                                .remove(&format!("agents.{agent}.targets.{target}.clear_pattern"));
                            values.insert(
                                format!("agents.{agent}.targets.{target}.pattern"),
                                toml::Value::Boolean(false),
                            );
                        }
                    }
                }
                if let Some(servers) = value.get("mcp_servers").and_then(toml::Value::as_table) {
                    for server in servers.keys() {
                        values.insert(
                            format!("agents.{agent}.mcp_servers.{server}.__entity__"),
                            toml::Value::Boolean(true),
                        );
                    }
                }
            }
        }
        if let Some(servers) = table.get("mcp_servers").and_then(toml::Value::as_table) {
            for server in servers.keys() {
                values.insert(
                    format!("mcp_servers.{server}.__entity__"),
                    toml::Value::Boolean(true),
                );
            }
        }
        if let Some(agents) = table.get("remove_agents").and_then(toml::Value::as_array) {
            for agent in agents.iter().filter_map(toml::Value::as_str) {
                values.insert(
                    format!("agents.{agent}.__entity__"),
                    toml::Value::Boolean(false),
                );
            }
        }
        if let Some(targets) = table.get("remove_targets").and_then(toml::Value::as_table) {
            for (agent, targets) in targets {
                if let Some(targets) = targets.as_array() {
                    for target in targets.iter().filter_map(toml::Value::as_str) {
                        values.insert(
                            format!("agents.{agent}.targets.{target}.__entity__"),
                            toml::Value::Boolean(false),
                        );
                    }
                }
            }
        }
        if let Some(servers) = table
            .get("remove_mcp_servers")
            .and_then(toml::Value::as_array)
        {
            for server in servers.iter().filter_map(toml::Value::as_str) {
                values.insert(
                    format!("mcp_servers.{server}.__entity__"),
                    toml::Value::Boolean(false),
                );
            }
        }
    }
    values
}

fn validate_profile_replacement_conflicts(
    left_name: &str,
    left_values: &BTreeMap<String, toml::Value>,
    right_name: &str,
    right_values: &BTreeMap<String, toml::Value>,
) -> Result<()> {
    for (section, replace_key) in [
        ("agents", "replace_agents"),
        ("mcp_servers", "replace_mcp_servers"),
    ] {
        let replacement_path = replace_key.to_string();
        let left_replaces = left_values
            .get(&replacement_path)
            .and_then(toml::Value::as_bool)
            == Some(true);
        let right_replaces = right_values
            .get(&replacement_path)
            .and_then(toml::Value::as_bool)
            == Some(true);
        let other_changes_section = |values: &BTreeMap<String, toml::Value>| {
            values.keys().any(|key| {
                key.starts_with(&format!("{section}."))
                    || (section == "agents"
                        && (key.starts_with("remove_agents.")
                            || key.starts_with("remove_targets.")))
                    || (section == "mcp_servers" && key.starts_with("remove_mcp_servers."))
            })
        };
        if (left_replaces && other_changes_section(right_values))
            || (right_replaces && other_changes_section(left_values))
        {
            anyhow::bail!(
                "Conflicting profile replacement for '{section}' between active profiles '{left_name}' and '{right_name}'"
            );
        }
    }
    Ok(())
}

/// Merge a profile into a base config.
fn merge_profile(
    current: &Config,
    security_baseline: &Config,
    profile: &Profile,
    profile_name: &str,
    _warnings: &mut Vec<String>,
    project_root: &Path,
) -> Result<Config> {
    let mut result = current.clone();
    validate_profile_tombstones(profile, profile_name)?;

    // Merge agents
    if profile.replace_agents {
        for (agent_name, profile_agent) in &profile.agents {
            if current
                .agents
                .get(agent_name)
                .or_else(|| security_baseline.agents.get(agent_name))
                .is_some_and(|agent| !agent.enabled)
                && profile_agent.enabled == Some(true)
            {
                anyhow::bail!(
                    "profile '{profile_name}' cannot enable previously disabled agent '{agent_name}'"
                );
            }
        }
        result.agents = profile
            .agents
            .iter()
            .map(|(agent_name, profile_agent)| {
                let current_agent = current.agents.get(agent_name);
                let baseline_agent = security_baseline.agents.get(agent_name);
                Ok((
                    agent_name.clone(),
                    materialize_profile_agent(
                        profile_agent,
                        current_agent.or(baseline_agent).map(|agent| agent.enabled),
                        current,
                        security_baseline,
                        current_agent,
                        baseline_agent,
                        profile_name,
                        agent_name,
                        project_root,
                    )?,
                ))
            })
            .collect::<Result<_>>()?;
    } else if !profile.agents.is_empty() {
        for (agent_name, profile_agent) in &profile.agents {
            let baseline_agent = security_baseline.agents.get(agent_name);
            match result.agents.get_mut(agent_name) {
                Some(base_agent) => {
                    // Field-level override for existing agent
                    if let Some(enabled) = profile_agent.enabled {
                        if (!base_agent.enabled
                            || baseline_agent.is_some_and(|agent| !agent.enabled))
                            && enabled
                        {
                            anyhow::bail!(
                                "profile '{profile_name}' cannot enable previously disabled agent '{agent_name}'"
                            );
                        }
                        base_agent.enabled = enabled;
                    }
                    if let Some(description) = &profile_agent.description {
                        base_agent.description = description.clone();
                    }
                    // Merge targets additively
                    for (target_name, profile_target) in &profile_agent.targets {
                        let inherited = base_agent.targets.get(target_name).cloned();
                        let target = merge_profile_target(
                            inherited.as_ref(),
                            profile_target,
                            profile_name,
                            agent_name,
                            target_name,
                            project_root,
                        )?;
                        base_agent.targets.insert(target_name.clone(), target);
                    }
                    // Merge per-agent MCP settings
                    if let Some(profile_mcp) = &profile_agent.mcp {
                        let merged_mcp = merge_profile_agent_mcp(
                            profile_name,
                            agent_name,
                            current.mcp.enabled,
                            security_baseline.mcp.enabled,
                            base_agent.mcp.as_ref(),
                            baseline_agent.and_then(|agent| agent.mcp.as_ref()),
                            profile_mcp,
                        )?;
                        base_agent.mcp = Some(merged_mcp);
                    }
                    // Merge per-agent MCP server overrides
                    for (server_name, profile_server) in &profile_agent.mcp_servers {
                        let merged_server = merge_profile_agent_mcp_server(
                            profile_name,
                            agent_name,
                            server_name,
                            base_agent.mcp_servers.get(server_name),
                            baseline_agent.and_then(|agent| agent.mcp_servers.get(server_name)),
                            current.mcp_servers.get(server_name),
                            security_baseline.mcp_servers.get(server_name),
                            profile_server,
                        )?;
                        base_agent
                            .mcp_servers
                            .insert(server_name.clone(), merged_server);
                    }
                }
                None => {
                    // New agent added by profile
                    let inherited_enabled = baseline_agent.map(|agent| agent.enabled);
                    if inherited_enabled == Some(false) && profile_agent.enabled == Some(true) {
                        anyhow::bail!(
                            "profile '{profile_name}' cannot enable previously disabled agent '{agent_name}'"
                        );
                    }
                    result.agents.insert(
                        agent_name.clone(),
                        materialize_profile_agent(
                            profile_agent,
                            inherited_enabled,
                            current,
                            security_baseline,
                            None,
                            baseline_agent,
                            profile_name,
                            agent_name,
                            project_root,
                        )?,
                    );
                }
            }
        }
    }

    // Merge MCP global config
    if let Some(ref mcp) = profile.mcp {
        if (!current.mcp.enabled || !security_baseline.mcp.enabled) && mcp.enabled == Some(true) {
            anyhow::bail!("profile '{profile_name}' cannot enable MCP disabled by the base config");
        }
        if let Some(enabled) = mcp.enabled {
            result.mcp.enabled = enabled;
        }
        if let Some(merge_strategy) = mcp.merge_strategy {
            result.mcp.merge_strategy = merge_strategy;
        }
    }

    // Merge MCP servers
    if profile.replace_mcp_servers {
        result.mcp_servers = profile
            .mcp_servers
            .iter()
            .map(|(server_name, server_config)| {
                let base_server = security_baseline.mcp_servers.get(server_name);
                let server_config = merge_profile_server(
                    profile_name,
                    server_name,
                    current.mcp_servers.get(server_name),
                    base_server,
                    server_config,
                )?;
                Ok((server_name.clone(), server_config))
            })
            .collect::<Result<_>>()?;
    } else if !profile.mcp_servers.is_empty() {
        for (server_name, server_config) in &profile.mcp_servers {
            let current_server = result.mcp_servers.get(server_name);
            let baseline_server = security_baseline.mcp_servers.get(server_name);
            let server_config = merge_profile_server(
                profile_name,
                server_name,
                current_server,
                baseline_server,
                server_config,
            )?;
            result
                .mcp_servers
                .insert(server_name.clone(), server_config);
        }
    }

    // Merge gitignore
    if let Some(ref gitignore) = profile.gitignore {
        if let Some(enabled) = gitignore.enabled {
            result.gitignore.enabled = enabled;
        }
        if let Some(marker) = &gitignore.marker {
            result.gitignore.marker = marker.clone();
        }
        if let Some(entries) = &gitignore.entries {
            result.gitignore.entries = entries.clone();
        }
        if let Some(local) = gitignore.local {
            result.gitignore.local = local;
        }
    }

    for agent_name in &profile.remove_agents {
        anyhow::ensure!(
            result.agents.remove(agent_name).is_some(),
            "profile '{profile_name}' cannot remove unknown agent '{agent_name}'"
        );
    }
    for (agent_name, target_names) in &profile.remove_targets {
        let agent = result.agents.get_mut(agent_name).with_context(|| {
            format!(
                "profile '{profile_name}' cannot remove targets from unknown agent '{agent_name}'"
            )
        })?;
        for target_name in target_names {
            anyhow::ensure!(
                agent.targets.remove(target_name).is_some(),
                "profile '{profile_name}' cannot remove unknown target '{target_name}' from agent '{agent_name}'"
            );
        }
    }
    for server_name in &profile.remove_mcp_servers {
        anyhow::ensure!(
            result.mcp_servers.remove(server_name).is_some(),
            "profile '{profile_name}' cannot remove unknown MCP server '{server_name}'"
        );
    }

    Ok(result)
}

#[allow(clippy::too_many_arguments)]
fn materialize_profile_agent(
    profile_agent: &ProfileAgentConfig,
    inherited_enabled: Option<bool>,
    current: &Config,
    security_baseline: &Config,
    current_agent: Option<&AgentConfig>,
    baseline_agent: Option<&AgentConfig>,
    profile_name: &str,
    agent_name: &str,
    project_root: &Path,
) -> Result<AgentConfig> {
    let mut targets = BTreeMap::new();
    for (target_name, target) in &profile_agent.targets {
        targets.insert(
            target_name.clone(),
            merge_profile_target(
                None,
                target,
                profile_name,
                agent_name,
                target_name,
                project_root,
            )?,
        );
    }
    let mcp = match &profile_agent.mcp {
        Some(profile_mcp) => Some(merge_profile_agent_mcp(
            profile_name,
            agent_name,
            current.mcp.enabled,
            security_baseline.mcp.enabled,
            current_agent.and_then(|agent| agent.mcp.as_ref()),
            baseline_agent.and_then(|agent| agent.mcp.as_ref()),
            profile_mcp,
        )?),
        None => None,
    };
    let mut mcp_servers = BTreeMap::new();
    for (server_name, profile_server) in &profile_agent.mcp_servers {
        let merged_server = merge_profile_agent_mcp_server(
            profile_name,
            agent_name,
            server_name,
            current_agent.and_then(|agent| agent.mcp_servers.get(server_name)),
            baseline_agent.and_then(|agent| agent.mcp_servers.get(server_name)),
            current.mcp_servers.get(server_name),
            security_baseline.mcp_servers.get(server_name),
            profile_server,
        )?;
        mcp_servers.insert(server_name.clone(), merged_server);
    }
    Ok(AgentConfig {
        enabled: profile_agent.enabled.or(inherited_enabled).unwrap_or(true),
        description: profile_agent.description.clone().unwrap_or_default(),
        targets,
        mcp,
        mcp_servers,
    })
}

fn merge_profile_target(
    current: Option<&TargetConfig>,
    overlay: &ProfileTargetConfig,
    profile_name: &str,
    agent_name: &str,
    target_name: &str,
    project_root: &Path,
) -> Result<TargetConfig> {
    anyhow::ensure!(
        !(overlay.clear_pattern && overlay.pattern.is_some()),
        "profile '{profile_name}' both sets and clears pattern for target '{target_name}' of agent '{agent_name}'"
    );
    let mut target = match current {
        Some(current) => current.clone(),
        None => TargetConfig {
            source: overlay.source.clone().with_context(|| {
                format!("profile '{profile_name}' target '{target_name}' is missing source")
            })?,
            destination: overlay.destination.clone().with_context(|| {
                format!("profile '{profile_name}' target '{target_name}' is missing destination")
            })?,
            sync_type: overlay.sync_type.ok_or_else(|| {
                anyhow::anyhow!("profile '{profile_name}' target '{target_name}' is missing type")
            })?,
            pattern: None,
            exclude: Vec::new(),
            mappings: Vec::new(),
        },
    };
    let previous_sync_type = target.sync_type;
    let previous_source = target.source.clone();
    let effective_sync_type = overlay.sync_type.unwrap_or(previous_sync_type);
    let resolved_source = if let Some(source) = &overlay.source {
        Some(absolute_effective_source(source, project_root)?)
    } else if effective_sync_type != previous_sync_type {
        Some(absolute_effective_source(&previous_source, project_root)?)
    } else {
        None
    };
    if let Some(destination) = &overlay.destination {
        target.destination = destination.clone();
    }
    target.sync_type = effective_sync_type;
    if let Some(source) = resolved_source {
        target.source = relative_path_from(&source, project_root)?;
    }
    if overlay.clear_pattern {
        target.pattern = None;
    } else if let Some(pattern) = &overlay.pattern {
        target.pattern = Some(pattern.clone());
    }
    if let Some(exclude) = &overlay.exclude {
        target.exclude = exclude.clone();
    }
    if let Some(mappings) = &overlay.mappings {
        target.mappings = mappings.clone();
        for mapping in &mut target.mappings {
            let source = absolute_effective_source(&mapping.source, project_root)?;
            mapping.source = relative_path_from(&source, project_root)?;
        }
    }
    Ok(target)
}

fn relative_path_from(path: &Path, base: &Path) -> Result<String> {
    let path = canonicalize_profile_path_with_missing_tail(path)?;
    let base = canonicalize_profile_path_with_missing_tail(base)?;
    let path_components = path.components().collect::<Vec<_>>();
    let base_components = base.components().collect::<Vec<_>>();
    let common = path_components
        .iter()
        .zip(&base_components)
        .take_while(|(left, right)| left == right)
        .count();
    let mut relative = PathBuf::new();
    for component in &base_components[common..] {
        anyhow::ensure!(
            matches!(component, std::path::Component::Normal(_)),
            "Profile source and base root are on different filesystems"
        );
        relative.push("..");
    }
    for component in &path_components[common..] {
        anyhow::ensure!(
            matches!(component, std::path::Component::Normal(_)),
            "Profile source and base root are on different filesystems"
        );
        relative.push(component.as_os_str());
    }
    if relative.as_os_str().is_empty() {
        Ok(".".into())
    } else {
        Ok(relative.to_string_lossy().into_owned())
    }
}

fn canonicalize_profile_path_with_missing_tail(path: &Path) -> Result<PathBuf> {
    let absolute = absolute_lexical_path(path)?;
    let mut existing = absolute.as_path();
    let mut missing_components = Vec::new();
    loop {
        match fs::symlink_metadata(existing) {
            Ok(_) => {
                let mut canonical = existing
                    .canonicalize()
                    .with_context(|| format!("Failed to canonicalize {}", existing.display()))?;
                for component in missing_components.iter().rev() {
                    canonical.push(component);
                }
                return Ok(canonical);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                missing_components.push(PathBuf::from(
                    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- existing is an absolute lexically normalized path; this basename is appended only while resolving a canonical existing prefix.
                    existing
                        .file_name()
                        .context("profile path has no existing parent")?,
                ));
                existing = existing
                    .parent()
                    .context("profile path has no existing ancestor")?;
            }
            Err(error) => return Err(error.into()),
        }
    }
}

fn validate_profile_tombstones(profile: &Profile, profile_name: &str) -> Result<()> {
    let unique_agents = profile.remove_agents.iter().collect::<BTreeSet<_>>();
    anyhow::ensure!(
        unique_agents.len() == profile.remove_agents.len(),
        "profile '{profile_name}' removes the same agent more than once"
    );
    let unique_servers = profile.remove_mcp_servers.iter().collect::<BTreeSet<_>>();
    anyhow::ensure!(
        unique_servers.len() == profile.remove_mcp_servers.len(),
        "profile '{profile_name}' removes the same MCP server more than once"
    );
    for agent_name in &profile.remove_agents {
        anyhow::ensure!(
            !profile.agents.contains_key(agent_name)
                && !profile.remove_targets.contains_key(agent_name),
            "profile '{profile_name}' both removes and defines agent '{agent_name}'"
        );
    }
    for (agent_name, target_names) in &profile.remove_targets {
        let unique_targets = target_names.iter().collect::<BTreeSet<_>>();
        anyhow::ensure!(
            unique_targets.len() == target_names.len(),
            "profile '{profile_name}' removes the same target more than once for agent '{agent_name}'"
        );
        for target_name in target_names {
            anyhow::ensure!(
                !profile
                    .agents
                    .get(agent_name)
                    .is_some_and(|agent| agent.targets.contains_key(target_name)),
                "profile '{profile_name}' both removes and defines target '{target_name}' for agent '{agent_name}'"
            );
        }
    }
    for server_name in &profile.remove_mcp_servers {
        anyhow::ensure!(
            !profile.mcp_servers.contains_key(server_name),
            "profile '{profile_name}' both removes and defines MCP server '{server_name}'"
        );
    }
    Ok(())
}

fn resolve_profile_paths(
    profile: &mut Profile,
    profile_path: &Path,
    project_root: &Path,
) -> Result<()> {
    let profile_dir = profile_path
        .parent()
        .context("profile path has no parent directory")?;
    for (agent_name, agent) in &mut profile.agents {
        for (target_name, target) in &mut agent.targets {
            if let Some(source) = &mut target.source {
                *source = resolve_profile_source(
                    source,
                    profile_dir,
                    project_root,
                    &format!("agents.{agent_name}.targets.{target_name}.source"),
                )?;
            }
            if let Some(destination) = &mut target.destination {
                *destination = resolve_profile_destination(
                    destination,
                    profile_dir,
                    project_root,
                    &format!("agents.{agent_name}.targets.{target_name}.destination"),
                )?;
            }
            for (index, mapping) in target.mappings.iter_mut().flatten().enumerate() {
                mapping.source = resolve_profile_source(
                    &mapping.source,
                    profile_dir,
                    project_root,
                    &format!("agents.{agent_name}.targets.{target_name}.mappings[{index}].source"),
                )?;
                mapping.destination = resolve_profile_destination(
                    &mapping.destination,
                    profile_dir,
                    project_root,
                    &format!(
                        "agents.{agent_name}.targets.{target_name}.mappings[{index}].destination"
                    ),
                )?;
                let filename = crate::config::resolve_module_map_filename(mapping, agent_name);
                validate_profile_filename(
                    &filename,
                    &format!(
                        "agents.{agent_name}.targets.{target_name}.mappings[{index}].filename_override"
                    ),
                )?;
                let destination_dir =
                    absolute_lexical_path(&project_root.join(&mapping.destination))?;
                let output_path = destination_dir.join(filename);
                ensure_existing_path_is_within_project(
                    &output_path,
                    &absolute_lexical_path(project_root)?,
                )?;
            }
        }
        for (server_name, server) in &mut agent.mcp_servers {
            if let Some(command) = &mut server.command
                && (command.contains('/') || command.contains('\\') || command.contains(':'))
            {
                let resolved = resolve_profile_destination(
                    command,
                    profile_dir,
                    project_root,
                    &format!("agents.{agent_name}.mcp_servers.{server_name}.command"),
                )?;
                *command = if resolved.contains('/') {
                    resolved
                } else {
                    format!("./{resolved}")
                };
            }
        }
    }
    for (server_name, server) in &mut profile.mcp_servers {
        if let Some(command) = &mut server.command
            && (command.contains('/') || command.contains('\\') || command.contains(':'))
        {
            let resolved = resolve_profile_destination(
                command,
                profile_dir,
                project_root,
                &format!("mcp_servers.{server_name}.command"),
            )?;
            *command = if resolved.contains('/') {
                resolved
            } else {
                format!("./{resolved}")
            };
        }
    }
    Ok(())
}

fn validate_profile_filename(filename: &str, key: &str) -> Result<()> {
    anyhow::ensure!(
        !filename.is_empty()
            && filename != "."
            && filename != ".."
            && !filename.contains('/')
            && !filename.contains('\\')
            && !filename.contains(':')
            && !filename.contains('\0'),
        "Profile path {key} must be a single filename"
    );
    Ok(())
}

fn resolve_profile_source(
    value: &str,
    profile_dir: &Path,
    project_root: &Path,
    key: &str,
) -> Result<String> {
    let path = resolve_profile_path(value, profile_dir, project_root, key)?;
    let root = absolute_lexical_path(project_root)?;
    let relative = path
        .strip_prefix(&root)
        .with_context(|| format!("Profile path {key} escapes the project root"))?;
    Ok(relative.to_string_lossy().into_owned())
}

fn resolve_profile_destination(
    value: &str,
    profile_dir: &Path,
    project_root: &Path,
    key: &str,
) -> Result<String> {
    let path = resolve_profile_path(value, profile_dir, project_root, key)?;
    let root = absolute_lexical_path(project_root)?;
    let relative = path
        .strip_prefix(root)
        .with_context(|| format!("Profile path {key} escapes the project root"))?;
    Ok(relative.to_string_lossy().replace('\\', "/"))
}

fn resolve_profile_path(
    value: &str,
    profile_dir: &Path,
    project_root: &Path,
    key: &str,
) -> Result<PathBuf> {
    let root = absolute_lexical_path(project_root)?;
    let candidate = normalize_profile_relative_path(value, key, profile_dir, &root)?;
    anyhow::ensure!(
        candidate.starts_with(&root),
        "Profile path {key} escapes the project root"
    );
    ensure_existing_path_is_within_project(&candidate, &root)
        .with_context(|| format!("Invalid profile path {key}"))?;
    Ok(candidate)
}

fn normalize_profile_relative_path(
    value: &str,
    key: &str,
    profile_dir: &Path,
    project_root: &Path,
) -> Result<PathBuf> {
    anyhow::ensure!(
        !value.starts_with('/')
            && !value.starts_with('\\')
            && !value.contains(':')
            && !value.contains('\0'),
        "Profile path {key} must be a relative path"
    );
    let mut normalized = absolute_lexical_path(profile_dir)?;
    anyhow::ensure!(
        normalized.starts_with(project_root),
        "Profile directory escapes the project root"
    );
    for component in value.replace('\\', "/").split('/') {
        match component {
            "" | "." => {}
            ".." => {
                anyhow::ensure!(
                    normalized != project_root,
                    "Profile path {key} escapes the project root"
                );
                normalized.pop();
            }
            component => normalized.push(component),
        }
    }
    Ok(normalized)
}

fn absolute_lexical_path(path: &Path) -> Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::Prefix(_) | std::path::Component::RootDir => {
                normalized.push(component.as_os_str());
            }
            std::path::Component::CurDir => {}
            std::path::Component::Normal(_) => normalized.push(component.as_os_str()),
            std::path::Component::ParentDir => {
                if !matches!(
                    normalized.components().next_back(),
                    Some(std::path::Component::Normal(_))
                ) {
                    anyhow::bail!("Profile path escapes its root");
                }
                normalized.pop();
            }
        }
    }
    Ok(normalized)
}

fn ensure_existing_path_is_within_project(candidate: &Path, root: &Path) -> Result<()> {
    let canonical_root = root
        .canonicalize()
        .with_context(|| format!("Project root not found: {}", root.display()))?;
    let mut existing = candidate;
    loop {
        match fs::symlink_metadata(existing) {
            Ok(_) => {
                let canonical = existing.canonicalize().with_context(|| {
                    format!("Could not resolve existing path: {}", existing.display())
                })?;
                anyhow::ensure!(
                    canonical.starts_with(&canonical_root),
                    "Existing profile path resolves outside the project root"
                );
                return Ok(());
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                existing = existing
                    .parent()
                    .context("Profile path has no existing parent")?;
            }
            Err(error) => return Err(error.into()),
        }
    }
}

fn record_profile_origins(profile: &Profile, name: &str, origins: &mut BTreeMap<String, String>) {
    for agent_name in &profile.remove_agents {
        origins.insert(format!("agents.{agent_name}"), name.to_string());
    }
    for (agent_name, agent) in &profile.agents {
        origins.insert(format!("agents.{agent_name}"), name.to_string());
        for (target_name, target) in &agent.targets {
            if target.has_overrides() {
                origins.insert(
                    format!("agents.{agent_name}.targets.{target_name}"),
                    name.to_string(),
                );
            }
        }
        if agent.mcp.is_some() {
            origins.insert(format!("agents.{agent_name}.mcp"), name.to_string());
        }
        for server_name in agent.mcp_servers.keys() {
            origins.insert(
                format!("agents.{agent_name}.mcp_servers.{server_name}"),
                name.to_string(),
            );
        }
    }
    for (agent_name, target_names) in &profile.remove_targets {
        for target_name in target_names {
            origins.insert(
                format!("agents.{agent_name}.targets.{target_name}"),
                name.to_string(),
            );
        }
    }
    for server_name in profile.mcp_servers.keys() {
        origins.insert(format!("mcp_servers.{server_name}"), name.to_string());
    }
    if profile.mcp.is_some() {
        origins.insert("mcp".into(), name.into());
    }
    if profile.gitignore.is_some() {
        origins.insert("gitignore".into(), name.into());
    }
}

fn merge_profile_server(
    profile_name: &str,
    server_name: &str,
    current: Option<&McpServerConfig>,
    security_baseline: Option<&McpServerConfig>,
    overlay: &ProfileMcpServerConfig,
) -> Result<McpServerConfig> {
    let mut result = current
        .or(security_baseline)
        .cloned()
        .unwrap_or_else(|| McpServerConfig {
            command: None,
            args: Vec::new(),
            env: BTreeMap::new(),
            url: None,
            headers: BTreeMap::new(),
            transport_type: None,
            disabled: false,
        });
    if let Some(command) = &overlay.command {
        result.command = Some(command.clone());
    }
    if let Some(args) = &overlay.args {
        result.args = args.clone();
    }
    if let Some(env) = &overlay.env {
        result.env.extend(env.clone());
    }
    if let Some(url) = &overlay.url {
        result.url = Some(url.clone());
    }
    if let Some(headers) = &overlay.headers {
        result.headers.extend(headers.clone());
    }
    if let Some(transport_type) = &overlay.transport_type {
        result.transport_type = Some(transport_type.clone());
    }
    let previously_disabled = current
        .into_iter()
        .chain(security_baseline)
        .any(|server| server.disabled);
    if previously_disabled && overlay.disabled == Some(false) {
        anyhow::bail!(
            "profile '{profile_name}' cannot enable previously disabled MCP server '{server_name}'"
        );
    }
    if let Some(disabled) = overlay.disabled {
        result.disabled = disabled;
    } else if previously_disabled {
        result.disabled = true;
    }

    for protected in current.into_iter().chain(security_baseline) {
        preserve_referenced_map_values(
            profile_name,
            server_name,
            "env",
            &protected.env,
            &mut result.env,
            crate::secrets::contains_environment_reference,
        )?;
        preserve_referenced_map_values(
            profile_name,
            server_name,
            "headers",
            &protected.headers,
            &mut result.headers,
            crate::secrets::contains_environment_reference,
        )?;
        if protected
            .command
            .as_deref()
            .is_some_and(crate::secrets::contains_environment_reference)
        {
            preserve_referenced_option(
                profile_name,
                server_name,
                "command",
                &protected.command,
                &mut result.command,
            )?;
        }
        if protected
            .url
            .as_deref()
            .is_some_and(crate::secrets::contains_environment_reference)
        {
            preserve_referenced_option(
                profile_name,
                server_name,
                "url",
                &protected.url,
                &mut result.url,
            )?;
        }
        if protected
            .args
            .iter()
            .any(|arg| crate::secrets::contains_environment_reference(arg))
            && result.args != protected.args
        {
            anyhow::bail!(
                "profile '{profile_name}' cannot replace a base secret reference in MCP server '{server_name}' (args); preserve the base reference"
            );
        }
    }

    Ok(result)
}

fn merge_profile_agent_mcp(
    profile_name: &str,
    agent_name: &str,
    current_global_enabled: bool,
    baseline_global_enabled: bool,
    current_agent_mcp: Option<&AgentMcpConfig>,
    baseline_agent_mcp: Option<&AgentMcpConfig>,
    overlay: &ProfileMcpGlobalConfig,
) -> Result<AgentMcpConfig> {
    let mut result = current_agent_mcp.cloned().unwrap_or_default();
    let disabled_by_agent = current_agent_mcp.and_then(|m| m.enabled) == Some(false)
        || baseline_agent_mcp.and_then(|m| m.enabled) == Some(false);
    let baseline_agent_explicitly_enabled =
        baseline_agent_mcp.and_then(|m| m.enabled) == Some(true);
    let disabled_by_global =
        (!current_global_enabled || !baseline_global_enabled) && !baseline_agent_explicitly_enabled;
    if (disabled_by_agent || disabled_by_global) && overlay.enabled == Some(true) {
        anyhow::bail!(
            "profile '{profile_name}' cannot enable MCP disabled by the base config for agent '{agent_name}'"
        );
    }
    if let Some(enabled) = overlay.enabled {
        result.enabled = Some(enabled);
    }
    if let Some(merge_strategy) = overlay.merge_strategy {
        result.merge_strategy = Some(merge_strategy);
    }
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
fn merge_profile_agent_mcp_server(
    profile_name: &str,
    agent_name: &str,
    server_name: &str,
    current_override: Option<&AgentMcpServerOverride>,
    baseline_override: Option<&AgentMcpServerOverride>,
    current_global: Option<&McpServerConfig>,
    baseline_global: Option<&McpServerConfig>,
    overlay: &ProfileMcpServerConfig,
) -> Result<AgentMcpServerOverride> {
    let mut result = current_override
        .or(baseline_override)
        .cloned()
        .unwrap_or_default();
    if let Some(command) = &overlay.command {
        result.command = Some(command.clone());
    }
    if let Some(args) = &overlay.args {
        result.args = Some(args.clone());
    }
    if let Some(env) = &overlay.env {
        result
            .env
            .get_or_insert_with(BTreeMap::new)
            .extend(env.clone());
    }
    if let Some(url) = &overlay.url {
        result.url = Some(url.clone());
    }
    if let Some(headers) = &overlay.headers {
        result
            .headers
            .get_or_insert_with(BTreeMap::new)
            .extend(headers.clone());
    }
    if let Some(transport_type) = &overlay.transport_type {
        result.transport_type = Some(transport_type.clone());
    }

    let baseline_override_enabled = baseline_override.and_then(|s| s.disabled) == Some(false);
    let previously_disabled = current_override.and_then(|s| s.disabled) == Some(true)
        || baseline_override.and_then(|s| s.disabled) == Some(true)
        || (!baseline_override_enabled
            && current_global
                .into_iter()
                .chain(baseline_global)
                .any(|server| server.disabled));
    if previously_disabled && overlay.disabled == Some(false) {
        anyhow::bail!(
            "profile '{profile_name}' cannot enable previously disabled MCP server '{server_name}' for agent '{agent_name}'"
        );
    }
    if let Some(disabled) = overlay.disabled {
        result.disabled = Some(disabled);
    } else if current_override.and_then(|s| s.disabled) == Some(true)
        || baseline_override.and_then(|s| s.disabled) == Some(true)
    {
        result.disabled = Some(true);
    }

    for protected in current_override.into_iter().chain(baseline_override) {
        if let Some(protected_env) = &protected.env {
            let target_env = result.env.get_or_insert_with(BTreeMap::new);
            preserve_referenced_map_values(
                profile_name,
                server_name,
                "env",
                protected_env,
                target_env,
                crate::secrets::contains_environment_reference,
            )?;
        }
        if let Some(protected_headers) = &protected.headers {
            let target_headers = result.headers.get_or_insert_with(BTreeMap::new);
            preserve_referenced_map_values(
                profile_name,
                server_name,
                "headers",
                protected_headers,
                target_headers,
                crate::secrets::contains_environment_reference,
            )?;
        }
        if protected
            .command
            .as_deref()
            .is_some_and(crate::secrets::contains_environment_reference)
        {
            preserve_referenced_option(
                profile_name,
                server_name,
                "command",
                &protected.command,
                &mut result.command,
            )?;
        }
        if protected
            .url
            .as_deref()
            .is_some_and(crate::secrets::contains_environment_reference)
        {
            preserve_referenced_option(
                profile_name,
                server_name,
                "url",
                &protected.url,
                &mut result.url,
            )?;
        }
        if let Some(protected_args) = &protected.args
            && protected_args
                .iter()
                .any(|arg| crate::secrets::contains_environment_reference(arg))
            && result.args.as_ref() != Some(protected_args)
        {
            anyhow::bail!(
                "profile '{profile_name}' cannot replace a base secret reference in MCP server '{server_name}' (args); preserve the base reference"
            );
        }
    }

    for protected in current_global.into_iter().chain(baseline_global) {
        if let Some(target_env) = result.env.as_ref() {
            for (key, value) in &protected.env {
                if crate::secrets::contains_environment_reference(value)
                    && target_env.get(key).is_some_and(|v| v != value)
                {
                    anyhow::bail!(
                        "profile '{profile_name}' cannot replace a base secret reference in MCP server '{server_name}' (env); preserve the base reference"
                    );
                }
            }
        }
        if let Some(target_headers) = result.headers.as_ref() {
            for (key, value) in &protected.headers {
                if crate::secrets::contains_environment_reference(value)
                    && target_headers.get(key).is_some_and(|v| v != value)
                {
                    anyhow::bail!(
                        "profile '{profile_name}' cannot replace a base secret reference in MCP server '{server_name}' (headers); preserve the base reference"
                    );
                }
            }
        }
        if let Some(protected_cmd) = protected
            .command
            .as_deref()
            .filter(|c| crate::secrets::contains_environment_reference(c))
            && result
                .command
                .as_deref()
                .is_some_and(|c| c != protected_cmd)
        {
            anyhow::bail!(
                "profile '{profile_name}' cannot replace a base secret reference in MCP server '{server_name}' (command); preserve the base reference"
            );
        }
        if let Some(protected_url) = protected
            .url
            .as_deref()
            .filter(|u| crate::secrets::contains_environment_reference(u))
            && result.url.as_deref().is_some_and(|u| u != protected_url)
        {
            anyhow::bail!(
                "profile '{profile_name}' cannot replace a base secret reference in MCP server '{server_name}' (url); preserve the base reference"
            );
        }
        if protected
            .args
            .iter()
            .any(|arg| crate::secrets::contains_environment_reference(arg))
            && result.args.as_ref().is_some_and(|a| a != &protected.args)
        {
            anyhow::bail!(
                "profile '{profile_name}' cannot replace a base secret reference in MCP server '{server_name}' (args); preserve the base reference"
            );
        }
    }

    Ok(result)
}

fn preserve_referenced_map_values(
    profile_name: &str,
    server_name: &str,
    field: &str,
    base: &BTreeMap<String, String>,
    overlay: &mut BTreeMap<String, String>,
    has_reference: fn(&str) -> bool,
) -> Result<()> {
    for (key, value) in base {
        if !has_reference(value) {
            continue;
        }
        match overlay.get(key) {
            Some(overlay_value) if overlay_value != value => anyhow::bail!(
                "profile '{profile_name}' cannot replace a base secret reference in MCP server '{server_name}' ({field}); preserve the base reference"
            ),
            Some(_) => {}
            None => {
                overlay.insert(key.clone(), value.clone());
            }
        }
    }
    Ok(())
}

fn preserve_referenced_option(
    profile_name: &str,
    server_name: &str,
    field: &str,
    base: &Option<String>,
    overlay: &mut Option<String>,
) -> Result<()> {
    match (base, overlay.as_ref()) {
        (Some(base_value), Some(overlay_value)) if base_value != overlay_value => {
            anyhow::bail!(
                "profile '{profile_name}' cannot replace a base secret reference in MCP server '{server_name}' ({field}); preserve the base reference"
            );
        }
        (Some(base_value), None) => *overlay = Some(base_value.clone()),
        _ => {}
    }
    Ok(())
}

/// Show profile information without applying it.
#[derive(Debug, Clone, Serialize)]
pub struct ProfileInfo {
    /// Profile name.
    pub name: String,
    /// Human-readable description.
    pub description: String,
    /// Parent profile if this profile extends another.
    pub extends: Option<String>,
    /// Number of agents defined in this profile.
    pub agent_count: usize,
    /// Number of MCP servers defined in this profile.
    pub mcp_server_count: usize,
}

/// Get information about a profile without loading the full chain.
pub fn get_profile_info(profiles_dir: &Path, name: &str) -> Result<ProfileInfo> {
    let profile = load_profile(profiles_dir, name)?;
    Ok(ProfileInfo {
        name: name.to_string(),
        description: profile.description,
        extends: profile.extends,
        agent_count: profile.agents.len(),
        mcp_server_count: profile.mcp_servers.len(),
    })
}

/// Validate that a profile chain is resolvable (no missing profiles, no cycles).
pub fn validate_profile_chain(profiles_dir: &Path, name: &str) -> Result<()> {
    resolve_profile_chain(profiles_dir, name)?;
    Ok(())
}

/// Get the profiles directory for a given project root.
pub fn profiles_dir_for_project(project_root: &Path) -> PathBuf {
    project_root.join(".agents").join(PROFILES_DIR)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::TargetConfig;
    use tempfile::TempDir;

    fn create_test_profiles(temp_dir: &TempDir, profiles: &[(&str, &str)]) {
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        fs::create_dir_all(&profiles_dir).unwrap();
        for (name, content) in profiles {
            let path = profiles_dir.join(format!("{name}.toml"));
            fs::write(&path, format!("schema_version = 1\n{content}")).unwrap();
        }
    }

    fn base_config() -> Config {
        let mut config = Config::default();
        let mut agent = AgentConfig {
            description: "Base agent".to_string(),
            ..Default::default()
        };
        let target = TargetConfig {
            source: "source.md".to_string(),
            destination: "dest.md".to_string(),
            sync_type: crate::config::SyncType::Symlink,
            pattern: None,
            exclude: Vec::new(),
            mappings: Vec::new(),
        };
        agent.targets.insert("instructions".to_string(), target);
        config.agents.insert("test".to_string(), agent);
        config
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn active_profile_resolution_preserves_non_utf8_project_root() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir
            .path()
            .join(OsString::from_vec(b"project-\x80".to_vec()));
        let agents_dir = project_root.join(".agents");
        let profiles_dir = agents_dir.join(PROFILES_DIR);
        fs::create_dir_all(&profiles_dir).unwrap();
        let source_path = agents_dir.join("source.md");
        fs::write(&source_path, "source").unwrap();

        let config_path = agents_dir.join("agentsync.toml");
        fs::write(
            &config_path,
            r#"
[profiles]
active = ["description-only"]

[agents.test.targets.instructions]
source = "source.md"
destination = "AGENTS.md"
type = "symlink"
"#,
        )
        .unwrap();
        fs::write(
            profiles_dir.join("description-only.toml"),
            "schema_version = 1\ndescription = \"Description only\"\n",
        )
        .unwrap();

        let resolved = resolve_project_config(&config_path).unwrap();
        let source_root = resolved.config.source_dir(&config_path);
        let target = &resolved.config.agents["test"].targets["instructions"];
        let resolved_source = source_root.join(&target.source);

        assert_eq!(source_root, project_root.canonicalize().unwrap());
        assert_eq!(
            resolved_source.canonicalize().unwrap(),
            source_path.canonicalize().unwrap()
        );
    }

    #[cfg(unix)]
    #[test]
    fn profile_and_module_map_sources_keep_the_same_canonical_base() {
        use std::os::unix::fs::symlink;

        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();
        let source_root = project_root.join("real/sub");
        fs::create_dir_all(&source_root).unwrap();
        fs::write(source_root.join("placeholder.md"), "placeholder").unwrap();
        let alias = project_root.join("alias");
        symlink(&source_root, &alias).unwrap();
        let readme_path = project_root.join("README.md");
        fs::write(&readme_path, "readme").unwrap();

        let profiles_dir = project_root.join(".agents").join(PROFILES_DIR);
        fs::create_dir_all(&profiles_dir).unwrap();
        let config_path = project_root.join("agentsync.toml");
        fs::write(
            &config_path,
            r#"
source_dir = "alias"

[profiles]
active = ["readme"]

[agents.test.targets.instructions]
source = "placeholder.md"
destination = "AGENTS.md"
type = "symlink"

[agents.test.targets.modules]
source = "placeholder.md"
destination = "modules"
type = "module-map"
mappings = [{ source = "placeholder.md", destination = "src" }]
"#,
        )
        .unwrap();
        fs::write(
            profiles_dir.join("readme.toml"),
            r#"
schema_version = 1

[agents.test.targets.instructions]
source = "../../README.md"

[agents.test.targets.modules]
mappings = [{ source = "../../README.md", destination = "src" }]
"#,
        )
        .unwrap();

        let resolved = resolve_project_config(&config_path).unwrap();
        let source_root = resolved.config.source_dir(&config_path);
        let instruction = &resolved.config.agents["test"].targets["instructions"];
        let module_mapping = &resolved.config.agents["test"].targets["modules"].mappings[0];

        assert_eq!(
            source_root
                .join(&instruction.source)
                .canonicalize()
                .unwrap(),
            readme_path.canonicalize().unwrap()
        );
        assert_eq!(
            source_root
                .join(&module_mapping.source)
                .canonicalize()
                .unwrap(),
            readme_path.canonicalize().unwrap()
        );
    }

    #[test]
    fn conflicting_active_profiles_fail_with_both_origins() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[
                (
                    "backend",
                    r#"
[agents.test.targets.instructions]
source = "backend.md"
destination = "backend.md"
type = "symlink"
"#,
                ),
                (
                    "frontend",
                    r#"
[agents.test.targets.instructions]
source = "frontend.md"
destination = "frontend.md"
type = "symlink"
"#,
                ),
            ],
        );

        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        let result = apply_profiles(
            &base_config(),
            &profiles_dir,
            &["backend".into(), "frontend".into()],
            temp_dir.path(),
        );

        let error = result.unwrap_err().to_string();
        assert!(error.contains("backend"), "{error}");
        assert!(error.contains("frontend"), "{error}");
        assert!(
            error.contains("agents.test.targets.instructions.destination"),
            "{error}"
        );
    }

    #[test]
    fn profile_conflict_error_does_not_expose_secret_references() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[
                (
                    "first",
                    "[mcp_servers.fixture.env]\nTOKEN = \"${PROFILE_SECRET_CANARY_A}\"\n",
                ),
                (
                    "second",
                    "[mcp_servers.fixture.env]\nTOKEN = \"${PROFILE_SECRET_CANARY_B}\"\n",
                ),
            ],
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);

        let error = apply_profiles(
            &base_config(),
            &profiles_dir,
            &["first".into(), "second".into()],
            temp_dir.path(),
        )
        .unwrap_err();
        let message = format!("{error:#}");
        assert!(message.contains("mcp_servers.fixture.env.TOKEN"));
        assert!(!message.contains("PROFILE_SECRET_CANARY_A"));
        assert!(!message.contains("PROFILE_SECRET_CANARY_B"));
    }

    #[test]
    fn child_profile_can_override_parent_key_with_provenance() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[
                (
                    "base",
                    r#"
[agents.test.targets.instructions]
source = "base.md"
destination = "instructions.md"
type = "symlink"
pattern = "**/*.md"
exclude = ["private/**"]
"#,
                ),
                (
                    "child",
                    r#"
extends = "base"

[agents.test.targets.instructions]
destination = "child.md"
"#,
                ),
            ],
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);

        let result = apply_profile(&base_config(), &profiles_dir, "child").unwrap();
        let expected_source =
            canonicalize_profile_path_with_missing_tail(&profiles_dir.join("base.md")).unwrap();
        assert_eq!(result.applied_profiles, vec!["base", "child"]);
        assert_eq!(
            Path::new(&result.config.agents["test"].targets["instructions"].source),
            expected_source.as_path()
        );
        assert_eq!(
            result.config.agents["test"].targets["instructions"].destination,
            "profiles/child.md"
        );
        assert_eq!(
            result.config.agents["test"].targets["instructions"].pattern,
            Some("**/*.md".into())
        );
        assert_eq!(
            result.config.agents["test"].targets["instructions"].exclude,
            vec!["private/**"]
        );
        assert_eq!(result.origins["agents.test.targets.instructions"], "child");
    }

    #[test]
    fn profile_tombstones_remove_inherited_agents_targets_and_mcp_servers() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[(
                "remove-inherited",
                r#"
remove_agents = ["other"]
remove_mcp_servers = ["legacy"]

[remove_targets]
test = ["instructions"]
"#,
            )],
        );

        let mut base = base_config();
        base.agents
            .insert("other".into(), base.agents["test"].clone());
        base.mcp_servers.insert(
            "legacy".into(),
            McpServerConfig {
                command: Some("legacy-server".into()),
                args: Vec::new(),
                env: BTreeMap::new(),
                url: None,
                headers: BTreeMap::new(),
                transport_type: None,
                disabled: false,
            },
        );

        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        let result = apply_profile(&base, &profiles_dir, "remove-inherited").unwrap();
        assert!(!result.config.agents.contains_key("other"));
        assert!(
            !result.config.agents["test"]
                .targets
                .contains_key("instructions")
        );
        assert!(!result.config.mcp_servers.contains_key("legacy"));
    }

    #[test]
    fn profiles_can_compose_non_overlapping_tombstones() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[
                ("remove-agent", "remove_agents = [\"other\"]\n"),
                (
                    "remove-target",
                    "[remove_targets]\ntest = [\"instructions\"]\n",
                ),
                ("remove-server", "remove_mcp_servers = [\"legacy\"]\n"),
            ],
        );
        let mut base = base_config();
        base.agents
            .insert("other".into(), base.agents["test"].clone());
        base.mcp_servers.insert(
            "legacy".into(),
            McpServerConfig {
                command: Some("legacy-server".into()),
                args: Vec::new(),
                env: BTreeMap::new(),
                url: None,
                headers: BTreeMap::new(),
                transport_type: None,
                disabled: false,
            },
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);

        let result = apply_profiles(
            &base,
            &profiles_dir,
            &[
                "remove-agent".into(),
                "remove-target".into(),
                "remove-server".into(),
            ],
            temp_dir.path(),
        )
        .unwrap();

        assert!(!result.config.agents.contains_key("other"));
        assert!(
            !result.config.agents["test"]
                .targets
                .contains_key("instructions")
        );
        assert!(!result.config.mcp_servers.contains_key("legacy"));
    }

    #[test]
    fn profile_omissions_preserve_disabled_agent_and_mcp_server() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[
                (
                    "partial-overlay",
                    r#"
[agents.test.targets.extra]
source = "source.md"
destination = "extra.md"
type = "symlink"

[mcp_servers.legacy]
command = "updated-command"
"#,
                ),
                (
                    "replace-with-omitted-enabled",
                    "replace_agents = true\n\n[agents.test]\ndescription = \"Changed but still disabled\"\n",
                ),
            ],
        );
        let mut base = base_config();
        base.agents.get_mut("test").unwrap().enabled = false;
        base.mcp_servers.insert(
            "legacy".into(),
            McpServerConfig {
                command: Some("legacy-command".into()),
                args: Vec::new(),
                env: BTreeMap::new(),
                url: None,
                headers: BTreeMap::new(),
                transport_type: None,
                disabled: true,
            },
        );

        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        let result = apply_profile(&base, &profiles_dir, "partial-overlay").unwrap();
        assert!(!result.config.agents["test"].enabled);
        assert!(result.config.mcp_servers["legacy"].disabled);
        assert_eq!(
            result.config.mcp_servers["legacy"].command.as_deref(),
            Some("updated-command")
        );

        let replacement =
            apply_profile(&base, &profiles_dir, "replace-with-omitted-enabled").unwrap();
        assert!(!replacement.config.agents["test"].enabled);
    }

    #[test]
    fn profiles_cannot_reenable_disabled_agent_or_mcp_server() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[
                ("enable-agent", "[agents.test]\nenabled = true\n"),
                ("enable-server", "[mcp_servers.legacy]\ndisabled = false\n"),
            ],
        );
        let mut base = base_config();
        base.agents.get_mut("test").unwrap().enabled = false;
        base.mcp_servers.insert(
            "legacy".into(),
            McpServerConfig {
                command: Some("legacy-command".into()),
                args: Vec::new(),
                env: BTreeMap::new(),
                url: None,
                headers: BTreeMap::new(),
                transport_type: None,
                disabled: true,
            },
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);

        assert!(
            apply_profile(&base, &profiles_dir, "enable-agent")
                .unwrap_err()
                .to_string()
                .contains("cannot enable previously disabled agent")
        );
        assert!(
            apply_profile(&base, &profiles_dir, "enable-server")
                .unwrap_err()
                .to_string()
                .contains("cannot enable previously disabled MCP server")
        );
    }

    #[test]
    fn child_profile_cannot_reenable_base_disabled_agent_after_tombstone() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[
                ("remove-agent", "remove_agents = [\"test\"]\n"),
                (
                    "readd-agent",
                    "extends = \"remove-agent\"\n\n[agents.test]\ndescription = \"Re-added\"\n",
                ),
            ],
        );
        let mut base = base_config();
        base.agents.get_mut("test").unwrap().enabled = false;
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);

        let result = apply_profile(&base, &profiles_dir, "readd-agent").unwrap();
        assert!(!result.config.agents["test"].enabled);
    }

    #[test]
    fn child_profile_cannot_reenable_base_disabled_mcp_after_tombstone() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[
                ("remove-server", "remove_mcp_servers = [\"legacy\"]\n"),
                (
                    "readd-server",
                    "extends = \"remove-server\"\n\n[mcp_servers.legacy]\ncommand = \"new-command\"\n",
                ),
            ],
        );
        let mut base = base_config();
        base.mcp_servers.insert(
            "legacy".into(),
            McpServerConfig {
                command: Some("legacy-command".into()),
                args: Vec::new(),
                env: BTreeMap::new(),
                url: None,
                headers: BTreeMap::new(),
                transport_type: None,
                disabled: true,
            },
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);

        let result = apply_profile(&base, &profiles_dir, "readd-server").unwrap();
        assert!(result.config.mcp_servers["legacy"].disabled);
    }

    #[test]
    fn child_profile_cannot_replace_base_secret_reference_after_tombstone() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[
                ("remove-server", "remove_mcp_servers = [\"legacy\"]\n"),
                (
                    "replace-reference",
                    "extends = \"remove-server\"\n\n[mcp_servers.legacy.env]\nTOKEN = \"${CHILD_SECRET_CANARY}\"\n",
                ),
            ],
        );
        let mut base = base_config();
        base.mcp_servers.insert(
            "legacy".into(),
            McpServerConfig {
                command: Some("legacy-command".into()),
                args: Vec::new(),
                env: BTreeMap::from([("TOKEN".into(), "${BASE_SECRET_CANARY}".into())]),
                url: None,
                headers: BTreeMap::new(),
                transport_type: None,
                disabled: false,
            },
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);

        let error = apply_profile(&base, &profiles_dir, "replace-reference").unwrap_err();
        let message = format!("{error:#}");
        assert!(message.contains("base secret reference"));
        assert!(!message.contains("BASE_SECRET_CANARY"));
        assert!(!message.contains("CHILD_SECRET_CANARY"));
    }

    #[test]
    fn profile_paths_reject_project_escape() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[(
                "escape",
                r#"
[agents.test.targets.instructions]
source = "../../../outside.md"
destination = "dest.md"
type = "symlink"
"#,
            )],
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);

        let error = apply_profile(&base_config(), &profiles_dir, "escape").unwrap_err();
        assert!(error.to_string().contains("escapes the project root"));
    }

    #[test]
    fn profile_mcp_command_paths_are_relative_and_project_bounded() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[
                (
                    "local-command",
                    "[mcp_servers.fixture]\ncommand = \"./bin/server\"\n",
                ),
                (
                    "escape-command",
                    "[mcp_servers.fixture]\ncommand = \"../../outside/bin/server\"\n",
                ),
                (
                    "root-command",
                    "[mcp_servers.fixture]\ncommand = \"../local-server\"\n",
                ),
            ],
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);

        let local = apply_profile(&base_config(), &profiles_dir, "local-command").unwrap();
        assert_eq!(
            local.config.mcp_servers["fixture"].command.as_deref(),
            Some("profiles/bin/server")
        );
        let root_command = apply_profile(&base_config(), &profiles_dir, "root-command").unwrap();
        assert_eq!(
            root_command.config.mcp_servers["fixture"]
                .command
                .as_deref(),
            Some("./local-server")
        );
        let escape = apply_profile(&base_config(), &profiles_dir, "escape-command").unwrap_err();
        assert!(escape.to_string().contains("escapes the project root"));
    }

    #[test]
    fn equivalent_profile_mcp_command_paths_do_not_conflict() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[
                (
                    "dot-path",
                    "[mcp_servers.fixture]\ncommand = \"./bin/server\"\n",
                ),
                (
                    "plain-path",
                    "[mcp_servers.fixture]\ncommand = \"bin/server\"\n",
                ),
            ],
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);

        let result = apply_profiles(
            &base_config(),
            &profiles_dir,
            &["dot-path".into(), "plain-path".into()],
            temp_dir.path(),
        )
        .unwrap();

        assert_eq!(
            result.config.mcp_servers["fixture"].command.as_deref(),
            Some("profiles/bin/server")
        );
    }

    #[cfg(unix)]
    #[test]
    fn profile_paths_reject_symlink_to_outside_project() {
        let temp_dir = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        create_test_profiles(
            &temp_dir,
            &[(
                "symlink-escape",
                r#"
[agents.test.targets.instructions]
source = "../linked/private.md"
destination = "dest.md"
type = "symlink"
"#,
            )],
        );
        fs::write(outside.path().join("private.md"), "OUTSIDE_PATH_CANARY").unwrap();
        std::os::unix::fs::symlink(outside.path(), temp_dir.path().join("linked")).unwrap();

        let error = apply_profile(&base_config(), &profiles_dir, "symlink-escape").unwrap_err();
        let message = format!("{error:#}");
        assert!(message.contains("outside the project root"));
        assert!(!message.contains("OUTSIDE_PATH_CANARY"));
    }

    #[cfg(unix)]
    #[test]
    fn profile_directory_symlink_to_outside_project_is_rejected() {
        let temp_dir = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        fs::write(
            outside.path().join("external.toml"),
            "schema_version = 1\ndescription = \"outside\"\n",
        )
        .unwrap();
        std::os::unix::fs::symlink(outside.path(), &profiles_dir).unwrap();

        let error = apply_profile(&base_config(), &profiles_dir, "external").unwrap_err();
        assert!(
            error
                .to_string()
                .to_ascii_lowercase()
                .contains("profile directory resolves outside")
        );
    }

    #[test]
    fn profile_schema_version_is_required_and_supported() {
        let temp_dir = TempDir::new().unwrap();
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        fs::create_dir_all(&profiles_dir).unwrap();
        fs::write(
            profiles_dir.join("unversioned.toml"),
            "description = \"legacy\"\n",
        )
        .unwrap();
        fs::write(
            profiles_dir.join("unsupported.toml"),
            "schema_version = 2\ndescription = \"future\"\n",
        )
        .unwrap();

        assert!(load_profile(&profiles_dir, "unversioned").is_err());
        assert!(
            load_profile(&profiles_dir, "unsupported")
                .unwrap_err()
                .to_string()
                .contains("supported version is 1")
        );
    }

    #[test]
    fn profile_mcp_server_debug_redacts_credentials_and_references() {
        let profile_server = ProfileMcpServerConfig {
            command: Some("--mode=read-${PROFILE_DEBUG_COMMAND_CANARY}".into()),
            args: Some(vec![
                "--token".into(),
                "PROFILE_DEBUG_ARGS_CANARY".into(),
                "--mode=read-${PROFILE_DEBUG_EMBEDDED_ARGS_CANARY}".into(),
            ]),
            env: Some(BTreeMap::from([(
                "TOKEN".into(),
                "PROFILE_DEBUG_ENV_CANARY".into(),
            )])),
            url: Some(
                "https://user:PROFILE_DEBUG_URL_CANARY@example.invalid/mcp?mode=read-${PROFILE_DEBUG_QUERY_CANARY}"
                    .into(),
            ),
            headers: Some(BTreeMap::from([(
                "Authorization".into(),
                "Bearer PROFILE_DEBUG_HEADER_CANARY".into(),
            )])),
            transport_type: None,
            disabled: None,
        };

        let debug = format!("{profile_server:?}");
        for canary in [
            "PROFILE_DEBUG_COMMAND_CANARY",
            "PROFILE_DEBUG_ARGS_CANARY",
            "PROFILE_DEBUG_EMBEDDED_ARGS_CANARY",
            "PROFILE_DEBUG_ENV_CANARY",
            "PROFILE_DEBUG_URL_CANARY",
            "PROFILE_DEBUG_QUERY_CANARY",
            "PROFILE_DEBUG_HEADER_CANARY",
        ] {
            assert!(!debug.contains(canary), "{canary} leaked in {debug}");
        }
    }

    #[test]
    fn test_list_profiles_empty() {
        let temp_dir = TempDir::new().unwrap();
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        fs::create_dir_all(&profiles_dir).unwrap();
        let profiles = list_profiles(&profiles_dir).unwrap();
        assert!(profiles.is_empty());
    }

    #[test]
    fn test_list_profiles() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[
                ("dev", r#"description = "Development""#),
                ("prod", r#"description = "Production""#),
            ],
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        let profiles = list_profiles(&profiles_dir).unwrap();
        assert_eq!(profiles, vec!["dev", "prod"]);
    }

    #[test]
    fn test_load_profile() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[(
                "dev",
                r#"
description = "Development profile"

[agents.test]
enabled = true
description = "Dev test agent"
"#,
            )],
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        let profile = load_profile(&profiles_dir, "dev").unwrap();
        assert_eq!(profile.description, "Development profile");
        assert_eq!(profile.agents.len(), 1);
    }

    #[test]
    fn test_profile_merge_adds_agent() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[(
                "add-agent",
                r#"
description = "Add new agent"

[agents.new_agent]
enabled = true
description = "New agent from profile"
"#,
            )],
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        let base = base_config();
        let result = apply_profile(&base, &profiles_dir, "add-agent").unwrap();
        assert!(result.config.agents.contains_key("test"));
        assert!(result.config.agents.contains_key("new_agent"));
    }

    #[test]
    fn test_profile_merge_overrides_agent() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[(
                "override",
                r#"
description = "Override existing agent"

[agents.test]
enabled = false
description = "Overridden agent"
"#,
            )],
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        let base = base_config();
        let result = apply_profile(&base, &profiles_dir, "override").unwrap();
        let agent = result.config.agents.get("test").unwrap();
        assert!(!agent.enabled);
        assert_eq!(agent.description, "Overridden agent");
    }

    #[test]
    fn partial_target_override_preserves_omitted_base_fields() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[(
                "destination-override",
                "[agents.test.targets.instructions]\ndestination = \"overridden.md\"\n",
            )],
        );
        let mut base = base_config();
        let target = base
            .agents
            .get_mut("test")
            .unwrap()
            .targets
            .get_mut("instructions")
            .unwrap();
        target.pattern = Some("**/*.md".into());
        target.exclude = vec!["private/**".into()];
        target.mappings = vec![ModuleMapping {
            source: "module.md".into(),
            destination: "modules/api".into(),
            filename_override: Some("API.md".into()),
        }];
        let original = target.clone();
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);

        let result = apply_profile(&base, &profiles_dir, "destination-override").unwrap();
        let target = &result.config.agents["test"].targets["instructions"];
        let project_root = canonicalize_profile_path_with_missing_tail(temp_dir.path()).unwrap();
        assert_eq!(
            target.source,
            project_root.join("source.md").to_string_lossy()
        );
        assert_eq!(target.destination, "profiles/overridden.md");
        assert_eq!(target.sync_type, original.sync_type);
        assert_eq!(target.pattern, original.pattern);
        assert_eq!(target.exclude, original.exclude);
        assert_eq!(target.mappings.len(), original.mappings.len());
        assert_eq!(
            target.mappings[0].source,
            project_root.join("module.md").to_string_lossy()
        );
        assert_eq!(
            target.mappings[0].destination,
            original.mappings[0].destination
        );
        assert_eq!(
            target.mappings[0].filename_override,
            original.mappings[0].filename_override
        );
    }

    #[test]
    fn clear_pattern_is_explicit_and_conflicts_with_another_profile_pattern() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[
                (
                    "clear-pattern",
                    "[agents.test.targets.instructions]\nclear_pattern = true\n",
                ),
                (
                    "set-pattern",
                    "[agents.test.targets.instructions]\npattern = \"**/*.md\"\n",
                ),
            ],
        );
        let mut base = base_config();
        base.agents
            .get_mut("test")
            .unwrap()
            .targets
            .get_mut("instructions")
            .unwrap()
            .pattern = Some("base/**/*.md".into());
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);

        let cleared = apply_profile(&base, &profiles_dir, "clear-pattern").unwrap();
        assert_eq!(
            cleared.config.agents["test"].targets["instructions"].pattern,
            None
        );
        let error = apply_profiles(
            &base,
            &profiles_dir,
            &["clear-pattern".into(), "set-pattern".into()],
            temp_dir.path(),
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("agents.test.targets.instructions.pattern")
        );
    }

    #[test]
    fn test_profile_cannot_replace_base_secret_reference() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[(
                "replace-secret",
                r#"
[mcp_servers.fixture]
command = "fixture-mcp"

[mcp_servers.fixture.env]
API_TOKEN = "literal-secret"
"#,
            )],
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        let mut base = base_config();
        let mut server = McpServerConfig {
            command: Some("fixture-mcp".into()),
            args: Vec::new(),
            env: BTreeMap::new(),
            url: None,
            headers: BTreeMap::new(),
            transport_type: None,
            disabled: false,
        };
        server
            .env
            .insert("API_TOKEN".into(), "${BASE_TOKEN}".into());
        base.mcp_servers.insert("fixture".into(), server);

        let error = apply_profile(&base, &profiles_dir, "replace-secret").unwrap_err();

        assert!(error.to_string().contains("secret reference"));
        assert!(!format!("{error:#}").contains("BASE_TOKEN"));
        assert!(!format!("{error:#}").contains("literal-secret"));
    }

    #[test]
    fn test_profile_cannot_replace_base_reference_with_another_reference() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[(
                "replace-secret",
                r#"
[mcp_servers.fixture]
command = "fixture-mcp"

[mcp_servers.fixture.env]
API_TOKEN = "${PROFILE_TOKEN}"
"#,
            )],
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        let mut base = base_config();
        let mut server = McpServerConfig {
            command: Some("fixture-mcp".into()),
            args: Vec::new(),
            env: BTreeMap::new(),
            url: None,
            headers: BTreeMap::new(),
            transport_type: None,
            disabled: false,
        };
        server
            .env
            .insert("API_TOKEN".into(), "${BASE_TOKEN}".into());
        base.mcp_servers.insert("fixture".into(), server);

        let error = apply_profile(&base, &profiles_dir, "replace-secret").unwrap_err();

        assert!(error.to_string().contains("secret reference"));
        assert!(!format!("{error:#}").contains("BASE_TOKEN"));
        assert!(!format!("{error:#}").contains("PROFILE_TOKEN"));
    }

    #[test]
    fn test_profile_preserves_omitted_base_secret_reference() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[(
                "override-server",
                r#"
[mcp_servers.fixture]
command = "fixture-mcp"
"#,
            )],
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        let mut base = base_config();
        let mut server = McpServerConfig {
            command: Some("fixture-mcp".into()),
            args: Vec::new(),
            env: BTreeMap::new(),
            url: None,
            headers: BTreeMap::new(),
            transport_type: None,
            disabled: false,
        };
        server
            .env
            .insert("API_TOKEN".into(), "${BASE_TOKEN}".into());
        base.mcp_servers.insert("fixture".into(), server);

        let result = apply_profile(&base, &profiles_dir, "override-server").unwrap();

        assert_eq!(
            result.config.mcp_servers["fixture"].env["API_TOKEN"],
            "${BASE_TOKEN}"
        );
    }

    #[test]
    fn test_profile_preserves_and_rejects_references_in_all_mcp_fields() {
        let empty_server = || McpServerConfig {
            command: None,
            args: Vec::new(),
            env: BTreeMap::new(),
            url: None,
            headers: BTreeMap::new(),
            transport_type: None,
            disabled: false,
        };

        for field in ["command", "url", "args", "headers"] {
            let mut base = empty_server();
            let mut replacement = empty_server();
            let mut expected = empty_server();
            match field {
                "command" => {
                    base.command = Some("tool-${PROFILE_BASE_COMMAND_REFERENCE}".into());
                    replacement.command =
                        Some("tool-${PROFILE_REPLACEMENT_COMMAND_REFERENCE}".into());
                    expected.command = base.command.clone();
                }
                "url" => {
                    base.url = Some("https://${PROFILE_BASE_URL_REFERENCE}/mcp".into());
                    replacement.url =
                        Some("https://${PROFILE_REPLACEMENT_URL_REFERENCE}/mcp".into());
                    expected.url = base.url.clone();
                }
                "args" => {
                    base.args = vec!["--token".into(), "${PROFILE_BASE_ARGS_REFERENCE}".into()];
                    replacement.args = vec![
                        "--token".into(),
                        "${PROFILE_REPLACEMENT_ARGS_REFERENCE}".into(),
                    ];
                    expected.args = base.args.clone();
                }
                "headers" => {
                    base.headers.insert(
                        "Authorization".into(),
                        "Bearer ${PROFILE_BASE_HEADER_REFERENCE}".into(),
                    );
                    replacement.headers.insert(
                        "Authorization".into(),
                        "Bearer ${PROFILE_REPLACEMENT_HEADER_REFERENCE}".into(),
                    );
                    expected.headers = base.headers.clone();
                }
                _ => unreachable!(),
            }

            let preserved = merge_profile_server(
                "test-profile",
                "fixture",
                Some(&base),
                Some(&base),
                &ProfileMcpServerConfig::default(),
            )
            .unwrap();
            match field {
                "command" => assert_eq!(preserved.command, expected.command),
                "url" => assert_eq!(preserved.url, expected.url),
                "args" => assert_eq!(preserved.args, expected.args),
                "headers" => assert_eq!(preserved.headers, expected.headers),
                _ => unreachable!(),
            }

            let replacement_overlay = match field {
                "command" => ProfileMcpServerConfig {
                    command: replacement.command.clone(),
                    ..Default::default()
                },
                "url" => ProfileMcpServerConfig {
                    url: replacement.url.clone(),
                    ..Default::default()
                },
                "args" => ProfileMcpServerConfig {
                    args: Some(replacement.args.clone()),
                    ..Default::default()
                },
                "headers" => ProfileMcpServerConfig {
                    headers: Some(replacement.headers.clone()),
                    ..Default::default()
                },
                _ => unreachable!(),
            };
            let error = merge_profile_server(
                "test-profile",
                "fixture",
                Some(&base),
                Some(&base),
                &replacement_overlay,
            )
            .unwrap_err();
            assert!(error.to_string().contains(field));
            for canary in [
                "PROFILE_BASE_COMMAND_REFERENCE",
                "PROFILE_REPLACEMENT_COMMAND_REFERENCE",
                "PROFILE_BASE_URL_REFERENCE",
                "PROFILE_REPLACEMENT_URL_REFERENCE",
                "PROFILE_BASE_ARGS_REFERENCE",
                "PROFILE_REPLACEMENT_ARGS_REFERENCE",
                "PROFILE_BASE_HEADER_REFERENCE",
                "PROFILE_REPLACEMENT_HEADER_REFERENCE",
            ] {
                assert!(!format!("{error:#}").contains(canary));
            }
        }
    }

    #[test]
    fn test_profile_extends_chain() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[
                (
                    "base",
                    r#"
description = "Base profile"

[agents.base_agent]
enabled = true
description = "Base agent"
"#,
                ),
                (
                    "child",
                    r#"
description = "Child profile"
extends = "base"

[agents.child_agent]
enabled = true
description = "Child agent"
"#,
                ),
            ],
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        let base = Config::default();
        let result = apply_profile(&base, &profiles_dir, "child").unwrap();
        assert!(result.config.agents.contains_key("base_agent"));
        assert!(result.config.agents.contains_key("child_agent"));
        assert_eq!(result.applied_profiles, vec!["base", "child"]);
    }

    #[test]
    fn test_profile_cycle_detection() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[
                (
                    "a",
                    r#"
description = "Profile A"
extends = "b"
"#,
                ),
                (
                    "b",
                    r#"
description = "Profile B"
extends = "a"
"#,
                ),
            ],
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        let result = validate_profile_chain(&profiles_dir, "a");
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("Cycle detected"));
    }

    #[test]
    fn test_profile_missing_extends() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[(
                "child",
                r#"
description = "Child profile"
extends = "nonexistent"
"#,
            )],
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        let result = validate_profile_chain(&profiles_dir, "child");
        assert!(result.is_err());
    }

    #[test]
    fn test_replace_agents() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[(
                "replace",
                r#"
description = "Replace all agents"
replace_agents = true

[agents.only_this]
enabled = true
description = "Only this agent"
"#,
            )],
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        let base = base_config();
        let result = apply_profile(&base, &profiles_dir, "replace").unwrap();
        assert!(!result.config.agents.contains_key("test"));
        assert!(result.config.agents.contains_key("only_this"));
        assert_eq!(result.config.agents.len(), 1);
    }

    #[test]
    fn test_profile_info() {
        let temp_dir = TempDir::new().unwrap();
        create_test_profiles(
            &temp_dir,
            &[(
                "test",
                r#"
description = "Test profile"
extends = "base"

[agents.agent1]
enabled = true

[agents.agent2]
enabled = true

[mcp_servers.server1]
command = "npx"
"#,
            )],
        );
        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        let info = get_profile_info(&profiles_dir, "test").unwrap();
        assert_eq!(info.name, "test");
        assert_eq!(info.description, "Test profile");
        assert_eq!(info.extends, Some("base".to_string()));
        assert_eq!(info.agent_count, 2);
        assert_eq!(info.mcp_server_count, 1);
    }

    #[test]
    fn test_profile_per_agent_mcp_merge_and_origins() {
        let temp_dir = TempDir::new().unwrap();
        let mut base = base_config();
        base.agents
            .insert("claude".to_string(), AgentConfig::default());
        base.mcp_servers.insert(
            "github".to_string(),
            McpServerConfig {
                command: Some("npx".to_string()),
                args: vec!["-y".to_string(), "server-github".to_string()],
                env: BTreeMap::from([("BASE".to_string(), "1".to_string())]),
                url: None,
                headers: BTreeMap::new(),
                transport_type: None,
                disabled: false,
            },
        );

        create_test_profiles(
            &temp_dir,
            &[(
                "mcp-overrides",
                r#"
[agents.claude.mcp]
merge_strategy = "overwrite"

[agents.claude.mcp_servers.github]
args = ["--custom"]
env = { EXTRA = "2" }

[agents.codex]
enabled = true

[agents.codex.mcp]
enabled = false
"#,
            )],
        );

        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        let applied = apply_profiles(
            &base,
            &profiles_dir,
            &["mcp-overrides".to_string()],
            temp_dir.path(),
        )
        .unwrap();

        assert_eq!(
            applied.origins.get("agents.claude.mcp").map(String::as_str),
            Some("mcp-overrides")
        );
        assert_eq!(
            applied
                .origins
                .get("agents.claude.mcp_servers.github")
                .map(String::as_str),
            Some("mcp-overrides")
        );
        assert_eq!(
            applied.origins.get("agents.codex.mcp").map(String::as_str),
            Some("mcp-overrides")
        );

        let claude = &applied.config.agents["claude"];
        assert_eq!(
            claude.mcp.as_ref().and_then(|m| m.merge_strategy),
            Some(McpMergeStrategy::Overwrite)
        );
        let override_cfg = &claude.mcp_servers["github"];
        assert_eq!(
            override_cfg.args.as_deref(),
            Some(&["--custom".to_string()][..])
        );
        assert_eq!(
            override_cfg
                .env
                .as_ref()
                .and_then(|e| e.get("EXTRA"))
                .map(String::as_str),
            Some("2")
        );

        let codex = &applied.config.agents["codex"];
        assert_eq!(codex.mcp.as_ref().and_then(|m| m.enabled), Some(false));
    }

    #[test]
    fn test_profile_per_agent_mcp_conflict_detection() {
        let temp_dir = TempDir::new().unwrap();
        let mut base = base_config();
        base.agents
            .insert("claude".to_string(), AgentConfig::default());

        create_test_profiles(
            &temp_dir,
            &[
                (
                    "p1",
                    r#"
[agents.claude.mcp]
merge_strategy = "merge"
"#,
                ),
                (
                    "p2",
                    r#"
[agents.claude.mcp]
merge_strategy = "overwrite"
"#,
                ),
            ],
        );

        let profiles_dir = temp_dir.path().join(PROFILES_DIR);
        let err = apply_profiles(
            &base,
            &profiles_dir,
            &["p1".to_string(), "p2".to_string()],
            temp_dir.path(),
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("agents.claude.mcp.merge_strategy"),
            "expected conflict on agents.claude.mcp.merge_strategy, got: {err}"
        );
    }

    #[test]
    fn test_profile_per_agent_mcp_security_baselines() {
        let temp_dir = TempDir::new().unwrap();
        let mut base = base_config();
        base.mcp.enabled = false;
        base.mcp_servers.insert(
            "disabled_srv".to_string(),
            McpServerConfig {
                command: Some("npx".to_string()),
                args: vec![],
                env: BTreeMap::new(),
                url: None,
                headers: BTreeMap::new(),
                transport_type: None,
                disabled: true,
            },
        );
        base.mcp_servers.insert(
            "secret_srv".to_string(),
            McpServerConfig {
                command: Some("npx".to_string()),
                args: vec![],
                env: BTreeMap::from([("TOKEN".to_string(), "${MY_SECRET}".to_string())]),
                url: None,
                headers: BTreeMap::new(),
                transport_type: None,
                disabled: false,
            },
        );
        base.agents
            .insert("claude".to_string(), AgentConfig::default());

        create_test_profiles(
            &temp_dir,
            &[
                (
                    "reenable-mcp",
                    r#"
[agents.claude.mcp]
enabled = true
"#,
                ),
                (
                    "reenable-server",
                    r#"
[agents.claude.mcp_servers.disabled_srv]
disabled = false
"#,
                ),
                (
                    "replace-secret",
                    r#"
[agents.claude.mcp_servers.secret_srv]
env = { TOKEN = "hardcoded_plaintext" }
"#,
                ),
            ],
        );

        let profiles_dir = temp_dir.path().join(PROFILES_DIR);

        let err = apply_profiles(
            &base,
            &profiles_dir,
            &["reenable-mcp".to_string()],
            temp_dir.path(),
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("cannot enable MCP disabled"),
            "unexpected error: {err}"
        );

        let err = apply_profiles(
            &base,
            &profiles_dir,
            &["reenable-server".to_string()],
            temp_dir.path(),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("cannot enable previously disabled MCP server"),
            "unexpected error: {err}"
        );

        let err = apply_profiles(
            &base,
            &profiles_dir,
            &["replace-secret".to_string()],
            temp_dir.path(),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("cannot replace a base secret reference"),
            "unexpected error: {err}"
        );
    }
}
