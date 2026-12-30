//! Reproducible environment lock.
//!
//! Generates a deterministic lockfile containing SHA-256 hashes of all
//! AgentSync-managed configuration files, skills, plugins, and MCP servers.
//! The lockfile enables drift detection and CI verification.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::profile::profiles_dir_for_project;

/// Schema version for the environment lockfile.
pub const ENV_LOCK_SCHEMA_VERSION: u32 = 2;

/// Default lockfile name.
pub const ENV_LOCK_FILE: &str = "agentsync.lock.json";

/// A single hashed entry in the lockfile.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LockEntry {
    /// Path relative to project root.
    pub path: String,
    /// SHA-256 hex digest of the file contents.
    pub hash: String,
}

/// Category of locked items.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum LockCategory {
    Config,
    Skill,
    Plugin,
    Mcp,
    Profile,
    Adapter,
    SkillOrigin,
    Other,
}

/// The environment lockfile.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EnvLock {
    /// Schema version.
    pub schema_version: u32,
    /// Lock entries grouped by category.
    pub entries: BTreeMap<LockCategory, Vec<LockEntry>>,
    /// Total number of entries.
    pub total: usize,
}

impl Default for EnvLock {
    fn default() -> Self {
        Self {
            schema_version: ENV_LOCK_SCHEMA_VERSION,
            entries: BTreeMap::new(),
            total: 0,
        }
    }
}

impl EnvLock {
    /// Add an entry to the lock.
    pub fn add_entry(&mut self, category: LockCategory, path: String, hash: String) {
        self.entries
            .entry(category)
            .or_default()
            .push(LockEntry { path, hash });
        self.total += 1;
    }

    /// Get the lockfile path for a project.
    pub fn lockfile_path(project_root: &Path) -> PathBuf {
        project_root.join(".agents").join(ENV_LOCK_FILE)
    }

    /// Load a lockfile from disk.
    pub fn load(project_root: &Path) -> Result<Self> {
        let path = Self::lockfile_path(project_root);
        anyhow::ensure!(
            !has_symlink_component(&path, project_root)?,
            "Refusing symlink in environment lock path"
        );
        // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- path is fixed lockfile location within project
        let content = fs::read_to_string(&path)
            .with_context(|| format!("Failed to read lockfile: {}", path.display()))?;
        Self::parse(&content, &path)
    }

    pub(crate) fn parse(content: &str, path: &Path) -> Result<Self> {
        let lock: EnvLock = serde_json::from_str(content)
            .with_context(|| format!("Failed to parse lockfile: {}", path.display()))?;
        anyhow::ensure!(
            lock.schema_version == ENV_LOCK_SCHEMA_VERSION,
            "Unsupported environment lock schema {}. Regenerate with lock generate",
            lock.schema_version
        );
        let mut paths = std::collections::BTreeSet::new();
        for entry in lock.entries.values().flatten() {
            anyhow::ensure!(paths.insert(&entry.path), "Duplicate environment lock path");
        }
        anyhow::ensure!(
            paths.len() == lock.total,
            "Incorrect environment lock entry count"
        );
        Ok(lock)
    }

    /// Save a lockfile to disk.
    pub fn save(&self, project_root: &Path) -> Result<()> {
        let path = Self::lockfile_path(project_root);
        anyhow::ensure!(
            !has_symlink_component(&path, project_root)?,
            "Refusing symlink in environment lock path"
        );
        let dir = path.parent().ok_or_else(|| {
            anyhow::anyhow!("Lockfile path has no parent directory: {}", path.display())
        })?;
        fs::create_dir_all(dir)
            .with_context(|| format!("Failed to create directory: {}", dir.display()))?;
        let content = serde_json::to_string_pretty(self).context("Failed to serialize lockfile")?;
        let mut staged = tempfile::NamedTempFile::new_in(dir)?;
        staged.write_all(content.as_bytes())?;
        staged.as_file().sync_all()?;
        staged
            .persist(&path)
            .map(|_| ())
            .with_context(|| format!("Failed to write lockfile: {}", path.display()))?;
        Ok(())
    }
}

/// Result of a lock verification.
#[derive(Debug, Clone)]
pub struct VerifyResult {
    /// Whether the environment matches the lockfile.
    pub matches: bool,
    /// Files that were added since the lock was generated.
    pub added: Vec<String>,
    /// Files that were modified since the lock was generated.
    pub modified: Vec<String>,
    /// Files that were removed since the lock was generated.
    pub removed: Vec<String>,
}

pub(crate) fn fingerprint(value: &impl Serialize) -> Result<String> {
    let digest = Sha256::digest(serde_json::to_vec(value)?);
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

// Installation times and absolute staging paths vary between otherwise identical clones.
// Trust the checked-in skill bytes, and never publish a raw source path or URL.
fn add_skill_origins(lock: &mut EnvLock, root: &Path) -> Result<()> {
    let registry_path = root.join(".agents/skills/registry.json");
    if has_symlink_component(&registry_path, root)? || !registry_path.try_exists()? {
        return Ok(());
    }
    anyhow::ensure!(
        registry_path.is_file(),
        "Expected a regular installed skill registry"
    );
    let registry = crate::skills::registry::read_registry(&registry_path)?;
    anyhow::ensure!(
        registry.schema_version == 1,
        "Unsupported installed skill registry schema"
    );
    let manifests: std::collections::BTreeSet<_> = lock
        .entries
        .get(&LockCategory::Skill)
        .into_iter()
        .flatten()
        .filter_map(|file| file.path.strip_suffix("/SKILL.md").map(str::to_owned))
        .collect();
    for (id, entry) in registry.skills.unwrap_or_default() {
        anyhow::ensure!(
            !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "Invalid installed skill ID"
        );
        anyhow::ensure!(
            manifests.contains(&format!(".agents/skills/{id}")),
            "Environment is not reproducible: missing registered skill {id}"
        );
        let mut owners = entry.plugin_owners.unwrap_or_default();
        owners.sort_by(|a, b| {
            (&a.marketplace, &a.plugin, &a.revision).cmp(&(&b.marketplace, &b.plugin, &b.revision))
        });
        let kind = if !owners.is_empty() || entry.plugin_revision.is_some() {
            "plugin"
        } else if entry
            .source
            .as_deref()
            .is_some_and(|s| s.contains("://") && !s.starts_with("file://"))
        {
            anyhow::bail!("Environment is not reproducible: unpinned remote skill {id}");
        } else {
            "local"
        };
        let identity = (
            entry.provider,
            entry.version,
            entry.marketplace,
            entry.plugin,
            entry.plugin_revision,
            entry.content_sha256,
            entry.manifest_hash,
            owners,
        );
        lock.add_entry(
            LockCategory::SkillOrigin,
            format!("skill-origins/{kind}/{id}"),
            fingerprint(&identity)?,
        );
    }
    Ok(())
}

fn add_plugin_pins(
    lock: &mut EnvLock,
    project_root: &Path,
    config_path: PathBuf,
    config: &Config,
) -> Result<()> {
    if !config.plugins.enabled || config.plugins.selections.is_empty() {
        return Ok(());
    }
    let manager = crate::plugins::PluginManager::new(
        project_root.to_path_buf(),
        config_path,
        config.plugins.clone(),
    );
    anyhow::ensure!(
        !has_symlink_component(&manager.lock_path()?, project_root)?,
        "Refusing symlink in plugin lock path"
    );
    let (_, pins) = manager.inspect_with_lock_read_only()
            .map_err(|_| anyhow::anyhow!("Environment is not reproducible: check selected plugin pins and local snapshots with plugin status"))?;
    for selection in &config.plugins.selections {
        let key = selection.key();
        let pin = pins
            .plugins
            .get(&key)
            .context("Missing selected plugin pin")?;

        lock.add_entry(
            LockCategory::Plugin,
            format!("plugins/{key}"),
            fingerprint(pin)?,
        );
    }
    Ok(())
}

/// Generate a lockfile from the current project state.
pub fn generate_lock(project_root: &Path, config: &Config) -> Result<EnvLock> {
    generate_with_skills(project_root, config, project_root)
}

/// Verify a staged skill inventory against the original project inputs.
pub(crate) fn generate_with_skills(
    project_root: &Path,
    config: &Config,
    skills_root: &Path,
) -> Result<EnvLock> {
    let mut lock = EnvLock::default();

    // Hash the main config file
    let nested = project_root.join(".agents/agentsync.toml");
    let config_path = if nested.try_exists()? {
        nested
    } else {
        project_root.join("agentsync.toml")
    };
    if config_path.try_exists()? && !has_symlink_component(&config_path, project_root)? {
        let hash = hash_secret_safe_toml_file(&config_path)?
            .context("Cannot fingerprint configuration")?;
        lock.add_entry(
            LockCategory::Config,
            portable_path(project_root, &config_path)?,
            hash,
        );
    }

    // Hash skills
    let skills_dir = skills_root.join(".agents").join("skills");
    if skills_dir.exists() {
        hash_directory_recursively(&mut lock, &skills_dir, skills_root, LockCategory::Skill)?;
    }

    add_skill_origins(&mut lock, skills_root)?;
    for (id, agent) in &config.agents {
        if agent.enabled
            && let Some(adapter) = crate::adapters::get_adapter(id)
        {
            // Version the portable capability contract independently of the CLI release.
            let capabilities = adapter.supported_capabilities();
            lock.add_entry(
                LockCategory::Adapter,
                format!("adapters/v1/{id}"),
                fingerprint(&capabilities)?,
            );
        }
    }

    add_plugin_pins(&mut lock, project_root, config_path, config)?;

    // Hash plugins
    let plugins_dir = project_root.join(".agents").join("plugins");
    if plugins_dir.exists() {
        hash_directory_recursively(&mut lock, &plugins_dir, project_root, LockCategory::Plugin)?;
    }

    // Hash profiles
    let profiles_dir = profiles_dir_for_project(project_root);
    if profiles_dir.exists() {
        hash_directory_recursively(
            &mut lock,
            &profiles_dir,
            project_root,
            LockCategory::Profile,
        )?;
    }

    // Hash MCP configs if defined
    if !config.mcp_servers.is_empty() {
        for (name, server) in &config.mcp_servers {
            if !server.disabled {
                let mut hasher = Sha256::new();
                hasher.update(name.as_bytes());
                if let Some(ref cmd) = server.command {
                    let redacted_command =
                        crate::secrets::redact_args_for_hash(std::slice::from_ref(cmd));
                    hasher.update(redacted_command.join("\0").as_bytes());
                }
                for arg in crate::secrets::redact_args_for_hash(&server.args) {
                    hasher.update(arg.as_bytes());
                }
                if let Some(url) = server.url.as_deref() {
                    hasher.update(b"\0url\0");
                    hasher.update(crate::secrets::redact_url_for_hash(url).as_bytes());
                }
                // Skip env vars for reproducibility (they may contain secrets)
                let result = hasher.finalize();
                let hash: String = result.iter().map(|b| format!("{:02x}", b)).collect();
                lock.add_entry(LockCategory::Mcp, format!("mcp_servers/{}", name), hash);
            }
        }
    }

    // Sort entries for determinism
    for entries in lock.entries.values_mut() {
        entries.sort_by(|a, b| a.path.cmp(&b.path));
    }

    Ok(lock)
}

/// Verify the current environment against a lockfile.
pub fn verify_lock(project_root: &Path, config: &Config, lock: &EnvLock) -> Result<VerifyResult> {
    let current = generate_lock(project_root, config)?;

    let mut added = Vec::new();
    let mut modified = Vec::new();
    let mut removed = Vec::new();

    // Build maps for comparison
    let current_map: BTreeMap<String, String> = current
        .entries
        .values()
        .flatten()
        .map(|e| (e.path.clone(), e.hash.clone()))
        .collect();

    let lock_map: BTreeMap<String, String> = lock
        .entries
        .values()
        .flatten()
        .map(|e| (e.path.clone(), e.hash.clone()))
        .collect();

    // Find added and modified
    for (path, hash) in &current_map {
        match lock_map.get(path) {
            Some(lock_hash) => {
                if lock_hash != hash {
                    modified.push(path.clone());
                }
            }
            None => {
                added.push(path.clone());
            }
        }
    }

    // Find removed
    for path in lock_map.keys() {
        if !current_map.contains_key(path) {
            removed.push(path.clone());
        }
    }

    added.sort();
    modified.sort();
    removed.sort();

    let matches = added.is_empty() && modified.is_empty() && removed.is_empty();

    Ok(VerifyResult {
        matches,
        added,
        modified,
        removed,
    })
}

/// Hash a file and return its SHA-256 hex digest.
fn hash_file(path: &Path) -> Result<Option<String>> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Ok(None);
    }

    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- path is within project directory tree
    let mut file = fs::File::open(path)
        .with_context(|| format!("Failed to open file for hashing: {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let bytes_read = file
            .read(&mut buffer)
            .with_context(|| format!("Failed to read file for hashing: {}", path.display()))?;
        if bytes_read == 0 {
            break;
        }
        hasher.update(&buffer[..bytes_read]);
    }
    let result = hasher.finalize();
    let hash: String = result.iter().map(|b| format!("{:02x}", b)).collect();
    Ok(Some(hash))
}

fn portable_path(root: &Path, path: &Path) -> Result<String> {
    let relative = path.strip_prefix(root)?;
    let mut parts = Vec::new();
    for component in relative.components() {
        let name = component
            .as_os_str()
            .to_str()
            .context("Lock paths must be UTF-8")?;
        anyhow::ensure!(!name.contains('\\'), "Non-portable lock path");
        parts.push(name);
    }
    Ok(parts.join("/"))
}

/// Recursively hash all files in a directory.
fn hash_directory_recursively(
    lock: &mut EnvLock,
    dir: &Path,
    project_root: &Path,
    category: LockCategory,
) -> Result<()> {
    if has_symlink_component(dir, project_root)? {
        return Ok(());
    }
    let metadata = fs::symlink_metadata(dir)?;
    if !metadata.file_type().is_dir() {
        return Ok(());
    }

    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- dir is within project directory tree
    let entries = fs::read_dir(dir)
        .with_context(|| format!("Failed to read directory: {}", dir.display()))?;

    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)?;

        if metadata.file_type().is_symlink() {
            continue;
        } else if metadata.is_dir() {
            hash_directory_recursively(lock, &path, project_root, category)?;
        } else if metadata.is_file() {
            if category == LockCategory::Skill
                && path == project_root.join(".agents/skills/registry.json")
            {
                // Canonicalized separately by add_skill_origins.
                continue;
            }
            let hash = if category == LockCategory::Profile
                && path.extension().and_then(|extension| extension.to_str()) == Some("toml")
            {
                hash_secret_safe_toml_file(&path)?
            } else {
                hash_file(&path)?
            };
            if let Some(hash) = hash {
                let relative = portable_path(project_root, &path)?;
                lock.add_entry(category, relative, hash);
            }
        }
    }

    Ok(())
}

fn hash_secret_safe_toml_file(path: &Path) -> Result<Option<String>> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() || metadata.is_dir() || metadata.len() > 10 * 1024 * 1024 {
        return Ok(None);
    }

    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- path is within project directory tree
    let content = fs::read_to_string(path)
        .with_context(|| format!("Failed to read TOML file for hashing: {}", path.display()))?;
    let mut document: toml::Value = toml::from_str(&content).with_context(|| {
        format!(
            "Failed to parse TOML file for secret-safe hashing: {}",
            path.display()
        )
    })?;
    redact_mcp_secrets_for_lock(&mut document);

    let mut hasher = Sha256::new();
    hasher.update(document.to_string().as_bytes());
    let result = hasher.finalize();
    let hash = result.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(Some(hash))
}

fn has_symlink_component(path: &Path, project_root: &Path) -> Result<bool> {
    let Ok(relative_path) = path.strip_prefix(project_root) else {
        return Ok(true);
    };
    let mut current = project_root.to_path_buf();
    for component in relative_path.components() {
        if component == std::path::Component::CurDir {
            continue;
        }
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => return Ok(true),
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Failed to inspect path: {}", current.display()));
            }
        }
    }
    Ok(false)
}

fn redact_mcp_secrets_for_lock(document: &mut toml::Value) {
    let Some(servers) = document
        .get_mut("mcp_servers")
        .and_then(toml::Value::as_table_mut)
    else {
        return;
    };

    for server in servers
        .iter_mut()
        .map(|(_, server)| server)
        .filter_map(toml::Value::as_table_mut)
    {
        if let Some(command) = server
            .get("command")
            .and_then(toml::Value::as_str)
            .map(str::to_string)
        {
            let command = crate::secrets::redact_args_for_hash(std::slice::from_ref(&command))
                .into_iter()
                .next()
                .unwrap_or_default();
            server.insert("command".into(), toml::Value::String(command));
        }
        if let Some(args) = server
            .get("args")
            .and_then(toml::Value::as_array)
            .map(|args| {
                args.iter()
                    .filter_map(toml::Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
        {
            let args = crate::secrets::redact_args_for_hash(&args)
                .into_iter()
                .map(toml::Value::String)
                .collect();
            server.insert("args".into(), toml::Value::Array(args));
        }
        for field in ["env", "headers"] {
            if let Some(values) = server.get_mut(field).and_then(toml::Value::as_table_mut) {
                for value in values.iter_mut().map(|(_, value)| value) {
                    let is_reference = value.as_str().is_some_and(|value| {
                        if field == "headers" {
                            crate::secrets::is_header_environment_reference(value)
                        } else {
                            crate::secrets::is_environment_reference(value)
                                || crate::secrets::is_op_reference(value)
                        }
                    });
                    if !is_reference {
                        *value = toml::Value::String("<redacted>".into());
                    }
                }
            }
        }
        if let Some(url) = server
            .get("url")
            .and_then(toml::Value::as_str)
            .map(str::to_string)
        {
            let url = crate::secrets::redact_url_for_hash(&url);
            server.insert("url".into(), toml::Value::String(url));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn setup_test_project(temp_dir: &TempDir) -> PathBuf {
        let agents_dir = temp_dir.path().join(".agents");
        fs::create_dir_all(&agents_dir).unwrap();

        // Create a config file
        let config_path = agents_dir.join("agentsync.toml");
        fs::write(&config_path, "source_dir = \".\"\n").unwrap();

        // Create a skill
        let skills_dir = agents_dir.join("skills");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(skills_dir.join("test-skill.md"), "# Test Skill\n").unwrap();

        temp_dir.path().to_path_buf()
    }

    #[test]
    fn test_generate_lock() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = setup_test_project(&temp_dir);

        let config = Config::default();
        let lock = generate_lock(&project_root, &config).unwrap();

        assert_eq!(lock.schema_version, ENV_LOCK_SCHEMA_VERSION);
        assert!(lock.total > 0);
        assert!(lock.entries.contains_key(&LockCategory::Config));
    }

    #[cfg(unix)]
    #[test]
    fn test_lock_skips_symlinked_files_and_directories() {
        use std::os::unix::fs::symlink;

        let project_dir = TempDir::new().unwrap();
        let project_root = setup_test_project(&project_dir);
        let external_dir = TempDir::new().unwrap();
        let external_file = external_dir.path().join("secret.txt");
        fs::write(&external_file, "LOCK_EXTERNAL_SECRET_CANARY").unwrap();
        let external_nested_dir = external_dir.path().join("nested");
        fs::create_dir(&external_nested_dir).unwrap();
        fs::write(
            external_nested_dir.join("secret.txt"),
            "LOCK_EXTERNAL_DIR_CANARY",
        )
        .unwrap();
        let external_plugin_dir = external_dir.path().join("plugin");
        fs::create_dir(&external_plugin_dir).unwrap();
        fs::write(
            external_plugin_dir.join("secret.txt"),
            "LOCK_EXTERNAL_PLUGIN_CANARY",
        )
        .unwrap();
        let external_profile_dir = external_dir.path().join("profiles");
        fs::create_dir(&external_profile_dir).unwrap();
        fs::write(
            external_profile_dir.join("secret.toml"),
            "LOCK_EXTERNAL_PROFILE_CANARY",
        )
        .unwrap();

        let before = generate_lock(&project_root, &Config::default()).unwrap();
        let skills_dir = project_root.join(".agents/skills");
        let agents_dir = project_root.join(".agents");
        symlink(&external_file, skills_dir.join("external-file.txt")).unwrap();
        symlink(&external_nested_dir, skills_dir.join("external-directory")).unwrap();
        fs::create_dir(agents_dir.join("plugins")).unwrap();
        symlink(
            &external_plugin_dir,
            agents_dir.join("plugins/external-plugin"),
        )
        .unwrap();
        symlink(&external_profile_dir, agents_dir.join("profiles")).unwrap();

        let after = generate_lock(&project_root, &Config::default()).unwrap();

        assert_eq!(before, after);
    }

    #[cfg(unix)]
    #[test]
    fn test_lock_skips_symlinked_agents_directory() {
        use std::os::unix::fs::symlink;

        let project_dir = TempDir::new().unwrap();
        let external_dir = TempDir::new().unwrap();
        let external_agents = external_dir.path().join(".agents");
        fs::create_dir_all(external_agents.join("skills")).unwrap();
        fs::write(external_agents.join("agentsync.toml"), "source_dir = '.'\n").unwrap();
        fs::write(
            external_agents.join("skills/secret.md"),
            "LOCK_AGENTS_SECRET_CANARY",
        )
        .unwrap();
        symlink(&external_agents, project_dir.path().join(".agents")).unwrap();

        let lock = generate_lock(project_dir.path(), &Config::default()).unwrap();

        assert_eq!(lock.total, 0);
    }

    #[cfg(unix)]
    #[test]
    fn test_lock_skips_symlinked_config_file() {
        use std::os::unix::fs::symlink;

        let project_dir = TempDir::new().unwrap();
        let project_root = setup_test_project(&project_dir);
        let external_dir = TempDir::new().unwrap();
        let external_config = external_dir.path().join("agentsync.toml");
        fs::write(&external_config, "LOCK_EXTERNAL_CONFIG_CANARY").unwrap();
        let config_path = project_root.join(".agents/agentsync.toml");
        fs::remove_file(&config_path).unwrap();
        symlink(&external_config, &config_path).unwrap();

        let lock = generate_lock(&project_root, &Config::default()).unwrap();

        assert!(!lock.entries.contains_key(&LockCategory::Config));
        assert!(lock.entries.contains_key(&LockCategory::Skill));
    }

    #[test]
    fn test_lock_hashes_large_and_lock_named_skill_files() {
        const LARGE_FILE_SIZE: usize = 10 * 1024 * 1024 + 1;

        let temp_dir = TempDir::new().unwrap();
        let project_root = setup_test_project(&temp_dir);
        let skill_dir = project_root.join(".agents/skills/demo");
        fs::create_dir_all(&skill_dir).unwrap();
        let large_file = skill_dir.join("large.bin");
        let lock_named_file = skill_dir.join("cache.lock");
        fs::write(&large_file, vec![b'a'; LARGE_FILE_SIZE]).unwrap();
        fs::write(&lock_named_file, "LOCK_NAMED_SKILL_FILE_A").unwrap();

        let first = generate_lock(&project_root, &Config::default()).unwrap();
        let skill_hash = |lock: &EnvLock, path: &str| {
            lock.entries[&LockCategory::Skill]
                .iter()
                .find(|entry| Path::new(&entry.path) == Path::new(path))
                .unwrap()
                .hash
                .clone()
        };
        let first_large_hash = skill_hash(&first, ".agents/skills/demo/large.bin");
        let first_lock_named_hash = skill_hash(&first, ".agents/skills/demo/cache.lock");

        let mut changed_large = vec![b'a'; LARGE_FILE_SIZE];
        changed_large[LARGE_FILE_SIZE - 1] = b'b';
        fs::write(&large_file, changed_large).unwrap();
        fs::write(&lock_named_file, "LOCK_NAMED_SKILL_FILE_B").unwrap();
        let second = generate_lock(&project_root, &Config::default()).unwrap();

        assert_ne!(
            first_large_hash,
            skill_hash(&second, ".agents/skills/demo/large.bin")
        );
        assert_ne!(
            first_lock_named_hash,
            skill_hash(&second, ".agents/skills/demo/cache.lock")
        );
    }

    #[test]
    fn test_lock_hashes_secret_references_but_not_literal_values() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = setup_test_project(&temp_dir);
        let config_path = project_root.join(".agents/agentsync.toml");
        let profiles_dir = project_root.join(".agents/profiles");
        fs::create_dir_all(&profiles_dir).unwrap();

        let write_secret_config = |canary: &str| {
            fs::write(
                &config_path,
                format!(
                    r#"source_dir = "."
[mcp_servers.fixture]
command = "fixture-mcp"
args = ["--api-key", "{canary}"]

[mcp_servers.fixture.env]
API_TOKEN = "{canary}"
"#
                ),
            )
            .unwrap();
            fs::write(
                profiles_dir.join("dev.toml"),
                format!(
                    r#"[mcp_servers.fixture]
command = "fixture-mcp"
args = ["--token", "{canary}"]

[mcp_servers.fixture.env]
API_TOKEN = "{canary}"
"#
                ),
            )
            .unwrap();
        };

        write_secret_config("LOCK_SECRET_CANARY_A_9d12");
        let first_config = Config::load(&config_path).unwrap();
        let first_lock = generate_lock(&project_root, &first_config).unwrap();
        write_secret_config("LOCK_SECRET_CANARY_B_6e83");
        let second_config = Config::load(&config_path).unwrap();
        let second_lock = generate_lock(&project_root, &second_config).unwrap();

        assert_eq!(first_lock, second_lock);
        let serialized = serde_json::to_string(&first_lock).unwrap();
        assert!(!serialized.contains("LOCK_SECRET_CANARY_A_9d12"));

        write_secret_config("${LOCK_REFERENCE_CANARY_A}");
        let first_reference_config = Config::load(&config_path).unwrap();
        let first_reference_lock = generate_lock(&project_root, &first_reference_config).unwrap();
        write_secret_config("${LOCK_REFERENCE_CANARY_B}");
        let second_reference_config = Config::load(&config_path).unwrap();
        let second_reference_lock = generate_lock(&project_root, &second_reference_config).unwrap();

        assert_ne!(first_reference_lock, second_reference_lock);
        let serialized = serde_json::to_string(&first_reference_lock).unwrap();
        assert!(!serialized.contains("LOCK_REFERENCE_CANARY_A"));

        let write_argument_reference_config = |reference: &str| {
            fs::write(
                &config_path,
                format!(
                    r#"source_dir = "."
[mcp_servers.fixture]
command = "fixture-mcp"
args = ["--api-key", "{reference}"]

[mcp_servers.fixture.env]
API_TOKEN = "${{STABLE_TOKEN}}"
"#
                ),
            )
            .unwrap();
            fs::write(
                profiles_dir.join("dev.toml"),
                format!(
                    r#"[mcp_servers.fixture]
command = "fixture-mcp"
args = ["--token", "{reference}"]

[mcp_servers.fixture.env]
API_TOKEN = "${{STABLE_TOKEN}}"
"#
                ),
            )
            .unwrap();
        };

        write_argument_reference_config("${ARGUMENT_REFERENCE_A}");
        let argument_reference_config_a = Config::load(&config_path).unwrap();
        let argument_reference_lock_a =
            generate_lock(&project_root, &argument_reference_config_a).unwrap();
        write_argument_reference_config("${ARGUMENT_REFERENCE_B}");
        let argument_reference_config_b = Config::load(&config_path).unwrap();
        let argument_reference_lock_b =
            generate_lock(&project_root, &argument_reference_config_b).unwrap();

        assert_ne!(argument_reference_lock_a, argument_reference_lock_b);
        let serialized = serde_json::to_string(&argument_reference_lock_a).unwrap();
        assert!(!serialized.contains("ARGUMENT_REFERENCE_A"));
    }

    #[test]
    fn test_lock_hashes_redacted_mcp_url_identity() {
        use crate::config::McpServerConfig;

        let temp_dir = TempDir::new().unwrap();
        let project_root = setup_test_project(&temp_dir);
        let config_path = project_root.join(".agents/agentsync.toml");
        let write_lock = |url: &str| {
            fs::write(
                &config_path,
                format!("source_dir = \".\"\n[mcp_servers.fixture]\nurl = {url:?}\n"),
            )
            .unwrap();
            let mut config = Config::default();
            config.mcp_servers.insert(
                "fixture".to_string(),
                McpServerConfig {
                    command: None,
                    args: Vec::new(),
                    env: BTreeMap::new(),
                    headers: BTreeMap::new(),
                    disabled: false,
                    url: Some(url.to_string()),
                    transport_type: None,
                },
            );
            generate_lock(&project_root, &config).unwrap()
        };
        let hash_for = |lock: &EnvLock, category: LockCategory, path: &str| {
            lock.entries[&category]
                .iter()
                .find(|entry| Path::new(&entry.path) == Path::new(path))
                .unwrap()
                .hash
                .clone()
        };

        let first = write_lock(
            "https://user:URL_LOCK_USER_CANARY@${MCP_URL_HOST_REFERENCE_A}/private/one?token=URL_LOCK_TOKEN_CANARY_A&profile=${MCP_URL_QUERY_REFERENCE_A}&mode=read#fragment",
        );
        let same_identity = write_lock(
            "https://other:URL_LOCK_USER_CANARY_B@${MCP_URL_HOST_REFERENCE_A}/private/two?token=URL_LOCK_TOKEN_CANARY_B&profile=${MCP_URL_QUERY_REFERENCE_A}&mode=read#other-fragment",
        );
        let changed_reference = write_lock(
            "https://user:URL_LOCK_USER_CANARY@${MCP_URL_HOST_REFERENCE_B}/private/one?token=URL_LOCK_TOKEN_CANARY_A&profile=${MCP_URL_QUERY_REFERENCE_A}#fragment",
        );
        let changed_query_reference = write_lock(
            "https://user:URL_LOCK_USER_CANARY@${MCP_URL_HOST_REFERENCE_A}/private/one?token=URL_LOCK_TOKEN_CANARY_A&profile=${MCP_URL_QUERY_REFERENCE_B}#fragment",
        );
        let changed_scheme = write_lock(
            "http://user:URL_LOCK_USER_CANARY@${MCP_URL_HOST_REFERENCE_A}/private/one?token=URL_LOCK_TOKEN_CANARY_A&profile=${MCP_URL_QUERY_REFERENCE_A}#fragment",
        );
        let changed_non_sensitive_query = write_lock(
            "https://user:URL_LOCK_USER_CANARY@${MCP_URL_HOST_REFERENCE_A}/private/one?token=URL_LOCK_TOKEN_CANARY_A&profile=${MCP_URL_QUERY_REFERENCE_A}&mode=write#fragment",
        );
        let changed_host = write_lock(
            "https://api-b.example.invalid/private/one?token=URL_LOCK_TOKEN_CANARY_A&profile=${MCP_URL_QUERY_REFERENCE_A}#fragment",
        );
        let literal_host = write_lock(
            "https://api-a.example.invalid/private/one?token=URL_LOCK_TOKEN_CANARY_A&profile=${MCP_URL_QUERY_REFERENCE_A}#fragment",
        );

        for (category, path) in [
            (LockCategory::Config, ".agents/agentsync.toml"),
            (LockCategory::Mcp, "mcp_servers/fixture"),
        ] {
            assert_eq!(
                hash_for(&first, category, path),
                hash_for(&same_identity, category, path)
            );
            assert_ne!(
                hash_for(&first, category, path),
                hash_for(&changed_reference, category, path)
            );
            assert_ne!(
                hash_for(&first, category, path),
                hash_for(&changed_query_reference, category, path)
            );
            assert_ne!(
                hash_for(&first, category, path),
                hash_for(&changed_scheme, category, path)
            );
            assert_ne!(
                hash_for(&first, category, path),
                hash_for(&changed_non_sensitive_query, category, path)
            );
            assert_ne!(
                hash_for(&literal_host, category, path),
                hash_for(&changed_host, category, path)
            );
        }

        let serialized = serde_json::to_string(&first).unwrap();
        for canary in [
            "URL_LOCK_USER_CANARY",
            "URL_LOCK_TOKEN_CANARY_A",
            "MCP_URL_HOST_REFERENCE_A",
            "MCP_URL_QUERY_REFERENCE_A",
            "/private/",
            "fragment",
        ] {
            assert!(!serialized.contains(canary));
        }
    }

    #[test]
    fn test_root_level_config_url_only_server_changes_mcp_lock_hash() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();
        let config_path = project_root.join("agentsync.toml");
        let lock_for = |url: &str| {
            fs::write(
                &config_path,
                format!("source_dir = \".\"\n[mcp_servers.fixture]\nurl = {url:?}\n"),
            )
            .unwrap();
            let config = Config::load(&config_path).unwrap();
            generate_lock(project_root, &config).unwrap()
        };
        let mcp_hash = |lock: &EnvLock| {
            lock.entries[&LockCategory::Mcp]
                .iter()
                .find(|entry| entry.path == "mcp_servers/fixture")
                .unwrap()
                .hash
                .clone()
        };

        let first = lock_for("https://a.example.invalid");
        let changed = lock_for("https://b.example.invalid");

        assert_ne!(mcp_hash(&first), mcp_hash(&changed));
    }

    #[test]
    fn test_profile_lock_hash_preserves_command_references_and_redacts_literals() {
        let temp_dir = TempDir::new().unwrap();
        let profile_path = temp_dir.path().join(".agents/profiles/dev.toml");
        fs::create_dir_all(profile_path.parent().unwrap()).unwrap();
        let profile_hash = |command: &str, token: &str| {
            fs::write(
                &profile_path,
                format!(
                    "[mcp_servers.fixture]\ncommand = {command:?}\nargs = [\"--token\", {token:?}]\n"
                ),
            )
            .unwrap();
            hash_secret_safe_toml_file(&profile_path).unwrap().unwrap()
        };

        let first = profile_hash("${COMMAND_A}", "PROFILE_TOKEN_SECRET_A");
        let same_reference = profile_hash("${COMMAND_A}", "PROFILE_TOKEN_SECRET_B");
        let changed_reference = profile_hash("${COMMAND_B}", "PROFILE_TOKEN_SECRET_B");

        assert_eq!(first, same_reference);
        assert_ne!(first, changed_reference);
    }

    #[test]
    fn test_lock_hashes_attached_short_options_and_protocol_relative_urls_safely() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = setup_test_project(&temp_dir);
        let config_path = project_root.join(".agents/agentsync.toml");

        let write_mcp_arg_config = |arg: &str| {
            fs::write(
                &config_path,
                format!(
                    "source_dir = \".\"\n\n[mcp_servers.fixture]\ncommand = \"fixture-mcp\"\nargs = [\"{arg}\"]\n"
                ),
            )
            .unwrap();
        };

        for (first_arg, second_arg) in [
            (
                "-pLOCK_ATTACHED_SHORT_SECRET_A",
                "-pLOCK_ATTACHED_SHORT_SECRET_B",
            ),
            (
                "//user:LOCK_PROTOCOL_RELATIVE_USER_A@example.invalid/mcp?token=LOCK_PROTOCOL_RELATIVE_QUERY_A",
                "//user:LOCK_PROTOCOL_RELATIVE_USER_B@example.invalid/mcp?token=LOCK_PROTOCOL_RELATIVE_QUERY_B",
            ),
        ] {
            write_mcp_arg_config(first_arg);
            let first_config = Config::load(&config_path).unwrap();
            let first_lock = generate_lock(&project_root, &first_config).unwrap();

            write_mcp_arg_config(second_arg);
            let second_config = Config::load(&config_path).unwrap();
            let second_lock = generate_lock(&project_root, &second_config).unwrap();

            assert_eq!(
                first_lock, second_lock,
                "lock hash changed for sensitive argument"
            );
        }
    }

    #[test]
    fn test_lock_save_load() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = setup_test_project(&temp_dir);

        let config = Config::default();
        let lock = generate_lock(&project_root, &config).unwrap();
        lock.save(&project_root).unwrap();

        let loaded = EnvLock::load(&project_root).unwrap();
        assert_eq!(lock, loaded);
    }

    #[test]
    fn test_verify_lock_no_drift() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = setup_test_project(&temp_dir);

        let config = Config::default();
        let lock = generate_lock(&project_root, &config).unwrap();

        let result = verify_lock(&project_root, &config, &lock).unwrap();
        assert!(result.matches);
        assert!(result.added.is_empty());
        assert!(result.modified.is_empty());
        assert!(result.removed.is_empty());
    }

    #[test]
    fn test_verify_lock_detects_addition() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = setup_test_project(&temp_dir);

        let config = Config::default();
        let lock = generate_lock(&project_root, &config).unwrap();

        // Add a new file
        let skills_dir = project_root.join(".agents").join("skills");
        fs::write(skills_dir.join("new-skill.md"), "# New Skill\n").unwrap();

        let result = verify_lock(&project_root, &config, &lock).unwrap();
        assert!(!result.matches);
        assert!(!result.added.is_empty());
    }

    #[test]
    fn test_verify_lock_detects_modification() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = setup_test_project(&temp_dir);

        let config = Config::default();
        let lock = generate_lock(&project_root, &config).unwrap();

        // Modify a file
        let skills_dir = project_root.join(".agents").join("skills");
        fs::write(skills_dir.join("test-skill.md"), "# Modified Skill\n").unwrap();

        let result = verify_lock(&project_root, &config, &lock).unwrap();
        assert!(!result.matches);
        assert!(!result.modified.is_empty());
    }

    #[test]
    fn test_verify_lock_detects_removal() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = setup_test_project(&temp_dir);

        let config = Config::default();
        let lock = generate_lock(&project_root, &config).unwrap();

        // Remove a file
        let skills_dir = project_root.join(".agents").join("skills");
        fs::remove_file(skills_dir.join("test-skill.md")).unwrap();

        let result = verify_lock(&project_root, &config, &lock).unwrap();
        assert!(!result.matches);
        assert!(!result.removed.is_empty());
    }

    #[test]
    fn test_lock_deterministic() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = setup_test_project(&temp_dir);

        let config = Config::default();
        let lock1 = generate_lock(&project_root, &config).unwrap();
        let lock2 = generate_lock(&project_root, &config).unwrap();

        assert_eq!(
            serde_json::to_string(&lock1).unwrap(),
            serde_json::to_string(&lock2).unwrap()
        );
    }
}
