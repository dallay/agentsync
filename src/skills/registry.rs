use anyhow::{Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Serialize, Deserialize)]
pub struct Registry {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u32,
    pub last_updated: Option<String>,
    pub skills: Option<BTreeMap<String, SkillEntry>>,
}

/// Versioned metadata describing a curated skill. This is deliberately separate from the
/// installed `registry.json` contract above.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct RegistryDocument {
    pub schema_version: String,
    pub entries: BTreeMap<String, RegistryEntry>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct RegistryEntry {
    pub provider_skill_id: String,
    pub local_skill_id: String,
    pub source: SourcePin,
    pub manifest: ManifestExpectation,
    pub files: Vec<FileHash>,
    pub license: LicenseEvidence,
    pub validation: ValidationMetadata,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct SourcePin {
    pub repository: String,
    pub commit: String,
    pub subpath: String,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct FileHash {
    pub path: String,
    pub sha256: String,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct ManifestExpectation {
    pub name: String,
    pub version: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct LicenseEvidence {
    pub spdx: String,
    pub source: String,
    pub attribution_required: bool,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct ValidationMetadata {
    pub status: String,
    pub validator: String,
}

/// Load and validate a curated registry document from TOML.
pub fn load_curated_registry(path: &Path) -> Result<RegistryDocument> {
    let safe_path = validated_registry_path(path, false)?;
    let content = fs::read_to_string(&safe_path)
        .with_context(|| format!("failed to read curated registry: {}", path.display()))?;
    let registry: RegistryDocument = toml::from_str(&content)
        .with_context(|| format!("failed to parse curated registry: {}", path.display()))?;
    validate_curated_registry(&registry)
        .with_context(|| format!("invalid curated registry: {}", path.display()))?;
    Ok(registry)
}

/// Write a deterministic lockfile from a validated registry manifest.
pub fn sync_curated_registry(manifest_path: &Path, lock_path: &Path) -> Result<()> {
    let registry = load_curated_registry(manifest_path)?;
    let body = toml::to_string_pretty(&registry)
        .context("failed to serialize curated registry lockfile")?;
    let safe_lock_path = validated_registry_path(lock_path, true)?;
    let parent = safe_lock_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("lockfile path has no parent: {}", lock_path.display()))?;
    fs::create_dir_all(parent)
        .with_context(|| format!("failed to create lockfile directory: {}", parent.display()))?;
    let temporary = tempfile::NamedTempFile::new_in(parent).with_context(|| {
        format!(
            "failed to create temporary lockfile in {}",
            parent.display()
        )
    })?;
    fs::write(temporary.path(), body).with_context(|| {
        format!(
            "failed to write temporary lockfile: {}",
            temporary.path().display()
        )
    })?;
    temporary
        .persist(&safe_lock_path)
        .map_err(|error| error.error)
        .with_context(|| format!("failed to replace lockfile: {}", lock_path.display()))?;
    Ok(())
}

fn validated_registry_path(path: &Path, allow_missing: bool) -> Result<std::path::PathBuf> {
    anyhow::ensure!(
        !path.as_os_str().is_empty(),
        "registry path must not be empty"
    );
    anyhow::ensure!(
        path.components()
            .all(|component| !matches!(component, std::path::Component::ParentDir)),
        "registry path contains unsafe components: {}",
        path.display()
    );

    let parent = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .canonicalize()
        .with_context(|| format!("failed to resolve registry path parent: {}", path.display()))?;
    let safe_path = parent.join(path.file_name().unwrap());
    if !allow_missing {
        anyhow::ensure!(
            safe_path.is_file(),
            "registry path is not a regular file: {}",
            path.display()
        );
    }
    Ok(safe_path)
}

/// Validate the metadata needed to resolve a curated entry deterministically.
pub fn validate_curated_registry(registry: &RegistryDocument) -> Result<()> {
    anyhow::ensure!(
        registry.schema_version == "v1",
        "schema_version: unsupported value `{}` (expected v1)",
        registry.schema_version
    );
    anyhow::ensure!(!registry.entries.is_empty(), "entries: must not be empty");

    for (key, entry) in &registry.entries {
        anyhow::ensure!(!key.is_empty(), "entries: key must not be empty");
        anyhow::ensure!(
            key == &entry.local_skill_id,
            "entries.{key}.local_skill_id: must match entry key"
        );
        anyhow::ensure!(
            !entry.provider_skill_id.is_empty(),
            "entries.{key}.provider_skill_id: required"
        );
        validate_id(
            &format!("entries.{key}.local_skill_id"),
            &entry.local_skill_id,
        )?;
        validate_commit(
            &format!("entries.{key}.source.commit"),
            &entry.source.commit,
        )?;
        validate_safe_path(
            &format!("entries.{key}.source.subpath"),
            &entry.source.subpath,
        )?;
        anyhow::ensure!(
            !entry.source.repository.is_empty(),
            "entries.{key}.source.repository: required"
        );
        validate_id(
            &format!("entries.{key}.manifest.name"),
            &entry.manifest.name,
        )?;
        anyhow::ensure!(
            !entry.files.is_empty(),
            "entries.{key}.files: must not be empty"
        );
        let mut has_manifest = false;
        for (index, file) in entry.files.iter().enumerate() {
            let field = format!("entries.{key}.files[{index}]");
            validate_safe_path(&format!("{field}.path"), &file.path)?;
            anyhow::ensure!(
                is_hex(&file.sha256, 64),
                "{field}.sha256: expected 64 hexadecimal characters"
            );
            has_manifest |= file.path == "SKILL.md";
        }
        anyhow::ensure!(has_manifest, "entries.{key}.files: must declare SKILL.md");
        validate_spdx(&format!("entries.{key}.license.spdx"), &entry.license.spdx)?;
        anyhow::ensure!(
            !entry.license.source.is_empty(),
            "entries.{key}.license.source: required"
        );
        anyhow::ensure!(
            entry.validation.status == "approved",
            "entries.{key}.validation.status: must be approved"
        );
        anyhow::ensure!(
            !entry.validation.validator.is_empty(),
            "entries.{key}.validation.validator: required"
        );
    }
    Ok(())
}

fn validate_id(field: &str, value: &str) -> Result<()> {
    anyhow::ensure!(!value.is_empty(), "{field}: required");
    anyhow::ensure!(
        value
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'),
        "{field}: must use lowercase slug characters"
    );
    Ok(())
}

fn validate_commit(field: &str, value: &str) -> Result<()> {
    anyhow::ensure!(
        is_hex(value, 40),
        "{field}: expected full 40-character commit SHA"
    );
    Ok(())
}

fn validate_safe_path(field: &str, value: &str) -> Result<()> {
    anyhow::ensure!(!value.is_empty(), "{field}: required");
    anyhow::ensure!(
        !value.starts_with('/')
            && !value.starts_with('\\')
            && !value.contains(':')
            && value
                .split(['/', '\\'])
                .all(|part| !part.is_empty() && part != "." && part != ".."),
        "{field}: path must be relative and traversal-free"
    );
    Ok(())
}

fn validate_spdx(field: &str, value: &str) -> Result<()> {
    const APPROVED: &[&str] = &[
        "MIT",
        "Apache-2.0",
        "BSD-2-Clause",
        "BSD-3-Clause",
        "ISC",
        "MPL-2.0",
        "LGPL-2.1-only",
        "LGPL-3.0-only",
        "GPL-2.0-only",
        "GPL-3.0-only",
    ];
    anyhow::ensure!(!value.is_empty(), "{field}: required");
    for token in value.split_whitespace() {
        let token = token.trim_matches(['(', ')']);
        if matches!(token, "AND" | "OR") {
            continue;
        }
        anyhow::ensure!(
            APPROVED.contains(&token),
            "{field}: unapproved SPDX identifier or expression"
        );
    }
    Ok(())
}

fn is_hex(value: &str, length: usize) -> bool {
    value.len() == length && value.bytes().all(|c| c.is_ascii_hexdigit())
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct SkillEntry {
    pub name: Option<String>,
    pub version: Option<String>,
    pub description: Option<String>,
    pub provider: Option<String>,
    pub source: Option<String>,
    #[serde(rename = "installedAt")]
    pub installed_at: Option<String>,
    pub files: Option<Vec<String>>,
    #[serde(rename = "manifestHash")]
    pub manifest_hash: Option<String>,
    #[serde(default)]
    pub marketplace: Option<String>,
    #[serde(default)]
    pub plugin: Option<String>,
    #[serde(rename = "pluginRevision", default)]
    pub plugin_revision: Option<String>,
    #[serde(rename = "contentSha256", default)]
    pub content_sha256: Option<String>,
    /// All repository-owned plugin selections that currently deduplicate this skill.
    #[serde(rename = "pluginOwners", default)]
    pub plugin_owners: Option<Vec<PluginOwner>>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct PluginOwner {
    pub marketplace: String,
    pub plugin: String,
    pub revision: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledSkillState {
    pub installed: bool,
    pub version: Option<String>,
}

pub(crate) fn write_registry_atomic(path: &Path, body: &str) -> Result<()> {
    crate::skills::paths::validate_registry_file_path(path)?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .with_context(|| format!("failed to create registry dir: {}", parent.display()))?;
    crate::skills::paths::validate_registry_file_path(path)?;

    let temporary = tempfile::NamedTempFile::new_in(parent).with_context(|| {
        format!(
            "failed to create temporary registry file in {}",
            parent.display()
        )
    })?;
    fs::write(temporary.path(), body).with_context(|| {
        format!(
            "failed to write temporary registry file: {}",
            temporary.path().display()
        )
    })?;
    temporary
        .persist(path)
        .map_err(|error| error.error)
        .with_context(|| format!("failed to replace registry: {}", path.display()))?;
    Ok(())
}

pub fn write_registry(path: &Path) -> Result<()> {
    crate::skills::paths::validate_registry_file_path(path)?;
    let reg = Registry {
        schema_version: 1,
        last_updated: Some(Utc::now().to_rfc3339()),
        skills: Some(BTreeMap::new()),
    };
    let body = serde_json::to_string_pretty(&reg)?;
    write_registry_atomic(path, &body)
}

/// Read the registry from disk and deserialize it.
pub fn read_registry(path: &Path) -> Result<Registry> {
    crate::skills::paths::validate_registry_file_path(path)?;
    let content = fs::read_to_string(path)
        .with_context(|| format!("failed to read registry: {}", path.display()))?;
    let reg: Registry = serde_json::from_str(&content)
        .with_context(|| format!("failed to parse registry JSON: {}", path.display()))?;
    Ok(reg)
}

/// Update or insert a skill entry into the registry. If the registry file does not exist,
/// a new registry will be created.
pub fn update_registry_entry(path: &Path, skill_id: &str, entry: SkillEntry) -> Result<()> {
    update_registry_entries(path, [(skill_id.to_string(), entry)])
}

/// Update or insert multiple skill entries into the registry in a single read/write cycle.
/// If the registry file does not exist, a new registry will be created.
pub fn update_registry_entries(
    path: &Path,
    entries: impl IntoIterator<Item = (String, SkillEntry)>,
) -> Result<()> {
    let entries: Vec<(String, SkillEntry)> = entries.into_iter().collect();
    if entries.is_empty() {
        return Ok(());
    }

    for (skill_id, _) in &entries {
        anyhow::ensure!(
            !skill_id.is_empty()
                && skill_id
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'),
            "invalid skill id: {skill_id}"
        );
    }

    crate::skills::paths::validate_registry_file_path(path)?;

    let mut reg = if path.exists() {
        read_registry(path)?
    } else {
        Registry {
            schema_version: 1,
            last_updated: None,
            skills: Some(BTreeMap::new()),
        }
    };

    let skills = reg.skills.get_or_insert_with(BTreeMap::new);
    for (skill_id, entry) in entries {
        skills.insert(skill_id, entry);
    }
    reg.last_updated = Some(Utc::now().to_rfc3339());

    let body = serde_json::to_string_pretty(&reg)?;
    write_registry_atomic(path, &body)
}

pub fn read_installed_skill_states(path: &Path) -> Result<BTreeMap<String, InstalledSkillState>> {
    crate::skills::paths::validate_registry_file_path(path)?;
    if !path.exists() {
        return Ok(BTreeMap::new());
    }

    let registry = read_registry(path)?;
    let states = registry
        .skills
        .unwrap_or_default()
        .into_iter()
        .map(|(skill_id, entry)| {
            (
                skill_id,
                InstalledSkillState {
                    installed: true,
                    version: entry.version,
                },
            )
        })
        .collect();

    Ok(states)
}

#[cfg(test)]
mod symlink_tests {
    use super::*;
    use tempfile::TempDir;

    fn sample_entry() -> SkillEntry {
        SkillEntry {
            name: Some("probe-skill".to_string()),
            version: Some("1.0.0".to_string()),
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
            plugin_owners: None,
        }
    }

    #[cfg(unix)]
    #[test]
    fn registry_operations_reject_symlink_and_dangling_symlink() {
        use std::os::unix::fs::symlink;

        let workspace = TempDir::new().unwrap();
        let project = workspace.path().join("project");
        let target_root = project.join(".agents/skills");
        fs::create_dir_all(&target_root).unwrap();

        // 1. Symlink pointing to an existing outside file
        let outside_reg = workspace.path().join("outside-registry.json");
        fs::write(&outside_reg, "{\"sentinel\":true}").unwrap();
        let reg_link = target_root.join("registry.json");
        symlink(&outside_reg, &reg_link).unwrap();

        assert!(read_registry(&reg_link).is_err());
        assert!(write_registry(&reg_link).is_err());
        assert!(update_registry_entry(&reg_link, "probe-skill", sample_entry()).is_err());
        assert_eq!(
            fs::read_to_string(&outside_reg).unwrap(),
            "{\"sentinel\":true}"
        );

        // 2. Dangling symlink at registry.json
        fs::remove_file(&reg_link).unwrap();
        let missing_outside = workspace.path().join("missing-outside-registry.json");
        symlink(&missing_outside, &reg_link).unwrap();

        assert!(read_registry(&reg_link).is_err());
        assert!(write_registry(&reg_link).is_err());
        assert!(update_registry_entry(&reg_link, "probe-skill", sample_entry()).is_err());
        assert!(!missing_outside.exists());
    }
}
