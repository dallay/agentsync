use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

const SCHEMA_VERSION: u32 = 4;
const SYMLINK_INTENT_LOG_FILE: &str = "symlink-intents.jsonl";
const PROJECT_CONFIG_PATH_DOMAIN: &[u8] = b"agentsync:mcp-config:project-relative:v1\0";
const GLOBAL_CONFIG_PATH_DOMAIN: &[u8] = b"agentsync:mcp-config:global-absolute:v1\0";
const CONFIG_DESTINATION_LOCK_DOMAIN: &[u8] = b"agentsync:mcp-config-destination-lock:v1\0";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnershipManifest {
    pub schema_version: u32,
    pub project_id: String,
    pub configs: BTreeMap<String, OwnershipRecord>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub managed_server_names: BTreeMap<String, BTreeSet<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pending_managed_server_names: BTreeMap<String, BTreeSet<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub managed_symlink_targets: BTreeMap<String, BTreeMap<String, ManagedSymlinkRecord>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ManagedSymlinkRecord {
    #[serde(alias = "agent_id", deserialize_with = "deserialize_agent_ids")]
    pub agent_ids: BTreeSet<String>,
    pub expected_target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_identity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_backup_identity: Option<String>,
    #[serde(default)]
    pub legacy_backup_restore: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagedSymlinkIntent {
    project_id: String,
    config_id: String,
    destination: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    record: Option<ManagedSymlinkRecord>,
}

fn deserialize_agent_ids<'de, D>(deserializer: D) -> Result<BTreeSet<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StoredAgentIds {
        Single(String),
        Multiple(BTreeSet<String>),
    }

    match StoredAgentIds::deserialize(deserializer)? {
        StoredAgentIds::Single(agent_id) => Ok(BTreeSet::from([agent_id])),
        StoredAgentIds::Multiple(agent_ids) => Ok(agent_ids),
    }
}

impl OwnershipManifest {
    pub(crate) fn managed_server_names_for_content(
        &self,
        config_id: &str,
        current_content: Option<&str>,
    ) -> Option<&BTreeSet<String>> {
        let current_hash = current_content.map(sha256_text);
        let pending_was_published = self
            .configs
            .get(config_id)
            .is_some_and(|record| current_hash.as_deref() == Some(record.applied_sha256.as_str()));
        if pending_was_published {
            self.pending_managed_server_names
                .get(config_id)
                .or_else(|| self.managed_server_names.get(config_id))
        } else {
            self.managed_server_names.get(config_id)
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnershipRecord {
    pub agent_ids: BTreeSet<String>,
    pub original_content: Option<String>,
    pub pre_write_sha256: Option<String>,
    pub applied_sha256: String,
}

impl std::fmt::Debug for OwnershipRecord {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OwnershipRecord")
            .field("agent_ids", &self.agent_ids)
            .field(
                "original_content",
                &self.original_content.as_ref().map(|_| "<redacted>"),
            )
            .field("pre_write_sha256", &self.pre_write_sha256)
            .field("applied_sha256", &self.applied_sha256)
            .finish()
    }
}

impl std::fmt::Debug for OwnershipManifest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OwnershipManifest")
            .field("schema_version", &self.schema_version)
            .field("project_id", &self.project_id)
            .field("config_count", &self.configs.len())
            .field(
                "managed_server_name_config_count",
                &self.managed_server_names.len(),
            )
            .field(
                "pending_managed_server_name_config_count",
                &self.pending_managed_server_names.len(),
            )
            .field(
                "managed_symlink_config_count",
                &self.managed_symlink_targets.len(),
            )
            .finish()
    }
}

pub(crate) struct McpOwnershipStore {
    data_root: PathBuf,
    state_path: PathBuf,
    lock_path: PathBuf,
    symlink_intent_log_path: PathBuf,
    project_id: String,
}

pub(crate) struct LockedOwnership {
    _lock_file: File,
    data_root: PathBuf,
    state_path: PathBuf,
    symlink_intent_log_path: PathBuf,
    symlink_intent_log_file: Option<File>,
    has_pending_symlink_intents: bool,
    project_id: String,
    manifest: OwnershipManifest,
}

pub(crate) struct ConfigPathLock {
    _lock_file: File,
}

fn empty_manifest(project_id: &str) -> OwnershipManifest {
    OwnershipManifest {
        schema_version: SCHEMA_VERSION,
        project_id: project_id.to_string(),
        configs: BTreeMap::new(),
        managed_server_names: BTreeMap::new(),
        pending_managed_server_names: BTreeMap::new(),
        managed_symlink_targets: BTreeMap::new(),
    }
}

impl McpOwnershipStore {
    pub(crate) fn open(project_root: &Path) -> Result<Self> {
        let override_path = std::env::var_os("AGENTSYNC_DATA_DIR");
        let allow_home_data_root = override_path.is_none();
        let data_root = configured_data_root(override_path)?;
        Self::open_with_data_root(project_root, &data_root, allow_home_data_root)
    }

    #[cfg(test)]
    pub(crate) fn open_at(project_root: &Path, data_root: &Path) -> Result<Self> {
        Self::open_with_data_root(project_root, data_root, false)
    }

    fn open_with_data_root(
        project_root: &Path,
        data_root: &Path,
        allow_home_data_root: bool,
    ) -> Result<Self> {
        let project_root = project_root
            .canonicalize()
            .context("failed to canonicalize project root")?;
        let data_root = canonical_data_root(&project_root, data_root, allow_home_data_root)?;
        let project_id = sha256_path(&project_root);
        let state_dir = state_directory_path(&data_root, &project_id);

        Ok(Self {
            data_root,
            state_path: state_dir.join("ownership.json"),
            lock_path: state_dir.join("ownership.lock"),
            symlink_intent_log_path: state_dir.join(SYMLINK_INTENT_LOG_FILE),
            project_id,
        })
    }

    pub(crate) fn lock(&self) -> Result<LockedOwnership> {
        ensure_state_directory(&self.data_root, &self.project_id)?;
        let lock_file = open_lock_file(&self.lock_path)?;
        lock_file
            .lock()
            .context("failed to lock MCP ownership store")?;
        let manifest = self
            .read_existing_with_permission_hardening(true, true)?
            .unwrap_or_else(|| empty_manifest(&self.project_id));
        let has_pending_symlink_intents =
            existing_non_symlink(&self.symlink_intent_log_path)?.is_some();

        Ok(LockedOwnership {
            _lock_file: lock_file,
            data_root: self.data_root.clone(),
            state_path: self.state_path.clone(),
            symlink_intent_log_path: self.symlink_intent_log_path.clone(),
            symlink_intent_log_file: None,
            has_pending_symlink_intents,
            project_id: self.project_id.clone(),
            manifest,
        })
    }

    /// Lock one normalized MCP destination shared by all projects using this data root.
    ///
    /// Callers that also hold a project ownership lock must acquire that lock first,
    /// then this destination lock. Never acquire another project ownership lock while
    /// holding a destination lock.
    pub(crate) fn lock_config_path(&self, path: &Path) -> Result<ConfigPathLock> {
        let destination = canonical_normalized_destination_path(path)?;
        let lock_key = config_destination_lock_key(&destination);
        let lock_id = sha256_native_path(CONFIG_DESTINATION_LOCK_DOMAIN, &lock_key);
        let lock_dir = ensure_destination_lock_directory(&self.data_root)?;
        let lock_path = lock_dir.join(format!("{lock_id}.lock"));
        let lock_file = open_lock_file(&lock_path)?;
        lock_file
            .lock()
            .context("failed to lock MCP config destination")?;
        Ok(ConfigPathLock {
            _lock_file: lock_file,
        })
    }

    pub(crate) fn read_existing(&self) -> Result<Option<OwnershipManifest>> {
        self.read_existing_with_permission_hardening(true, false)
    }

    /// Read the ownership journal without changing filesystem permissions.
    /// Used by dry-run commands, which must not mutate state while inspecting it.
    pub(crate) fn read_existing_read_only(&self) -> Result<Option<OwnershipManifest>> {
        self.read_existing_with_permission_hardening(false, false)
    }

    fn read_existing_with_permission_hardening(
        &self,
        harden_permissions: bool,
        truncate_incomplete_intent_tail: bool,
    ) -> Result<Option<OwnershipManifest>> {
        if existing_state_directory(&self.data_root, &self.project_id, harden_permissions)?
            .is_none()
        {
            return Ok(None);
        }
        let manifest = if let Some(metadata) = existing_non_symlink(&self.state_path)? {
            if !metadata.is_file() {
                bail!("MCP ownership manifest is not a regular file");
            }
            if harden_permissions {
                set_private_file_permissions(&self.state_path)?;
            }
            let contents =
                fs::read(&self.state_path).context("failed to read MCP ownership manifest")?;
            Some(parse_manifest(&contents, &self.project_id)?)
        } else {
            None
        };
        let intent_log =
            if let Some(metadata) = existing_non_symlink(&self.symlink_intent_log_path)? {
                if !metadata.is_file() {
                    bail!("MCP symlink intent log is not a regular file");
                }
                if harden_permissions {
                    set_private_file_permissions(&self.symlink_intent_log_path)?;
                }
                Some(
                    fs::read(&self.symlink_intent_log_path)
                        .context("failed to read symlink intent log")?,
                )
            } else {
                None
            };
        if manifest.is_none() && intent_log.is_none() {
            return Ok(None);
        }
        let mut manifest = manifest.unwrap_or_else(|| empty_manifest(&self.project_id));
        if let Some(intent_log) = intent_log {
            let complete_length =
                replay_symlink_intents(&intent_log, &self.project_id, &mut manifest)?;
            if truncate_incomplete_intent_tail && complete_length < intent_log.len() {
                let file = OpenOptions::new()
                    .write(true)
                    .open(&self.symlink_intent_log_path)
                    .context("failed to open incomplete symlink intent log for truncation")?;
                file.set_len(complete_length as u64)
                    .context("failed to truncate incomplete symlink intent log")?;
                file.sync_all()
                    .context("failed to sync truncated symlink intent log")?;
                if let Some(parent) = self.symlink_intent_log_path.parent() {
                    sync_directory(parent)?;
                }
            }
        }
        Ok(Some(manifest))
    }

    #[cfg(test)]
    pub(crate) fn project_id(&self) -> &str {
        &self.project_id
    }

    pub(crate) fn config_path_id(&self, project_root: &Path, path: &Path) -> String {
        config_path_id(project_root, path)
    }
}

impl LockedOwnership {
    pub(crate) fn manifest(&self) -> &OwnershipManifest {
        &self.manifest
    }

    #[cfg(test)]
    pub(crate) fn manifest_mut(&mut self) -> &mut OwnershipManifest {
        &mut self.manifest
    }

    pub(crate) fn managed_symlink_targets(
        &self,
        project_root: &Path,
        config_path: &Path,
    ) -> Option<&BTreeMap<String, ManagedSymlinkRecord>> {
        self.manifest
            .managed_symlink_targets
            .get(&config_path_id(project_root, config_path))
    }

    pub(crate) fn set_managed_symlink_targets(
        &mut self,
        project_root: &Path,
        config_path: &Path,
        targets: &BTreeMap<String, ManagedSymlinkRecord>,
    ) -> bool {
        let config_id = config_path_id(project_root, config_path);
        if targets.is_empty() {
            self.manifest
                .managed_symlink_targets
                .remove(&config_id)
                .is_some()
        } else if self.manifest.managed_symlink_targets.get(&config_id) == Some(targets) {
            false
        } else {
            self.manifest
                .managed_symlink_targets
                .insert(config_id, targets.clone());
            true
        }
    }

    #[cfg(test)]
    pub(crate) fn upsert_managed_symlink_target(
        &mut self,
        project_root: &Path,
        config_path: &Path,
        destination: &str,
        record: &ManagedSymlinkRecord,
    ) -> bool {
        let config_id = config_path_id(project_root, config_path);
        let records = self
            .manifest
            .managed_symlink_targets
            .entry(config_id)
            .or_default();
        if records.get(destination) == Some(record) {
            return false;
        }
        records.insert(destination.to_string(), record.clone());
        true
    }

    pub(crate) fn append_managed_symlink_intent(
        &mut self,
        project_root: &Path,
        config_path: &Path,
        destination: &str,
        record: &ManagedSymlinkRecord,
    ) -> Result<()> {
        self.append_symlink_intent(ManagedSymlinkIntent {
            project_id: self.project_id.clone(),
            config_id: config_path_id(project_root, config_path),
            destination: destination.to_string(),
            record: Some(record.clone()),
        })
    }

    pub(crate) fn append_managed_symlink_intents_batch<'a, I>(
        &mut self,
        project_root: &Path,
        config_path: &Path,
        entries: I,
    ) -> Result<()>
    where
        I: IntoIterator<Item = (&'a str, &'a ManagedSymlinkRecord)>,
    {
        let config_id = config_path_id(project_root, config_path);
        let intents: Vec<ManagedSymlinkIntent> = entries
            .into_iter()
            .map(|(destination, record)| ManagedSymlinkIntent {
                project_id: self.project_id.clone(),
                config_id: config_id.clone(),
                destination: destination.to_string(),
                record: Some(record.clone()),
            })
            .collect();
        self.append_symlink_intents(intents)
    }

    pub(crate) fn remove_managed_symlink_intent(
        &mut self,
        project_root: &Path,
        config_path: &Path,
        destination: &str,
    ) -> Result<()> {
        self.append_symlink_intent(ManagedSymlinkIntent {
            project_id: self.project_id.clone(),
            config_id: config_path_id(project_root, config_path),
            destination: destination.to_string(),
            record: None,
        })
    }

    fn open_symlink_intent_log(&mut self) -> Result<&mut File> {
        if self.symlink_intent_log_file.is_none() {
            let already_exists = existing_non_symlink(&self.symlink_intent_log_path)?.is_some();
            let file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.symlink_intent_log_path)
                .context("failed to open managed symlink intent log")?;
            if !already_exists {
                set_private_file_permissions(&self.symlink_intent_log_path)?;
                if let Some(parent) = self.symlink_intent_log_path.parent() {
                    sync_directory(parent)?;
                }
            }
            self.symlink_intent_log_file = Some(file);
        }
        self.symlink_intent_log_file
            .as_mut()
            .ok_or_else(|| anyhow!("managed symlink intent log handle was not initialized"))
    }

    fn append_symlink_intent(&mut self, intent: ManagedSymlinkIntent) -> Result<()> {
        self.append_symlink_intents(vec![intent])
    }

    fn append_symlink_intents(&mut self, intents: Vec<ManagedSymlinkIntent>) -> Result<()> {
        if intents.is_empty() {
            return Ok(());
        }
        let mut buffer = Vec::new();
        for intent in &intents {
            anyhow::ensure!(
                intent.project_id == self.project_id && !intent.config_id.is_empty(),
                "managed symlink intent does not belong to this project or config"
            );
            anyhow::ensure!(
                !intent.destination.is_empty()
                    && intent
                        .record
                        .as_ref()
                        .is_none_or(|record| !record.agent_ids.is_empty()),
                "managed symlink intent is missing a destination or owner"
            );
            serde_json::to_writer(&mut buffer, intent)
                .context("failed to serialize managed symlink intent")?;
            buffer.push(b'\n');
        }
        let file = self.open_symlink_intent_log()?;
        file.write_all(&buffer)
            .context("failed to append managed symlink intent")?;
        file.sync_all()
            .context("failed to sync managed symlink intent")?;
        for intent in intents {
            if let Some(record) = intent.record {
                self.manifest
                    .managed_symlink_targets
                    .entry(intent.config_id)
                    .or_default()
                    .insert(intent.destination, record);
            } else if let Some(records) = self
                .manifest
                .managed_symlink_targets
                .get_mut(&intent.config_id)
            {
                records.remove(&intent.destination);
                if records.is_empty() {
                    self.manifest
                        .managed_symlink_targets
                        .remove(&intent.config_id);
                }
            }
        }
        self.has_pending_symlink_intents = true;
        Ok(())
    }

    pub(crate) fn has_pending_symlink_intents(&self) -> bool {
        self.has_pending_symlink_intents
    }

    #[cfg(test)]
    pub(crate) fn record_before_write(
        &mut self,
        project_root: &Path,
        config_path: &Path,
        agent_ids: BTreeSet<String>,
        current_content: Option<&str>,
        applied_content: &str,
    ) -> Result<()> {
        self.record_before_write_with_rebase(
            project_root,
            config_path,
            agent_ids,
            current_content,
            applied_content,
            false,
        )
        .map(|_| ())
    }

    pub(crate) fn record_before_write_with_rebase(
        &mut self,
        project_root: &Path,
        config_path: &Path,
        agent_ids: BTreeSet<String>,
        current_content: Option<&str>,
        applied_content: &str,
        allow_rebase: bool,
    ) -> Result<bool> {
        let config_id = config_path_id(project_root, config_path);
        let current_hash = current_content.map(sha256_text);
        let previous = self.manifest.configs.get(&config_id);
        let (original_content, agent_ids) = match previous {
            Some(previous)
                if current_hash == previous.pre_write_sha256
                    || current_hash.as_deref() == Some(previous.applied_sha256.as_str()) =>
            {
                let mut owners = previous.agent_ids.clone();
                owners.extend(agent_ids);
                (previous.original_content.clone(), owners)
            }
            Some(previous) if allow_rebase => {
                let mut owners = previous.agent_ids.clone();
                owners.extend(agent_ids);
                (previous.original_content.clone(), owners)
            }
            Some(_) => bail!(
                "MCP config {} no longer matches its ownership journal; refusing to rebase ownership snapshot",
                config_path.display()
            ),
            None => (current_content.map(str::to_owned), agent_ids),
        };

        let updated = OwnershipRecord {
            agent_ids,
            original_content,
            pre_write_sha256: current_hash,
            applied_sha256: sha256_text(applied_content),
        };
        let changed = self
            .manifest
            .configs
            .get(&config_id)
            .is_none_or(|previous| {
                previous.agent_ids != updated.agent_ids
                    || previous.original_content != updated.original_content
                    || previous.pre_write_sha256 != updated.pre_write_sha256
                    || previous.applied_sha256 != updated.applied_sha256
            });
        self.manifest.configs.insert(config_id, updated);
        Ok(changed)
    }

    pub(crate) fn add_owners_if_recorded(
        &mut self,
        project_root: &Path,
        config_path: &Path,
        current_content: Option<&str>,
        agent_ids: BTreeSet<String>,
    ) -> bool {
        let Some(current_hash) = current_content.map(sha256_text) else {
            return false;
        };
        let config_path = config_path_id(project_root, config_path);
        let Some(record) = self.manifest.configs.get_mut(&config_path) else {
            return false;
        };
        if current_hash != record.applied_sha256
            && Some(current_hash.as_str()) != record.pre_write_sha256.as_deref()
        {
            return false;
        }

        let previous_owner_count = record.agent_ids.len();
        record.agent_ids.extend(agent_ids);
        record.agent_ids.len() != previous_owner_count
    }

    pub(crate) fn remove_record(&mut self, project_root: &Path, config_path: &Path) {
        let config_id = config_path_id(project_root, config_path);
        self.manifest.configs.remove(&config_id);
        self.manifest.managed_server_names.remove(&config_id);
        self.manifest
            .pending_managed_server_names
            .remove(&config_id);
    }

    pub(crate) fn set_managed_server_names(
        &mut self,
        project_root: &Path,
        config_path: &Path,
        managed_server_names: &BTreeSet<String>,
    ) -> bool {
        let config_id = config_path_id(project_root, config_path);
        if managed_server_names.is_empty() {
            self.manifest
                .managed_server_names
                .remove(&config_id)
                .is_some()
        } else {
            self.manifest
                .managed_server_names
                .insert(config_id, managed_server_names.clone())
                .as_ref()
                != Some(managed_server_names)
        }
    }

    pub(crate) fn set_pending_managed_server_names(
        &mut self,
        project_root: &Path,
        config_path: &Path,
        managed_server_names: &BTreeSet<String>,
    ) -> bool {
        let config_id = config_path_id(project_root, config_path);
        self.manifest
            .pending_managed_server_names
            .insert(config_id, managed_server_names.clone())
            .as_ref()
            != Some(managed_server_names)
    }

    pub(crate) fn clear_pending_managed_server_names(
        &mut self,
        project_root: &Path,
        config_path: &Path,
    ) -> bool {
        let config_id = config_path_id(project_root, config_path);
        self.manifest
            .pending_managed_server_names
            .remove(&config_id)
            .is_some()
    }

    /// Resolve an interrupted publication using the exact config content hash.
    pub(crate) fn resolve_pending_managed_server_names(
        &mut self,
        project_root: &Path,
        config_path: &Path,
        current_content: Option<&str>,
    ) -> bool {
        let config_id = config_path_id(project_root, config_path);
        let Some(pending_names) = self
            .manifest
            .pending_managed_server_names
            .get(&config_id)
            .cloned()
        else {
            return false;
        };

        let current_hash = current_content.map(sha256_text);
        match self.manifest.configs.get(&config_id) {
            Some(record) if current_hash.as_deref() == Some(record.applied_sha256.as_str()) => {
                self.set_managed_server_names(project_root, config_path, &pending_names);
            }
            Some(record) if current_hash == record.pre_write_sha256 => {
                // The write did not publish. Keep the last confirmed names.
            }
            Some(_) | None => {
                // An external edit does not confirm the pending names.
            }
        }
        self.manifest
            .pending_managed_server_names
            .remove(&config_id);
        true
    }

    pub(crate) fn promote_pending_managed_server_names(
        &mut self,
        project_root: &Path,
        config_path: &Path,
    ) -> bool {
        let config_id = config_path_id(project_root, config_path);
        let Some(pending_names) = self
            .manifest
            .pending_managed_server_names
            .remove(&config_id)
        else {
            return false;
        };
        self.set_managed_server_names(project_root, config_path, &pending_names);
        true
    }

    pub(crate) fn persist(&mut self) -> Result<()> {
        self.persist_with_prewrite_hook(|_| Ok(()))?;
        self.clear_symlink_intent_log()
    }

    fn persist_with_prewrite_hook<F>(&mut self, before_write: F) -> Result<()>
    where
        F: FnOnce(&Path) -> Result<()>,
    {
        if self.manifest.schema_version != SCHEMA_VERSION {
            bail!(
                "unsupported MCP ownership schema version {}",
                self.manifest.schema_version
            );
        }
        if self.manifest.project_id != self.project_id {
            bail!("MCP ownership manifest belongs to a different project");
        }
        let contents = serde_json::to_vec_pretty(&self.manifest)
            .context("failed to serialize MCP ownership manifest")?;
        let parent = self
            .state_path
            .parent()
            .ok_or_else(|| anyhow!("MCP ownership manifest has no parent directory"))?;
        if ensure_state_directory(&self.data_root, &self.project_id)? != parent {
            bail!("MCP ownership state directory does not match its project id");
        }
        existing_non_symlink(&self.state_path)?;
        let mut temp_file = NamedTempFile::new_in(parent)
            .context("failed to create temporary MCP ownership manifest")?;
        set_private_file_permissions(temp_file.path())?;
        before_write(temp_file.path())?;
        temp_file
            .write_all(&contents)
            .context("failed to write temporary MCP ownership manifest")?;
        temp_file
            .as_file()
            .sync_all()
            .context("failed to sync temporary MCP ownership manifest")?;
        temp_file
            .persist(&self.state_path)
            .map_err(|error| error.error)
            .context("failed to persist MCP ownership manifest")?;
        sync_directory(parent)?;
        Ok(())
    }

    pub(crate) fn persist_or_remove_empty(&mut self) -> Result<()> {
        if !self.manifest.configs.is_empty()
            || !self.manifest.managed_symlink_targets.is_empty()
            || !self.manifest.managed_server_names.is_empty()
            || !self.manifest.pending_managed_server_names.is_empty()
        {
            return self.persist();
        }
        if let Some(metadata) = existing_non_symlink(&self.state_path)? {
            if !metadata.is_file() {
                bail!("MCP ownership manifest is not a regular file");
            }
            fs::remove_file(&self.state_path)
                .context("failed to remove empty MCP ownership manifest")?;
        }
        self.clear_symlink_intent_log()
    }

    fn clear_symlink_intent_log(&mut self) -> Result<()> {
        self.symlink_intent_log_file = None;
        if let Some(metadata) = existing_non_symlink(&self.symlink_intent_log_path)? {
            if !metadata.is_file() {
                bail!("MCP symlink intent log is not a regular file");
            }
            fs::remove_file(&self.symlink_intent_log_path)
                .context("failed to remove persisted symlink intents")?;
            if let Some(parent) = self.symlink_intent_log_path.parent() {
                sync_directory(parent)?;
            }
        }
        self.has_pending_symlink_intents = false;
        Ok(())
    }
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> Result<()> {
    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- path is the already validated private ownership state directory.
    File::open(path)
        .and_then(|directory| directory.sync_all())
        .with_context(|| format!("failed to sync ownership directory {}", path.display()))
}

#[cfg(not(unix))]
fn sync_directory(_path: &Path) -> Result<()> {
    Ok(())
}

fn sha256_text(value: &str) -> String {
    sha256_bytes(value.as_bytes())
}

fn config_path_id(project_root: &Path, path: &Path) -> String {
    let normalized_path = normalize_path(path);
    let project_relative_path = if path.is_absolute() {
        let normalized_root = normalize_path(project_root);
        let lexical_match = normalized_root
            .is_absolute()
            .then(|| normalized_path.strip_prefix(&normalized_root).ok())
            .flatten()
            .map(normalize_path);
        lexical_match.or_else(|| {
            project_root
                .canonicalize()
                .ok()
                .and_then(|root| normalized_path.strip_prefix(root).ok().map(normalize_path))
        })
    } else {
        let normalized_root = normalize_path(project_root);
        if normalized_root.as_os_str().is_empty() {
            Some(normalized_path.clone())
        } else {
            Some(
                normalized_path
                    .strip_prefix(&normalized_root)
                    .map(normalize_path)
                    .unwrap_or(normalized_path.clone()),
            )
        }
    };

    match project_relative_path {
        Some(path) => sha256_native_path(PROJECT_CONFIG_PATH_DOMAIN, &path),
        None => sha256_native_path(GLOBAL_CONFIG_PATH_DOMAIN, &normalized_path),
    }
}

#[cfg(windows)]
fn config_destination_lock_key(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().to_lowercase())
}

#[cfg(not(windows))]
fn config_destination_lock_key(path: &Path) -> PathBuf {
    path.to_path_buf()
}

fn normalize_path(path: &Path) -> PathBuf {
    use std::path::Component;

    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if normalized.file_name().is_some_and(|name| name != "..") {
                    normalized.pop();
                } else if !normalized.has_root() {
                    normalized.push(component.as_os_str());
                }
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

fn canonical_normalized_destination_path(path: &Path) -> Result<PathBuf> {
    use std::path::Component;

    let absolute_path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .context("failed to resolve current directory for MCP destination")?
            .join(path)
    };
    let normalized_path = normalize_path(&absolute_path);
    match fs::canonicalize(&normalized_path) {
        Ok(path) => return Ok(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("failed to canonicalize MCP destination path"),
    }

    let mut existing_ancestor = normalized_path.as_path();
    let mut missing_components = Vec::new();
    loop {
        match fs::symlink_metadata(existing_ancestor) {
            Ok(_) => break,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let Some(Component::Normal(name)) = existing_ancestor.components().next_back()
                else {
                    bail!("MCP destination has a missing non-normal path component");
                };
                missing_components.push(name.to_os_string());
                existing_ancestor = existing_ancestor
                    .parent()
                    .ok_or_else(|| anyhow!("MCP destination has no existing ancestor"))?;
            }
            Err(error) => return Err(error).context("failed to inspect MCP destination path"),
        }
    }

    let mut destination = fs::canonicalize(existing_ancestor)
        .context("failed to canonicalize MCP destination ancestor")?;
    if !missing_components.is_empty()
        && !fs::metadata(&destination)
            .context("failed to inspect MCP destination ancestor")?
            .is_dir()
    {
        bail!("MCP destination ancestor is not a directory");
    }
    for component in missing_components.iter().rev() {
        destination.push(component);
    }
    Ok(destination)
}

#[cfg(unix)]
fn sha256_native_path(domain: &[u8], path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;

    let mut digest = Sha256::new();
    digest.update(domain);
    digest.update(path.as_os_str().as_bytes());
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(windows)]
fn sha256_native_path(domain: &[u8], path: &Path) -> String {
    use std::os::windows::ffi::OsStrExt;

    let mut digest = Sha256::new();
    digest.update(domain);
    for unit in path.as_os_str().encode_wide() {
        digest.update(unit.to_le_bytes());
    }
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(not(any(unix, windows)))]
fn sha256_native_path(domain: &[u8], path: &Path) -> String {
    let mut digest = Sha256::new();
    digest.update(domain);
    digest.update(path.to_string_lossy().as_bytes());
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(crate) fn sha256_bytes(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn parse_manifest(contents: &[u8], project_id: &str) -> Result<OwnershipManifest> {
    let mut manifest: OwnershipManifest =
        serde_json::from_slice(contents).context("MCP ownership manifest is malformed")?;
    let original_version = manifest.schema_version;
    match manifest.schema_version {
        1..=3 => manifest.schema_version = SCHEMA_VERSION,
        SCHEMA_VERSION => {}
        version => bail!("unsupported MCP ownership schema version {version}"),
    }
    if original_version <= 3 {
        for records in manifest.managed_symlink_targets.values_mut() {
            for record in records.values_mut() {
                record.legacy_backup_restore = record.backup_identity.is_none();
            }
        }
    }
    if manifest.project_id != project_id {
        bail!("MCP ownership manifest belongs to a different project");
    }
    Ok(manifest)
}

fn replay_symlink_intents(
    contents: &[u8],
    project_id: &str,
    manifest: &mut OwnershipManifest,
) -> Result<usize> {
    let complete_length = intent_log_complete_length(contents);
    let text = std::str::from_utf8(&contents[..complete_length])
        .context("MCP symlink intent log is not UTF-8")?;
    for line in text.lines().filter(|line| !line.is_empty()) {
        let intent: ManagedSymlinkIntent =
            serde_json::from_str(line).context("MCP symlink intent log is malformed")?;
        anyhow::ensure!(
            intent.project_id == project_id && !intent.config_id.is_empty(),
            "MCP symlink intent log belongs to a different project or config"
        );
        anyhow::ensure!(
            !intent.destination.is_empty(),
            "MCP symlink intent log contains an empty destination"
        );
        if let Some(record) = &intent.record {
            anyhow::ensure!(
                !record.agent_ids.is_empty(),
                "MCP symlink intent log contains an empty owner set"
            );
        }
        if let Some(record) = intent.record {
            manifest
                .managed_symlink_targets
                .entry(intent.config_id)
                .or_default()
                .insert(intent.destination, record);
        } else if let Some(records) = manifest.managed_symlink_targets.get_mut(&intent.config_id) {
            records.remove(&intent.destination);
            if records.is_empty() {
                manifest.managed_symlink_targets.remove(&intent.config_id);
            }
        }
    }
    Ok(complete_length)
}

fn intent_log_complete_length(contents: &[u8]) -> usize {
    if contents.ends_with(b"\n") {
        contents.len()
    } else {
        contents
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |index| index + 1)
    }
}

#[cfg(unix)]
fn sha256_path(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;

    sha256_bytes(path.as_os_str().as_bytes())
}

#[cfg(windows)]
fn sha256_path(path: &Path) -> String {
    use std::os::windows::ffi::OsStrExt;

    let mut digest = Sha256::new();
    for unit in path.as_os_str().encode_wide() {
        digest.update(unit.to_le_bytes());
    }
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(not(any(unix, windows)))]
fn sha256_path(path: &Path) -> String {
    sha256_text(&path.to_string_lossy())
}

fn ensure_state_directory(data_root: &Path, project_id: &str) -> Result<PathBuf> {
    fs::create_dir_all(data_root).context("failed to create local data directory")?;
    let mut state_dir = data_root.to_path_buf();
    for component in ["agentsync", "mcp-ownership", project_id] {
        state_dir.push(component);
        match fs::create_dir(&state_dir) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(error).context("failed to create MCP ownership state directory");
            }
        }
        let metadata = existing_non_symlink(&state_dir)?
            .ok_or_else(|| anyhow!("MCP ownership state directory disappeared"))?;
        if !metadata.is_dir() {
            bail!("MCP ownership state path is not a directory");
        }
        set_private_directory_permissions(&state_dir)?;
    }
    Ok(state_dir)
}

fn ensure_destination_lock_directory(data_root: &Path) -> Result<PathBuf> {
    fs::create_dir_all(data_root).context("failed to create local data directory for MCP locks")?;
    let metadata = existing_non_symlink(data_root)?
        .ok_or_else(|| anyhow!("MCP destination lock data directory disappeared"))?;
    if !metadata.is_dir() {
        bail!("MCP destination lock data path is not a directory");
    }

    let mut lock_dir = data_root.to_path_buf();
    for component in ["agentsync", "mcp-config-locks"] {
        lock_dir.push(component);
        match fs::create_dir(&lock_dir) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(error).context("failed to create MCP destination lock directory");
            }
        }
        let metadata = existing_non_symlink(&lock_dir)?
            .ok_or_else(|| anyhow!("MCP destination lock directory disappeared"))?;
        if !metadata.is_dir() {
            bail!("MCP destination lock path is not a directory");
        }
        set_private_directory_permissions(&lock_dir)?;
    }
    Ok(lock_dir)
}

fn state_directory_path(data_root: &Path, project_id: &str) -> PathBuf {
    data_root
        .join("agentsync")
        .join("mcp-ownership")
        .join(project_id)
}

fn canonical_data_root(
    project_root: &Path,
    data_root: &Path,
    allow_home_data_root: bool,
) -> Result<PathBuf> {
    let home_root = dirs::home_dir().and_then(|home| fs::canonicalize(home).ok());
    canonical_data_root_with_home(
        project_root,
        data_root,
        home_root.as_deref(),
        allow_home_data_root,
    )
}

fn configured_data_root(override_path: Option<std::ffi::OsString>) -> Result<PathBuf> {
    match override_path {
        Some(path) if path.is_empty() => bail!("AGENTSYNC_DATA_DIR must not be empty"),
        Some(path) => {
            let path = PathBuf::from(path);
            if !path.is_absolute() {
                bail!("AGENTSYNC_DATA_DIR must be an absolute path");
            }
            Ok(path)
        }
        None => dirs::data_local_dir()
            .ok_or_else(|| anyhow!("could not resolve the local data directory")),
    }
}

fn canonical_data_root_with_home(
    project_root: &Path,
    data_root: &Path,
    home_root: Option<&Path>,
    allow_home_data_root: bool,
) -> Result<PathBuf> {
    use std::path::Component;

    let absolute_data_root = if data_root.is_absolute() {
        data_root.to_path_buf()
    } else {
        std::env::current_dir()
            .context("failed to resolve current directory")?
            .join(data_root)
    };
    let mut existing_ancestor = absolute_data_root.as_path();
    let mut missing_components = Vec::new();

    loop {
        match fs::symlink_metadata(existing_ancestor) {
            Ok(_) => break,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let Some(Component::Normal(name)) = existing_ancestor.components().next_back()
                else {
                    bail!("local data directory has a missing non-normal path component");
                };
                missing_components.push(name.to_os_string());
                existing_ancestor = existing_ancestor
                    .parent()
                    .ok_or_else(|| anyhow!("local data directory has no existing ancestor"))?;
            }
            Err(error) => return Err(error).context("failed to inspect local data directory"),
        }
    }

    let mut resolved_data_root = fs::canonicalize(existing_ancestor)
        .context("failed to resolve local data directory ancestor")?;
    let ancestor_metadata = fs::metadata(&resolved_data_root)
        .context("failed to inspect resolved local data directory ancestor")?;
    if !ancestor_metadata.is_dir() {
        bail!("local data directory ancestor is not a directory");
    }
    for component in missing_components.iter().rev() {
        resolved_data_root.push(component);
    }

    let project_is_home =
        allow_home_data_root && home_root.is_some_and(|home| project_root == home);
    if resolved_data_root.starts_with(project_root) && !project_is_home {
        bail!("MCP ownership journal directory must be outside the project root");
    }

    Ok(resolved_data_root)
}

fn existing_state_directory(
    data_root: &Path,
    project_id: &str,
    harden_permissions: bool,
) -> Result<Option<PathBuf>> {
    let Some(metadata) = existing_non_symlink(data_root)? else {
        return Ok(None);
    };
    if !metadata.is_dir() {
        bail!("MCP ownership state path is not a directory");
    }

    let mut state_dir = data_root.to_path_buf();
    for component in ["agentsync", "mcp-ownership", project_id] {
        state_dir.push(component);
        let Some(metadata) = existing_non_symlink(&state_dir)? else {
            return Ok(None);
        };
        if !metadata.is_dir() {
            bail!("MCP ownership state path is not a directory");
        }
        if harden_permissions {
            set_private_directory_permissions(&state_dir)?;
        }
    }
    Ok(Some(state_dir))
}

fn existing_non_symlink(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            bail!("refusing symlink in MCP ownership state");
        }
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("failed to inspect MCP ownership state"),
    }
}

fn open_lock_file(path: &Path) -> Result<File> {
    let mut create_options = OpenOptions::new();
    create_options.create_new(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        create_options.mode(0o600);
    }
    let file = match create_options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let metadata = existing_non_symlink(path)?
                .ok_or_else(|| anyhow!("MCP ownership lock disappeared"))?;
            if !metadata.is_file() {
                bail!("MCP ownership lock is not a regular file");
            }
            set_private_file_permissions(path)?;
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(path)
                .context("failed to open MCP ownership lock")?
        }
        Err(error) => {
            return Err(error).context("failed to create MCP ownership lock");
        }
    };
    set_private_file_permissions(path)?;
    Ok(file)
}

fn set_private_directory_permissions(path: &Path) -> Result<()> {
    crate::mcp::set_restricted_directory_permissions(path)
        .context("failed to restrict MCP ownership directory")
}

fn set_private_file_permissions(path: &Path) -> Result<()> {
    crate::mcp::set_restricted_permissions(path).context("failed to restrict MCP ownership file")
}

#[cfg(test)]
mod tests {
    use super::{
        ManagedSymlinkRecord, McpOwnershipStore, OwnershipManifest, OwnershipRecord,
        SCHEMA_VERSION, canonical_data_root_with_home, configured_data_root, sha256_text,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::{Path, PathBuf};
    use tempfile::TempDir;

    #[test]
    fn data_dir_override_rejects_relative_paths() {
        let error = configured_data_root(Some("relative-cache".into())).unwrap_err();
        assert!(error.to_string().contains("absolute path"));
    }

    #[test]
    fn ownership_store_roundtrips_records() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        std::fs::create_dir_all(&project).unwrap();
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        let original = Some("{\"mcpServers\":{\"search\":{\"command\":\"old\"}}}".to_string());
        let existing_file = OwnershipRecord {
            agent_ids: BTreeSet::from(["claude".to_string()]),
            original_content: original.clone(),
            pre_write_sha256: Some(sha256_text(original.as_deref().unwrap())),
            applied_sha256: sha256_text("{\"mcpServers\":{\"search\":{\"command\":\"managed\"}}}"),
        };
        let new_file = OwnershipRecord {
            agent_ids: BTreeSet::from(["opencode".to_string()]),
            original_content: None,
            pre_write_sha256: None,
            applied_sha256: sha256_text("{\"mcp\":{\"search\":{\"command\":[\"managed\"]}}}"),
        };
        let claude_config_id = store.config_path_id(&project, &project.join(".mcp.json"));
        let opencode_config_id = store.config_path_id(&project, &project.join("opencode.json"));
        {
            let mut locked = store.lock().unwrap();
            locked
                .manifest_mut()
                .configs
                .insert(claude_config_id.clone(), existing_file);
            locked
                .manifest_mut()
                .configs
                .insert(opencode_config_id.clone(), new_file);
            locked.persist().unwrap();
        }
        let loaded = store.lock().unwrap();
        assert_eq!(
            loaded.manifest().configs[&claude_config_id].original_content,
            original
        );
        assert_eq!(
            loaded.manifest().configs[&opencode_config_id].original_content,
            None
        );
        assert_eq!(loaded.manifest().project_id, store.project_id());
    }

    #[test]
    fn opening_missing_ownership_store_has_no_filesystem_side_effect() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        fs::create_dir_all(&project).unwrap();

        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();

        assert_eq!(store.project_id().len(), 64);
        assert!(store.read_existing().unwrap().is_none());
        assert!(
            !data_root.exists(),
            "opening the store must not create paths"
        );
    }

    #[test]
    fn ownership_manifest_is_secured_before_snapshot_bytes_are_written() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        fs::create_dir_all(&project).unwrap();
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        let mut locked = store.lock().unwrap();

        locked
            .persist_with_prewrite_hook(|temp_path| {
                assert_eq!(
                    fs::metadata(temp_path)?.len(),
                    0,
                    "manifest bytes must not be written before permissions are enforced"
                );
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn corrupted_manifest_is_rejected_without_overwriting() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        std::fs::create_dir_all(&project).unwrap();
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        drop(store.lock().unwrap());
        let corrupted = b"{\"schema_version\":";
        std::fs::write(&store.state_path, corrupted).unwrap();

        assert!(store.read_existing().is_err());
        assert!(store.lock().is_err());
        assert_eq!(std::fs::read(&store.state_path).unwrap(), corrupted);
    }

    #[test]
    fn manifest_with_different_project_id_is_rejected() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        std::fs::create_dir_all(&project).unwrap();
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        drop(store.lock().unwrap());
        std::fs::write(
            &store.state_path,
            r#"{"schema_version":1,"project_id":"different-project","configs":{}}"#,
        )
        .unwrap();

        assert!(store.read_existing().is_err());
        assert!(store.lock().is_err());
    }

    #[test]
    fn legacy_schema_one_manifest_migrates_without_guessing_managed_names() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        fs::create_dir_all(&project).unwrap();
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        fs::create_dir_all(store.state_path.parent().unwrap()).unwrap();
        let original_content = r#"{"mcpServers":{"local":{"command":"local"}}}"#;
        let legacy_manifest = serde_json::json!({
            "schema_version": 1,
            "project_id": store.project_id(),
            "configs": {
                "legacy-config": {
                    "agent_ids": ["junie"],
                    "original_content": original_content,
                    "pre_write_sha256": null,
                    "applied_sha256": sha256_text("applied config")
                }
            }
        });
        fs::write(
            &store.state_path,
            serde_json::to_vec(&legacy_manifest).unwrap(),
        )
        .unwrap();

        let loaded = store.read_existing_read_only().unwrap().unwrap();

        assert_eq!(loaded.schema_version, SCHEMA_VERSION);
        assert!(loaded.managed_server_names.is_empty());
        assert!(loaded.pending_managed_server_names.is_empty());
        assert!(loaded.managed_symlink_targets.is_empty());
        assert_eq!(
            loaded.configs["legacy-config"].original_content.as_deref(),
            Some(original_content)
        );

        let mut locked = store.lock().unwrap();
        locked.persist().unwrap();
        let persisted: serde_json::Value =
            serde_json::from_slice(&fs::read(&store.state_path).unwrap()).unwrap();
        assert_eq!(persisted["schema_version"], SCHEMA_VERSION);
    }

    #[test]
    fn schema_two_manifest_migrates_to_schema_four() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        fs::create_dir_all(&project).unwrap();
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        fs::create_dir_all(store.state_path.parent().unwrap()).unwrap();
        let manifest = serde_json::json!({
            "schema_version": 2,
            "project_id": store.project_id(),
            "configs": {},
            "managed_server_names": {}
        });
        fs::write(&store.state_path, serde_json::to_vec(&manifest).unwrap()).unwrap();

        let loaded = store.read_existing_read_only().unwrap().unwrap();

        assert_eq!(loaded.schema_version, SCHEMA_VERSION);
        assert!(loaded.pending_managed_server_names.is_empty());
        assert!(loaded.managed_symlink_targets.is_empty());

        let mut locked = store.lock().unwrap();
        locked.persist().unwrap();
        let persisted: serde_json::Value =
            serde_json::from_slice(&fs::read(&store.state_path).unwrap()).unwrap();
        assert_eq!(persisted["schema_version"], SCHEMA_VERSION);
    }

    #[test]
    fn schema_three_manifest_migrates_to_schema_four_with_no_pending_target() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        fs::create_dir_all(&project).unwrap();
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        fs::create_dir_all(store.state_path.parent().unwrap()).unwrap();
        let manifest = serde_json::json!({
            "schema_version": 3,
            "project_id": store.project_id(),
            "configs": {},
            "managed_symlink_targets": {
                "config-id": {
                    "dest.md": {
                        "agent_id": "opencode",
                        "expected_target": ".agents/source.md"
                    }
                }
            }
        });
        fs::write(&store.state_path, serde_json::to_vec(&manifest).unwrap()).unwrap();

        let migrated = store.read_existing_read_only().unwrap().unwrap();
        assert_eq!(migrated.schema_version, SCHEMA_VERSION);
        assert_eq!(
            migrated.managed_symlink_targets["config-id"]["dest.md"].pending_target,
            None
        );
    }

    #[test]
    fn managed_symlink_targets_persist_without_mcp_config_records() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        fs::create_dir_all(&project).unwrap();
        let config_path = Path::new(".agents/agentsync.toml");
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        let mut locked = store.lock().unwrap();
        let targets = BTreeMap::from([(
            ".opencode/backend.md".into(),
            ManagedSymlinkRecord {
                agent_ids: BTreeSet::from(["opencode".into()]),
                expected_target: "../.agents/skills/backend.md".into(),
                pending_target: None,
                backup_identity: None,
                pending_backup_identity: None,
                legacy_backup_restore: false,
            },
        )]);

        assert!(locked.set_managed_symlink_targets(&project, config_path, &targets));
        assert!(!locked.set_managed_symlink_targets(&project, config_path, &targets));
        locked.persist_or_remove_empty().unwrap();
        drop(locked);

        let manifest = store.read_existing_read_only().unwrap().unwrap();
        assert!(manifest.configs.is_empty());
        assert_eq!(
            manifest.managed_symlink_targets[&store.config_path_id(&project, config_path)],
            targets
        );
    }

    #[test]
    fn upsert_managed_symlink_target_reports_changes_incrementally() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        fs::create_dir_all(&project).unwrap();
        let config_path = Path::new(".agents/agentsync.toml");
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        let mut locked = store.lock().unwrap();

        let initial = ManagedSymlinkRecord {
            agent_ids: BTreeSet::from(["opencode".into()]),
            expected_target: "../.agents/skills/backend.md".into(),
            pending_target: None,
            backup_identity: None,
            pending_backup_identity: None,
            legacy_backup_restore: false,
        };

        assert!(locked.upsert_managed_symlink_target(
            &project,
            config_path,
            ".opencode/backend.md",
            &initial,
        ));
        assert!(!locked.upsert_managed_symlink_target(
            &project,
            config_path,
            ".opencode/backend.md",
            &initial,
        ));

        let mut updated = initial.clone();
        updated.expected_target = "../.agents/skills/backend-v2.md".into();
        updated.agent_ids.insert("claude".into());

        assert!(locked.upsert_managed_symlink_target(
            &project,
            config_path,
            ".opencode/backend.md",
            &updated,
        ));
        assert!(!locked.upsert_managed_symlink_target(
            &project,
            config_path,
            ".opencode/backend.md",
            &updated,
        ));

        let second = ManagedSymlinkRecord {
            agent_ids: BTreeSet::from(["claude".into()]),
            expected_target: ".agents/CLAUDE.md".into(),
            pending_target: None,
            backup_identity: None,
            pending_backup_identity: None,
            legacy_backup_restore: false,
        };
        assert!(locked.upsert_managed_symlink_target(&project, config_path, "CLAUDE.md", &second,));

        let expected = BTreeMap::from([
            (".opencode/backend.md".to_string(), updated),
            ("CLAUDE.md".to_string(), second),
        ]);
        assert!(!locked.set_managed_symlink_targets(&project, config_path, &expected));
        assert_eq!(
            locked.managed_symlink_targets(&project, config_path),
            Some(&expected)
        );
    }

    #[test]
    fn incomplete_intent_log_suffix_is_discarded_before_appending() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        fs::create_dir_all(&project).unwrap();
        let config_path = Path::new("agentsync.toml");
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        let initial_lock = store.lock().unwrap();
        let intent_log = store
            .state_path
            .parent()
            .unwrap()
            .join(super::SYMLINK_INTENT_LOG_FILE);
        fs::write(&intent_log, b"{\"partial\":").unwrap();
        drop(initial_lock);

        let mut locked = store.lock().unwrap();
        locked
            .append_managed_symlink_intent(
                &project,
                config_path,
                "dest.md",
                &ManagedSymlinkRecord {
                    agent_ids: BTreeSet::from(["opencode".into()]),
                    expected_target: ".agents/source.md".into(),
                    pending_target: None,
                    backup_identity: None,
                    pending_backup_identity: None,
                    legacy_backup_restore: false,
                },
            )
            .unwrap();
        locked.persist_or_remove_empty().unwrap();
        drop(locked);

        let manifest = store.read_existing_read_only().unwrap().unwrap();
        assert!(
            manifest.managed_symlink_targets[&store.config_path_id(&project, config_path)]
                .contains_key("dest.md")
        );
        assert!(!intent_log.exists());
    }

    #[test]
    fn ownership_debug_redacts_original_config_snapshots() {
        let record = OwnershipRecord {
            agent_ids: BTreeSet::from(["opencode".into()]),
            original_content: Some("ORIGINAL_MCP_CONTENT_CANARY".into()),
            pre_write_sha256: None,
            applied_sha256: "applied-hash".into(),
        };
        let manifest = OwnershipManifest {
            schema_version: SCHEMA_VERSION,
            project_id: "project-id".into(),
            configs: BTreeMap::from([("config-id".into(), record)]),
            managed_server_names: BTreeMap::new(),
            pending_managed_server_names: BTreeMap::new(),
            managed_symlink_targets: BTreeMap::new(),
        };

        let debug = format!("{manifest:?}");
        assert!(!debug.contains("ORIGINAL_MCP_CONTENT_CANARY"));
        assert!(debug.contains("config_count: 1"));
    }

    #[test]
    fn manifest_with_unsupported_schema_is_rejected() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        std::fs::create_dir_all(&project).unwrap();
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        drop(store.lock().unwrap());
        std::fs::write(
            &store.state_path,
            format!(
                "{{\"schema_version\":{},\"project_id\":\"{}\",\"configs\":{{}}}}",
                SCHEMA_VERSION + 1,
                store.project_id(),
            ),
        )
        .unwrap();

        assert!(store.read_existing().is_err());
        assert!(store.lock().is_err());
    }

    #[test]
    fn record_before_write_preserves_original_and_unions_owners_on_reapply() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        std::fs::create_dir_all(&project).unwrap();
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        let mut locked = store.lock().unwrap();
        let path = std::path::Path::new(".mcp.json");
        let config_id = store.config_path_id(&project, path);

        locked
            .record_before_write(
                &project,
                path,
                BTreeSet::from(["claude".to_string()]),
                Some("original"),
                "applied once",
            )
            .unwrap();
        locked
            .record_before_write(
                &project,
                path,
                BTreeSet::from(["opencode".to_string()]),
                Some("applied once"),
                "applied twice",
            )
            .unwrap();

        let record = &locked.manifest().configs[&config_id];
        let pre_write_hash = sha256_text("applied once");
        assert_eq!(record.original_content.as_deref(), Some("original"));
        assert_eq!(
            record.pre_write_sha256.as_deref(),
            Some(pre_write_hash.as_str())
        );
        assert_eq!(record.applied_sha256, sha256_text("applied twice"));
        assert_eq!(
            record.agent_ids,
            BTreeSet::from(["claude".into(), "opencode".into()])
        );
    }

    #[test]
    fn add_owners_if_recorded_preserves_snapshot_and_hashes() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        fs::create_dir_all(&project).unwrap();
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        let path = std::path::Path::new(".mcp.json");
        let config_id = store.config_path_id(&project, path);

        let mut locked = store.lock().unwrap();
        assert!(!locked.add_owners_if_recorded(
            &project,
            path,
            Some("original"),
            BTreeSet::from(["vscode".to_string()]),
        ));
        assert!(locked.manifest().configs.is_empty());

        locked
            .record_before_write(
                &project,
                path,
                BTreeSet::from(["vscode".to_string()]),
                Some("original"),
                "applied",
            )
            .unwrap();
        let original_content = locked.manifest().configs[&config_id]
            .original_content
            .clone();
        let pre_write_sha256 = locked.manifest().configs[&config_id]
            .pre_write_sha256
            .clone();
        let applied_sha256 = locked.manifest().configs[&config_id].applied_sha256.clone();

        assert!(locked.add_owners_if_recorded(
            &project,
            path,
            Some("applied"),
            BTreeSet::from(["copilot".to_string()]),
        ));
        let record = &locked.manifest().configs[&config_id];
        assert_eq!(record.original_content, original_content);
        assert_eq!(record.pre_write_sha256, pre_write_sha256);
        assert_eq!(record.applied_sha256, applied_sha256);
        assert_eq!(
            record.agent_ids,
            BTreeSet::from(["copilot".into(), "vscode".into()])
        );

        assert!(locked.add_owners_if_recorded(
            &project,
            path,
            Some("original"),
            BTreeSet::from(["cursor".to_string()]),
        ));
        assert_eq!(
            locked.manifest().configs[&config_id].agent_ids,
            BTreeSet::from(["copilot".into(), "cursor".into(), "vscode".into()])
        );

        assert!(!locked.add_owners_if_recorded(
            &project,
            path,
            Some("externally changed"),
            BTreeSet::from(["claude".to_string()]),
        ));
        assert_eq!(
            locked.manifest().configs[&config_id].agent_ids,
            BTreeSet::from(["copilot".into(), "cursor".into(), "vscode".into()])
        );
    }

    #[test]
    fn record_before_write_rejects_unrecognized_content_without_mutating_record() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        std::fs::create_dir_all(&project).unwrap();
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        let mut locked = store.lock().unwrap();
        let path = std::path::Path::new(".mcp.json");
        let config_id = store.config_path_id(&project, path);

        locked
            .record_before_write(
                &project,
                path,
                BTreeSet::from(["claude".to_string()]),
                Some("original"),
                "applied",
            )
            .unwrap();
        let original_record = locked.manifest().configs[&config_id].clone();
        let manifest_before = serde_json::to_vec(locked.manifest()).unwrap();

        let error = locked
            .record_before_write(
                &project,
                path,
                BTreeSet::from(["opencode".to_string()]),
                Some("foreign content"),
                "applied again",
            )
            .unwrap_err();

        assert!(error.to_string().contains("refusing to rebase"));
        assert_eq!(
            serde_json::to_vec(locked.manifest()).unwrap(),
            manifest_before,
            "a rejected reapply must leave the complete manifest unchanged"
        );
        let record = &locked.manifest().configs[&config_id];
        assert_eq!(record.original_content, original_record.original_content);
        assert_eq!(record.pre_write_sha256, original_record.pre_write_sha256);
        assert_eq!(record.applied_sha256, original_record.applied_sha256);
        assert_eq!(record.agent_ids, original_record.agent_ids);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_manifest_is_rejected() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        std::fs::create_dir_all(&project).unwrap();
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        drop(store.lock().unwrap());
        let external_manifest = temp.path().join("external.json");
        std::fs::write(
            &external_manifest,
            format!(
                "{{\"schema_version\":1,\"project_id\":\"{}\",\"configs\":{{}}}}",
                store.project_id()
            ),
        )
        .unwrap();
        symlink(&external_manifest, &store.state_path).unwrap();

        assert!(store.read_existing().is_err());
        assert!(store.lock().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_state_directory_is_rejected() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        let external_state_dir = temp.path().join("external-state");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&external_state_dir).unwrap();
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        let state_dir = store.state_path.parent().unwrap();
        let ownership_root = state_dir.parent().unwrap();
        std::fs::create_dir_all(ownership_root).unwrap();
        symlink(&external_state_dir, state_dir).unwrap();

        assert!(store.read_existing().is_err());
        assert!(store.lock().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_lock_is_rejected() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        std::fs::create_dir_all(&project).unwrap();
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        drop(store.lock().unwrap());
        let external_lock = temp.path().join("external.lock");
        std::fs::write(&external_lock, b"").unwrap();
        std::fs::remove_file(&store.lock_path).unwrap();
        symlink(&external_lock, &store.lock_path).unwrap();

        assert!(store.lock().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn ownership_store_uses_private_directory_and_file_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        std::fs::create_dir_all(&project).unwrap();
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        let mut locked = store.lock().unwrap();
        locked.persist().unwrap();

        let state_dir = store.state_path.parent().unwrap();
        assert_eq!(
            std::fs::metadata(state_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&store.state_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(&store.lock_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );

        drop(locked);
        std::fs::set_permissions(&store.state_path, std::fs::Permissions::from_mode(0o644))
            .unwrap();
        std::fs::set_permissions(state_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(store.read_existing().unwrap().is_some());
        assert_eq!(
            std::fs::metadata(state_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&store.state_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    #[test]
    fn different_canonical_project_roots_use_separate_state() {
        let temp = TempDir::new().unwrap();
        let first_project = temp.path().join("first-project");
        let second_project = temp.path().join("second-project");
        let data_root = temp.path().join("local-data");
        std::fs::create_dir_all(&first_project).unwrap();
        std::fs::create_dir_all(&second_project).unwrap();
        let first_store = McpOwnershipStore::open_at(&first_project, &data_root).unwrap();
        let second_store = McpOwnershipStore::open_at(&second_project, &data_root).unwrap();
        assert_ne!(first_store.project_id(), second_store.project_id());
        assert_ne!(first_store.state_path, second_store.state_path);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn ownership_store_distinguishes_non_utf8_project_roots() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let temp = TempDir::new().unwrap();
        let data_root = temp.path().join("local-data");
        let first_project = temp
            .path()
            .join(OsString::from_vec(b"project-\x80".to_vec()));
        let second_project = temp
            .path()
            .join(OsString::from_vec(b"project-\x81".to_vec()));
        fs::create_dir_all(&first_project).unwrap();
        fs::create_dir_all(&second_project).unwrap();

        let first_store = McpOwnershipStore::open_at(&first_project, &data_root).unwrap();
        let second_store = McpOwnershipStore::open_at(&second_project, &data_root).unwrap();

        assert_ne!(first_store.project_id(), second_store.project_id());
    }

    #[cfg(unix)]
    #[test]
    fn ownership_config_ids_distinguish_non_utf8_paths() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        fs::create_dir_all(&project).unwrap();
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        let first_config = project.join(OsString::from_vec(b"mcp-\x80.json".to_vec()));
        let second_config = project.join(OsString::from_vec(b"mcp-\x81.json".to_vec()));
        assert_ne!(
            store.config_path_id(&project, &first_config),
            store.config_path_id(&project, &second_config)
        );
        let mut locked = store.lock().unwrap();

        locked
            .record_before_write(
                &project,
                &first_config,
                BTreeSet::from(["claude".to_string()]),
                None,
                "first applied",
            )
            .unwrap();
        locked
            .record_before_write(
                &project,
                &second_config,
                BTreeSet::from(["claude".to_string()]),
                None,
                "second applied",
            )
            .unwrap();

        assert_eq!(locked.manifest().configs.len(), 2);
    }

    #[test]
    fn ownership_config_ids_are_relative_to_the_project_root() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        fs::create_dir_all(&project).unwrap();
        let relative_root_store =
            McpOwnershipStore::open_at(std::path::Path::new("."), &data_root).unwrap();
        let absolute_root_store = McpOwnershipStore::open_at(&project, &data_root).unwrap();

        assert_eq!(
            relative_root_store.config_path_id(
                std::path::Path::new("."),
                std::path::Path::new("./.mcp.json")
            ),
            absolute_root_store.config_path_id(&project, &project.join(".mcp.json"))
        );

        let global_config = temp.path().join("global-mcp.json");
        assert_eq!(
            relative_root_store.config_path_id(std::path::Path::new("."), &global_config),
            absolute_root_store.config_path_id(&project, &global_config)
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_data_root_uses_one_canonical_read_write_location() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let real_data_root = temp.path().join("real-data");
        let data_root_link = temp.path().join("data-link");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&real_data_root).unwrap();
        symlink(&real_data_root, &data_root_link).unwrap();

        let store = McpOwnershipStore::open_at(&project, &data_root_link).unwrap();
        let expected_root = real_data_root.canonicalize().unwrap();
        assert_eq!(
            store.state_path,
            expected_root
                .join("agentsync/mcp-ownership")
                .join(store.project_id())
                .join("ownership.json")
        );

        store.lock().unwrap().persist().unwrap();
        assert!(store.read_existing().unwrap().is_some());
    }

    #[cfg(unix)]
    #[test]
    fn missing_data_root_resolves_symlinked_existing_ancestor_without_creating_it() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let real_data_parent = temp.path().join("real-data-parent");
        let data_parent_link = temp.path().join("data-parent-link");
        let data_root = data_parent_link.join("missing/nested");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&real_data_parent).unwrap();
        symlink(&real_data_parent, &data_parent_link).unwrap();

        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        let expected_root = real_data_parent
            .canonicalize()
            .unwrap()
            .join("missing/nested");
        assert_eq!(
            store.state_path,
            expected_root
                .join("agentsync/mcp-ownership")
                .join(store.project_id())
                .join("ownership.json")
        );
        assert!(store.read_existing().unwrap().is_none());
        assert!(!real_data_parent.join("missing").exists());
    }

    #[cfg(unix)]
    #[test]
    fn dangling_data_root_symlink_is_rejected_without_side_effects() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("dangling-data");
        fs::create_dir_all(&project).unwrap();
        symlink(temp.path().join("missing-target"), &data_root).unwrap();

        assert!(McpOwnershipStore::open_at(&project, &data_root).is_err());
        assert!(data_root.is_symlink());
    }

    #[test]
    fn data_root_inside_project_is_rejected_before_creating_state() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = project.join(".local-data");
        fs::create_dir_all(&project).unwrap();

        assert!(McpOwnershipStore::open_at(&project, &data_root).is_err());
        assert!(!data_root.exists());
    }

    #[test]
    #[cfg(unix)]
    fn ownership_store_uses_agentsync_data_dir_override() {
        const CHILD_MARKER: &str = "AGENTSYNC_TEST_DATA_DIR_OVERRIDE_CHILD";
        const PROJECT_ROOT: &str = "AGENTSYNC_TEST_DATA_DIR_OVERRIDE_PROJECT";

        if std::env::var_os(CHILD_MARKER).is_some() {
            let project_root = PathBuf::from(std::env::var_os(PROJECT_ROOT).unwrap());
            McpOwnershipStore::open(&project_root)
                .unwrap()
                .lock()
                .unwrap()
                .persist()
                .unwrap();
            return;
        }

        let temp = TempDir::new().unwrap();
        let project_root = temp.path().join("project");
        let explicit_data_root = temp.path().join("explicit-data");
        let fallback_data_root = temp.path().join("fallback-data");
        let fake_home = temp.path().join("home");
        fs::create_dir_all(&project_root).unwrap();
        fs::create_dir_all(&fallback_data_root).unwrap();
        fs::create_dir_all(&fake_home).unwrap();

        // nosemgrep: rust.lang.security.current-exe.current-exe -- the test launches itself as a child to isolate environment variables.
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("mcp_ownership::tests::ownership_store_uses_agentsync_data_dir_override")
            .arg("--nocapture")
            .env(CHILD_MARKER, "1")
            .env(PROJECT_ROOT, &project_root)
            .env("AGENTSYNC_DATA_DIR", &explicit_data_root)
            .env("XDG_DATA_HOME", &fallback_data_root)
            .env("HOME", &fake_home)
            .output()
            .unwrap();

        assert!(
            output.status.success(),
            "child failed:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(explicit_data_root.join("agentsync/mcp-ownership").is_dir());
        assert!(
            !fallback_data_root.join("agentsync").exists(),
            "the platform default data directory must not be used when the override is set"
        );
    }

    #[test]
    #[cfg(unix)]
    fn explicit_data_dir_override_inside_home_project_is_rejected() {
        const CHILD_MARKER: &str = "AGENTSYNC_TEST_HOME_OVERRIDE_CHILD";
        const PROJECT_ROOT: &str = "AGENTSYNC_TEST_HOME_OVERRIDE_PROJECT";
        const DATA_ROOT: &str = "AGENTSYNC_TEST_HOME_OVERRIDE_DATA";

        if std::env::var_os(CHILD_MARKER).is_some() {
            let project_root = PathBuf::from(std::env::var_os(PROJECT_ROOT).unwrap());
            let data_root = PathBuf::from(std::env::var_os(DATA_ROOT).unwrap());
            assert!(
                McpOwnershipStore::open(&project_root).is_err(),
                "an explicit override inside the home project must not be treated as default state"
            );
            assert!(!data_root.exists());
            return;
        }

        let temp = TempDir::new().unwrap();
        let project_root = temp.path().join("home-project");
        let data_root = project_root.join("tracked-data");
        fs::create_dir_all(&project_root).unwrap();
        // nosemgrep: rust.lang.security.current-exe.current-exe -- the test launches itself as a child to isolate environment variables.
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("mcp_ownership::tests::explicit_data_dir_override_inside_home_project_is_rejected")
            .arg("--nocapture")
            .env(CHILD_MARKER, "1")
            .env(PROJECT_ROOT, &project_root)
            .env(DATA_ROOT, &data_root)
            .env("AGENTSYNC_DATA_DIR", &data_root)
            .env("XDG_DATA_HOME", project_root.join(".local/share"))
            .env("HOME", &project_root)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "child failed:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn data_root_under_home_is_allowed_when_project_root_is_home() {
        let home = dirs::home_dir()
            .expect("the test environment must have a home directory")
            .canonicalize()
            .unwrap();
        let data_root = home.join(".local/share/agentsync-test-data");

        assert_eq!(
            canonical_data_root_with_home(&home, &data_root, Some(&home), true).unwrap(),
            data_root
        );
        assert!(canonical_data_root_with_home(&home, &data_root, Some(&home), false).is_err());
        assert!(
            !data_root.exists(),
            "resolving the default data root must not create it"
        );
    }

    #[test]
    fn data_root_with_non_directory_existing_ancestor_is_rejected() {
        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let file_ancestor = temp.path().join("data-file");
        fs::create_dir_all(&project).unwrap();
        fs::write(&file_ancestor, b"not a directory").unwrap();
        let data_root = file_ancestor.join("nested");

        assert!(McpOwnershipStore::open_at(&project, &data_root).is_err());
        assert_eq!(fs::read(&file_ancestor).unwrap(), b"not a directory");
    }

    #[test]
    fn second_lock_handle_is_blocked_until_guard_is_dropped() {
        use std::fs::OpenOptions;
        use std::fs::TryLockError;

        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        std::fs::create_dir_all(&project).unwrap();
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();
        let first_guard = store.lock().unwrap();
        let second_handle = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&store.lock_path)
            .unwrap();

        assert!(matches!(
            second_handle.try_lock(),
            Err(TryLockError::WouldBlock)
        ));
        drop(first_guard);
        assert!(second_handle.try_lock().is_ok());
    }

    #[test]
    fn destination_locks_are_shared_across_projects_and_independent_by_path() {
        use std::sync::mpsc;
        use std::thread;
        use std::time::Duration;

        let temp = TempDir::new().unwrap();
        let first_project = temp.path().join("first-project");
        let second_project = temp.path().join("second-project");
        let data_root = temp.path().join("local-data");
        fs::create_dir_all(&first_project).unwrap();
        fs::create_dir_all(&second_project).unwrap();
        let first_store = McpOwnershipStore::open_at(&first_project, &data_root).unwrap();
        let second_store = McpOwnershipStore::open_at(&second_project, &data_root).unwrap();
        let global_config = temp.path().join("claude-desktop-mcp.json");
        let global_alias = temp.path().join("unused").join("..");
        let global_alias = global_alias.join("claude-desktop-mcp.json");
        let other_config = temp.path().join("other-mcp.json");

        assert!(first_store.read_existing().unwrap().is_none());
        assert!(second_store.read_existing().unwrap().is_none());
        assert!(
            !data_root.exists(),
            "opening and reading missing stores must not create lock state"
        );

        let first_guard = first_store.lock_config_path(&global_config).unwrap();

        let (same_started_tx, same_started_rx) = mpsc::channel();
        let (same_acquired_tx, same_acquired_rx) = mpsc::channel();
        let same_store = second_store;
        let same_path = global_alias;
        let same_lock_thread = thread::spawn(move || {
            same_started_tx.send(()).unwrap();
            let _guard = same_store.lock_config_path(&same_path).unwrap();
            same_acquired_tx.send(()).unwrap();
        });
        same_started_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap();
        assert!(
            same_acquired_rx
                .recv_timeout(Duration::from_millis(100))
                .is_err()
        );

        let (other_started_tx, other_started_rx) = mpsc::channel();
        let (other_acquired_tx, other_acquired_rx) = mpsc::channel();
        let other_store = McpOwnershipStore::open_at(&first_project, &data_root).unwrap();
        let other_lock_thread = thread::spawn(move || {
            other_started_tx.send(()).unwrap();
            let _guard = other_store.lock_config_path(&other_config).unwrap();
            other_acquired_tx.send(()).unwrap();
        });
        other_started_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap();
        let other_path_was_independent = other_acquired_rx
            .recv_timeout(Duration::from_secs(1))
            .is_ok();

        drop(first_guard);
        same_lock_thread.join().unwrap();
        other_lock_thread.join().unwrap();

        assert!(
            other_path_was_independent,
            "different destination paths must use independent locks"
        );
        assert!(
            same_acquired_rx
                .recv_timeout(Duration::from_secs(1))
                .is_ok(),
            "the shared destination lock must become available after its guard drops"
        );
    }

    #[cfg(unix)]
    #[test]
    fn destination_lock_files_are_private_persistent_and_reject_symlinks() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let temp = TempDir::new().unwrap();
        let project = temp.path().join("project");
        let data_root = temp.path().join("local-data");
        let destination = temp.path().join("secret-mcp-config.json");
        fs::create_dir_all(&project).unwrap();
        let store = McpOwnershipStore::open_at(&project, &data_root).unwrap();

        let guard = store.lock_config_path(&destination).unwrap();
        let lock_dir = data_root.join("agentsync/mcp-config-locks");
        let lock_path = fs::read_dir(&lock_dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert!(
            !lock_path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .contains("secret")
        );
        assert!(fs::read(&lock_path).unwrap().is_empty());
        assert_eq!(
            fs::metadata(&lock_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&lock_path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        drop(guard);
        assert!(
            lock_path.exists(),
            "destination lock files must persist after unlock"
        );

        fs::remove_file(&lock_path).unwrap();
        let external_lock = temp.path().join("external.lock");
        fs::write(&external_lock, b"").unwrap();
        symlink(&external_lock, &lock_path).unwrap();
        assert!(store.lock_config_path(&destination).is_err());

        let second_data_root = temp.path().join("second-local-data");
        let second_project = temp.path().join("second-project");
        let external_lock_dir = temp.path().join("external-lock-dir");
        fs::create_dir_all(&second_project).unwrap();
        fs::create_dir_all(second_data_root.join("agentsync")).unwrap();
        fs::create_dir_all(&external_lock_dir).unwrap();
        symlink(
            &external_lock_dir,
            second_data_root.join("agentsync/mcp-config-locks"),
        )
        .unwrap();
        let second_store = McpOwnershipStore::open_at(&second_project, &second_data_root).unwrap();
        assert!(second_store.lock_config_path(&destination).is_err());
        assert_eq!(fs::read_dir(external_lock_dir).unwrap().count(), 0);
    }
}
