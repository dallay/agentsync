use flate2::read::GzDecoder;
// futures_util::StreamExt is used locally where needed
use crate::skills::registry::{RegistryEntry, SkillEntry};
use anyhow::Error as AnyhowError;
use reqwest::header::LOCATION;
use reqwest::{Client, Error as ReqwestError, StatusCode};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use tar::Archive;
use tempfile::TempDir;
use thiserror::Error;
use tracing::debug;
use walkdir::WalkDir;
use zip::read::ZipArchive;
use zip::result::ZipError;

/// Maximum number of archive entries we will inspect or materialize.
///
/// This is deliberately independent from the compressed download limit: a tiny archive can
/// still contain millions of empty files and exhaust filesystem metadata/inodes.
const MAX_ARCHIVE_ENTRIES: usize = 10_000;
/// Maximum number of bytes materialized from a ZIP archive.
const MAX_ZIP_DECOMPRESSED_SIZE: u64 = 500 * 1024 * 1024;
/// Maximum number of files/entries fetched from a GitHub tree source.
const MAX_GITHUB_SOURCE_FILES: usize = 10_000;
/// Maximum total bytes fetched from a GitHub tree source.
const MAX_GITHUB_SOURCE_SIZE: u64 = 100 * 1024 * 1024;
/// Maximum number of concurrent HTTP requests for GitHub tree listings and file downloads.
const MAX_CONCURRENT_GITHUB_REQUESTS: usize = 8;

static GITHUB_HTTP_CLIENT: OnceLock<Client> = OnceLock::new();
static SHARED_RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

fn github_http_client() -> Result<&'static Client, SkillInstallError> {
    if let Some(client) = GITHUB_HTTP_CLIENT.get() {
        return Ok(client);
    }
    let client = Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .user_agent("agentsync-catalog-installer")
        .build()
        .map_err(SkillInstallError::Network)?;
    Ok(GITHUB_HTTP_CLIENT.get_or_init(|| client))
}

fn shared_tokio_runtime() -> Result<&'static tokio::runtime::Runtime, SkillInstallError> {
    if let Some(rt) = SHARED_RUNTIME.get() {
        return Ok(rt);
    }
    let rt = tokio::runtime::Runtime::new().map_err(SkillInstallError::Io)?;
    Ok(SHARED_RUNTIME.get_or_init(|| rt))
}

#[derive(Debug, Error)]
pub enum SkillInstallError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Network error: {0}")]
    Network(#[from] ReqwestError),
    #[error("Zip archive error: {0}")]
    ZipArchive(#[from] ZipError),
    // Tar errors map to Io variant
    #[error("Registry error: {0}")]
    Registry(#[from] AnyhowError),
    #[error("Path traversal attempt in archive: {0}")]
    PathTraversal(String),
    #[error("Validation failed: {0}")]
    Validation(String),
    #[error("Other error: {0}")]
    Other(String),
}

// Module-level helper to recursively copy directories
fn archive_path_is_unsafe(path: &str) -> bool {
    path.is_empty()
        || path.starts_with('/')
        || path.starts_with('\\')
        || path.contains(':')
        || path
            .trim_end_matches(['/', '\\'])
            .split(['/', '\\'])
            .any(|part| part.is_empty() || part == "." || part == "..")
}

fn copy_dir_recursively(
    src: &std::path::Path,
    dst: &std::path::Path,
) -> Result<(), SkillInstallError> {
    std::fs::create_dir_all(dst).map_err(SkillInstallError::Io)?;
    for entry in std::fs::read_dir(src).map_err(SkillInstallError::Io)? {
        let entry = entry.map_err(SkillInstallError::Io)?;
        let file_type = entry.file_type().map_err(SkillInstallError::Io)?;

        // SECURITY: Skip symbolic links to prevent following them outside the source directory.
        if file_type.is_symlink() {
            continue;
        }

        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursively(&src_path, &dst_path)?;
        } else {
            std::fs::copy(&src_path, &dst_path).map_err(SkillInstallError::Io)?;
        }
    }
    Ok(())
}

/// Synchronously fetch, extract, and copy a skill source (dir, archive, or URL) into the target directory and validate manifest.
pub fn install_from_dir(
    skill_id: &str,
    src_dir: &std::path::Path,
    target_root: &std::path::Path,
) -> Result<(), SkillInstallError> {
    let entry = install_from_dir_deferred_registry(skill_id, src_dir, target_root)?;
    let registry_path = target_root.join("registry.json");
    crate::skills::registry::update_registry_entry(&registry_path, skill_id, entry)
        .map_err(SkillInstallError::Registry)?;
    Ok(())
}

/// Stage, validate, and move a skill directory into `target_root` without updating `registry.json`.
/// Returns the [`SkillEntry`] so batch callers can persist all registry entries in a single write.
fn install_from_dir_deferred_registry(
    skill_id: &str,
    src_dir: &std::path::Path,
    target_root: &std::path::Path,
) -> Result<SkillEntry, SkillInstallError> {
    // SECURITY: Validate skill_id is a single safe component to prevent path traversal
    // if it were to escape the target_root via malicious input like "../escape".
    let mut components = Path::new(skill_id).components();
    match (components.next(), components.next()) {
        (Some(std::path::Component::Normal(_)), None) => {}
        _ => {
            return Err(SkillInstallError::Validation(format!(
                "invalid skill id: {}",
                skill_id
            )));
        }
    }

    validate_install_target_paths(target_root, skill_id)?;

    // Create a temporary directory for rollback if anything fails
    let temp_skill_dir = tempfile::TempDir::new().map_err(SkillInstallError::Io)?;
    let staging_dir = temp_skill_dir.path();

    copy_dir_recursively(src_dir, staging_dir)?;
    install_staged_without_registry(skill_id, staging_dir, target_root, src_dir)
}

fn validate_install_target_paths(
    target_root: &Path,
    skill_id: &str,
) -> Result<(), SkillInstallError> {
    let skill_dir = target_root.join(skill_id);
    let backup = target_root.join(format!("{}.backup", skill_id));
    let registry_path = target_root.join("registry.json");

    crate::skills::paths::validate_skill_target_path(target_root, &skill_dir)
        .map_err(|e| SkillInstallError::Validation(e.to_string()))?;
    crate::skills::paths::validate_skill_target_path(target_root, &backup)
        .map_err(|e| SkillInstallError::Validation(e.to_string()))?;
    crate::skills::paths::validate_skill_target_path(target_root, &registry_path)
        .map_err(|e| SkillInstallError::Validation(e.to_string()))?;

    Ok(())
}

fn install_staged(
    skill_id: &str,
    staging_dir: &Path,
    target_root: &Path,
    source: &Path,
) -> Result<(), SkillInstallError> {
    let entry = install_staged_without_registry(skill_id, staging_dir, target_root, source)?;
    let registry_path = target_root.join("registry.json");
    crate::skills::registry::update_registry_entry(&registry_path, skill_id, entry)
        .map_err(SkillInstallError::Registry)?;
    Ok(())
}

fn install_staged_without_registry(
    skill_id: &str,
    staging_dir: &Path,
    target_root: &Path,
    source: &Path,
) -> Result<SkillEntry, SkillInstallError> {
    validate_install_target_paths(target_root, skill_id)?;

    let skill_dir = target_root.join(skill_id);
    // Validate manifest
    let manifest_path = staging_dir.join("SKILL.md");
    let parsed = crate::skills::manifest::parse_skill_manifest(&manifest_path)?;

    // Re-validate immediately before destructive backup/install operations
    validate_install_target_paths(target_root, skill_id)?;

    // If validation passes, move to final location
    let mut backup_path: Option<PathBuf> = None;
    if skill_dir.exists() {
        let backup = target_root.join(format!("{}.backup", skill_id));
        if backup.exists() {
            std::fs::remove_dir_all(&backup).map_err(SkillInstallError::Io)?;
        }
        std::fs::rename(&skill_dir, &backup).map_err(SkillInstallError::Io)?;
        backup_path = Some(backup);
    }

    if let Err(e) = (|| {
        std::fs::create_dir_all(&skill_dir).map_err(SkillInstallError::Io)?;
        copy_dir_recursively(staging_dir, &skill_dir)
    })() {
        // Rollback: restore backup if it exists
        if let Some(backup) = backup_path {
            if skill_dir.exists() {
                let _ = std::fs::remove_dir_all(&skill_dir);
            }
            let _ = std::fs::rename(backup, &skill_dir);
        }
        return Err(e);
    }

    // Success: cleanup backup
    if let Some(backup) = backup_path {
        let _ = std::fs::remove_dir_all(backup);
    }

    Ok(SkillEntry {
        name: Some(parsed.name.clone()),
        description: parsed.description.clone(),
        version: parsed.version.clone(),
        provider: None,
        source: Some(source.to_string_lossy().into_owned()),
        installed_at: Some(chrono::Utc::now().to_rfc3339()),
        files: None,
        manifest_hash: None,
        marketplace: None,
        plugin: None,
        plugin_revision: None,
        content_sha256: None,
        plugin_owners: None,
    })
}

/// Validate curated metadata in staging before invoking the existing atomic installer.
pub fn install_from_dir_verified(
    skill_id: &str,
    src_dir: &Path,
    target_root: &Path,
    expected: &RegistryEntry,
) -> Result<(), SkillInstallError> {
    if expected.local_skill_id != skill_id {
        return Err(SkillInstallError::Validation(format!(
            "registry local_skill_id `{}` does not match requested skill `{skill_id}`",
            expected.local_skill_id
        )));
    }
    let staged = TempDir::new().map_err(SkillInstallError::Io)?;
    copy_dir_recursively(src_dir, staged.path())?;
    for file in &expected.files {
        let relative = Path::new(&file.path);
        if archive_path_is_unsafe(&file.path) {
            return Err(SkillInstallError::Validation(format!(
                "unsafe expected path: {}",
                file.path
            )));
        }
        let path = staged.path().join(relative);
        let bytes = std::fs::read(&path)
            .map_err(|e| SkillInstallError::Validation(format!("{}: {e}", file.path)))?;
        let actual = Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        if actual != file.sha256.to_ascii_lowercase() {
            return Err(SkillInstallError::Validation(format!(
                "{} sha256 mismatch: expected {}, got {}",
                file.path, file.sha256, actual
            )));
        }
    }
    let manifest = crate::skills::manifest::parse_skill_manifest(&staged.path().join("SKILL.md"))?;
    if manifest.name != expected.manifest.name
        || manifest.version != expected.manifest.version
        || manifest.description != expected.manifest.description
    {
        return Err(SkillInstallError::Validation(
            "manifest does not match curated registry metadata".into(),
        ));
    }
    if expected.license.spdx.is_empty()
        || expected.license.spdx == "LicenseRef-Unknown"
        || expected.validation.status != "approved"
    {
        return Err(SkillInstallError::Validation(
            "curated registry license or validation policy rejected entry".into(),
        ));
    }
    install_staged(skill_id, staged.path(), target_root, src_dir)
}

pub fn install_from_zip(
    skill_id: &str,
    reader: impl std::io::Read + std::io::Seek,
    target_root: &std::path::Path,
) -> Result<(), SkillInstallError> {
    let tmp = tempfile::TempDir::new().map_err(SkillInstallError::Io)?;
    let mut zip = ZipArchive::new(reader).map_err(SkillInstallError::ZipArchive)?;

    if zip.len() > MAX_ARCHIVE_ENTRIES {
        return Err(SkillInstallError::Other(format!(
            "archive contains too many entries: {} exceeds {MAX_ARCHIVE_ENTRIES}",
            zip.len()
        )));
    }
    let mut extracted_bytes = 0_u64;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(SkillInstallError::ZipArchive)?;
        let filename = file.name().map_err(SkillInstallError::ZipArchive)?;
        // SECURITY: Reject absolute paths, drive prefixes, and path traversal attempts.
        if archive_path_is_unsafe(filename.as_ref()) {
            return Err(SkillInstallError::PathTraversal(filename.into_owned()));
        }
        let outpath = tmp.path().join(&*filename);
        if file.is_dir() {
            std::fs::create_dir_all(&outpath).map_err(SkillInstallError::Io)?;
        } else {
            if let Some(parent) = outpath.parent() {
                std::fs::create_dir_all(parent).map_err(SkillInstallError::Io)?;
            }
            let mut out = std::fs::File::create(&outpath).map_err(SkillInstallError::Io)?;
            let remaining = MAX_ZIP_DECOMPRESSED_SIZE.saturating_sub(extracted_bytes);
            let written = copy_archive_entry(&mut file, &mut out, remaining)?;
            extracted_bytes = extracted_bytes.saturating_add(written);
        }
    }

    install_from_dir(skill_id, tmp.path(), target_root)
}

/// Synchronously fetch, extract, and copy a skill source (dir, archive, or URL) into the target directory and validate manifest.
pub fn blocking_fetch_and_install_skill(
    skill_id: &str,
    source: &str,
    target_root: &std::path::Path,
) -> Result<(), SkillInstallError> {
    let entry = blocking_fetch_and_install_skill_deferred_registry(skill_id, source, target_root)?;
    let registry_path = target_root.join("registry.json");
    crate::skills::registry::update_registry_entry(&registry_path, skill_id, entry)
        .map_err(SkillInstallError::Registry)?;
    Ok(())
}

/// Synchronously fetch, extract, and install a skill into `target_root` without updating
/// `registry.json`, returning the [`SkillEntry`] so batch installers can commit all entries once.
pub fn blocking_fetch_and_install_skill_deferred_registry(
    skill_id: &str,
    source: &str,
    target_root: &std::path::Path,
) -> Result<SkillEntry, SkillInstallError> {
    let source_path = Path::new(source);
    if source_path.is_dir() {
        let best_dir = find_best_skill_dir(source_path, skill_id);
        return install_from_dir_deferred_registry(skill_id, &best_dir, target_root);
    }

    let bearer_token = (source.starts_with("https://github.com/") && source.contains("/tree/"))
        .then(|| std::env::var("GITHUB_TOKEN").ok())
        .flatten();

    // Use existing Tokio runtime when available to avoid panics inside runtime;
    // otherwise reuse a shared process-wide runtime instead of creating one per skill.
    let tempdir = match tokio::runtime::Handle::try_current() {
        Ok(handle) => handle.block_on(fetch_and_unpack_to_tempdir_with_bearer(
            source,
            bearer_token.as_deref(),
        ))?,
        Err(_) => shared_tokio_runtime()?.block_on(fetch_and_unpack_to_tempdir_with_bearer(
            source,
            bearer_token.as_deref(),
        ))?,
    };

    let best_dir = find_best_skill_dir(tempdir.path(), skill_id);
    debug!(
        skill_id = %skill_id,
        temp_path = %tempdir.path().display(),
        best_dir = %best_dir.display(),
        "found best skill directory"
    );

    install_from_dir_deferred_registry(skill_id, &best_dir, target_root)
}

/// Find the best directory within a skill source to install.
///
/// It takes `temp_path` and `skill_id`, checks for `SKILL.md` at the root,
/// searches subdirectories for `SKILL.md`, prioritizes a manifest whose parent
/// directory name matches `skill_id`, returns the sole manifest directory if
/// only one is found, and falls back to returning `temp_path`.
fn find_best_skill_dir(temp_path: &Path, skill_id: &str) -> PathBuf {
    // 1. Check if SKILL.md is at the root
    if temp_path.join("SKILL.md").exists() {
        return temp_path.to_path_buf();
    }

    // 2. Search for SKILL.md in subdirectories
    let mut all_manifests = Vec::new();
    for entry in WalkDir::new(temp_path).into_iter().filter_map(|e| e.ok()) {
        if entry.file_name() == "SKILL.md" {
            let parent = entry.path().parent().unwrap().to_path_buf();
            // If the parent directory name matches the skill_id, we prioritize it
            if parent.file_name().and_then(|n| n.to_str()) == Some(skill_id) {
                return parent;
            }
            all_manifests.push(parent);
        }
    }

    // If there's only one manifest found, use its directory
    if all_manifests.len() == 1 {
        return all_manifests.remove(0);
    }

    // Fallback to original path
    temp_path.to_path_buf()
}

/// Result of fetching a skill source — either we already copied a directory,
/// or we have archive bytes to unpack.
#[derive(Debug)]
enum FetchedSource {
    DirectoryCopied,
    Archive(Vec<u8>),
}

pub async fn fetch_and_unpack_to_tempdir(url: &str) -> Result<TempDir, SkillInstallError> {
    fetch_and_unpack_to_tempdir_with_bearer(url, None).await
}

/// Fetch and unpack an archive while optionally authenticating the request with a bearer token.
///
/// The token is supplied by the caller and is never written to the temporary directory or
/// returned in an error message. This is used for private GitHub plugin sources.
pub async fn fetch_and_unpack_to_tempdir_with_bearer(
    url: &str,
    bearer_token: Option<&str>,
) -> Result<TempDir, SkillInstallError> {
    use std::io::Cursor;

    // Support subpaths via fragments, e.g. https://example.com/archive.zip#subpath
    let (url_base, subpath) = match url.find('#') {
        Some(pos) => (&url[..pos], Some(&url[pos + 1..])),
        None => (url, None),
    };

    let tmp = tempfile::TempDir::new().map_err(SkillInstallError::Io)?;

    if let Some(source) = parse_github_tree_source(url_base)? {
        if subpath.is_some() {
            return Err(SkillInstallError::Validation(
                "GitHub tree sources must not use an archive fragment".into(),
            ));
        }
        fetch_github_tree_source(&source, tmp.path(), bearer_token).await?;
        return Ok(tmp);
    }

    let (source, ext) = fetch_archive_data(url_base, tmp.path(), bearer_token).await?;

    let data = match source {
        FetchedSource::DirectoryCopied => return Ok(tmp),
        FetchedSource::Archive(bytes) => bytes,
    };

    let source_name = url_base.to_string();
    let is_tar_gz = source_name.ends_with(".tar.gz") || source_name.ends_with(".tgz");

    if ext == "zip" {
        let reader = Cursor::new(&data);
        unpack_zip(reader, tmp.path(), subpath)?;
    } else if is_tar_gz {
        let reader = Cursor::new(&data);
        unpack_tar_gz(reader, tmp.path(), subpath)?;
    } else {
        return Err(SkillInstallError::Other("unknown archive format".into()));
    }
    Ok(tmp)
}

#[derive(Debug, PartialEq, Eq)]
struct GitHubTreeSource {
    owner: String,
    repo: String,
    reference: String,
    path: String,
}

#[derive(Debug, Deserialize)]
struct GitHubContentEntry {
    path: String,
    #[serde(rename = "type")]
    entry_type: String,
    download_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GitHubTreeResponse {
    #[serde(default)]
    truncated: bool,
    #[serde(default)]
    tree: Vec<GitHubTreeEntry>,
}

#[derive(Debug, Deserialize)]
struct GitHubTreeEntry {
    path: String,
    #[serde(rename = "type")]
    entry_type: String,
    #[serde(default)]
    mode: Option<String>,
}

#[derive(Debug, Clone)]
struct GitHubEndpoints {
    api_base: url::Url,
    raw_base: url::Url,
}

impl GitHubEndpoints {
    fn production() -> Result<Self, SkillInstallError> {
        let api_base = url::Url::parse("https://api.github.com")
            .map_err(|error| SkillInstallError::Other(error.to_string()))?;
        let raw_base = url::Url::parse("https://raw.githubusercontent.com")
            .map_err(|error| SkillInstallError::Other(error.to_string()))?;
        Ok(Self { api_base, raw_base })
    }

    fn validate_raw_url(&self, raw_url: &url::Url) -> Result<(), SkillInstallError> {
        if raw_url.scheme() != self.raw_base.scheme()
            || raw_url.host_str() != self.raw_base.host_str()
            || raw_url.port() != self.raw_base.port()
        {
            return Err(SkillInstallError::Validation(
                "GitHub file download URL has an untrusted host".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug)]
struct PlannedGitHubDownload {
    raw_url: url::Url,
    relative_path: String,
}

fn parse_github_tree_source(url: &str) -> Result<Option<GitHubTreeSource>, SkillInstallError> {
    let Ok(parsed) = url::Url::parse(url) else {
        return Ok(None);
    };
    if parsed.scheme() != "https" || parsed.host_str() != Some("github.com") {
        return Ok(None);
    }

    let segments = parsed
        .path_segments()
        .map(|segments| segments.collect::<Vec<_>>())
        .unwrap_or_default();
    if segments.len() < 5 || segments[2] != "tree" {
        return Ok(None);
    }

    let decode = |segment: &str| {
        urlencoding::decode(segment)
            .map(|value| value.into_owned())
            .map_err(|_| {
                SkillInstallError::Validation("GitHub tree source contains invalid UTF-8".into())
            })
    };
    let owner = decode(segments[0])?;
    let repo = decode(segments[1])?;
    let reference = decode(segments[3])?;
    let unsafe_component = |segment: &str| {
        archive_path_is_unsafe(segment)
            || segment.contains(['/', '\\'])
            || segment.chars().any(char::is_control)
    };
    if unsafe_component(&owner)
        || unsafe_component(&repo)
        || archive_path_is_unsafe(&reference)
        || reference.ends_with('/')
        || reference.contains('\\')
        || reference.chars().any(char::is_control)
    {
        return Err(SkillInstallError::Validation(
            "GitHub tree source has an invalid owner, repository, or reference".into(),
        ));
    }

    let path_segments = &segments[4..];
    let end = path_segments
        .iter()
        .rposition(|segment| !segment.is_empty())
        .map_or(0, |index| index + 1);
    let path_segments = path_segments[..end]
        .iter()
        .map(|segment| decode(segment))
        .collect::<Result<Vec<_>, _>>()?;
    if path_segments.is_empty()
        || path_segments
            .iter()
            .any(|segment| unsafe_component(segment))
    {
        return Err(SkillInstallError::Validation(
            "GitHub tree source contains an unsafe path".into(),
        ));
    }

    Ok(Some(GitHubTreeSource {
        owner,
        repo,
        reference,
        path: path_segments.join("/"),
    }))
}

async fn fetch_github_tree_source(
    source: &GitHubTreeSource,
    destination: &Path,
    bearer_token: Option<&str>,
) -> Result<(), SkillInstallError> {
    let endpoints = GitHubEndpoints::production()?;
    fetch_github_tree_source_with_endpoints(
        source,
        destination,
        bearer_token,
        &endpoints,
        MAX_GITHUB_SOURCE_FILES,
        MAX_GITHUB_SOURCE_SIZE,
    )
    .await
}

async fn fetch_github_tree_source_with_endpoints(
    source: &GitHubTreeSource,
    destination: &Path,
    bearer_token: Option<&str>,
    endpoints: &GitHubEndpoints,
    max_source_files: usize,
    max_source_size: u64,
) -> Result<(), SkillInstallError> {
    let client = github_http_client()?;
    let token = bearer_token.filter(|token| !token.is_empty());
    let path_prefix = format!("{}/", source.path);

    let downloads = match try_discover_github_git_tree(
        client,
        source,
        &path_prefix,
        token,
        endpoints,
        max_source_files,
    )
    .await?
    {
        Some(downloads) => downloads,
        None => {
            discover_github_contents_bfs(
                client,
                source,
                &path_prefix,
                token,
                endpoints,
                max_source_files,
            )
            .await?
        }
    };

    download_github_files(client, downloads, destination, token, max_source_size).await
}

async fn try_discover_github_git_tree(
    client: &Client,
    source: &GitHubTreeSource,
    path_prefix: &str,
    bearer_token: Option<&str>,
    endpoints: &GitHubEndpoints,
    max_source_files: usize,
) -> Result<Option<Vec<PlannedGitHubDownload>>, SkillInstallError> {
    // Git Trees API does not accept unencoded slashes in the ref segment cleanly across all
    // branch/tag formats; fall back to bounded-concurrent Contents API BFS for such refs.
    if source.reference.contains('/') {
        return Ok(None);
    }

    let mut trees_url = endpoints.api_base.clone();
    {
        let mut segments = trees_url
            .path_segments_mut()
            .map_err(|_| SkillInstallError::Other("invalid GitHub API URL".into()))?;
        segments.extend([
            "repos",
            &source.owner,
            &source.repo,
            "git",
            "trees",
            &source.reference,
        ]);
    }
    trees_url.query_pairs_mut().append_pair("recursive", "1");

    let mut request = client
        .get(trees_url)
        .header("Accept", "application/vnd.github+json");
    if let Some(token) = bearer_token {
        request = request.bearer_auth(token);
    }

    let response = request.send().await.map_err(SkillInstallError::Network)?;
    if matches!(
        response.status(),
        StatusCode::NOT_FOUND | StatusCode::UNPROCESSABLE_ENTITY
    ) {
        return Ok(None);
    }
    let tree_response = response
        .error_for_status()
        .map_err(SkillInstallError::Network)?
        .json::<GitHubTreeResponse>()
        .await
        .map_err(SkillInstallError::Network)?;

    if tree_response.truncated {
        return Ok(None);
    }

    let mut entry_count = 0_usize;
    let mut downloads = Vec::new();
    for entry in tree_response.tree {
        if !entry.path.starts_with(path_prefix) {
            continue;
        }
        entry_count += 1;
        if entry_count > max_source_files {
            return Err(SkillInstallError::Other(format!(
                "GitHub skill source contains too many entries: exceeds {max_source_files}"
            )));
        }
        if archive_path_is_unsafe(&entry.path) {
            return Err(SkillInstallError::PathTraversal(entry.path));
        }
        if entry.entry_type != "blob" || entry.mode.as_deref() == Some("120000") {
            continue;
        }

        let relative_path = entry
            .path
            .strip_prefix(path_prefix)
            .ok_or_else(|| SkillInstallError::PathTraversal(entry.path.clone()))?
            .to_string();

        let mut raw_url = endpoints.raw_base.clone();
        {
            let mut segments = raw_url
                .path_segments_mut()
                .map_err(|_| SkillInstallError::Other("invalid GitHub raw URL".into()))?;
            segments.extend([&source.owner, &source.repo, &source.reference]);
            for segment in entry.path.split('/') {
                segments.push(segment);
            }
        }
        endpoints.validate_raw_url(&raw_url)?;

        downloads.push(PlannedGitHubDownload {
            raw_url,
            relative_path,
        });
    }

    if entry_count == 0 {
        return Ok(None);
    }

    Ok(Some(downloads))
}

async fn discover_github_contents_bfs(
    client: &Client,
    source: &GitHubTreeSource,
    path_prefix: &str,
    bearer_token: Option<&str>,
    endpoints: &GitHubEndpoints,
    max_source_files: usize,
) -> Result<Vec<PlannedGitHubDownload>, SkillInstallError> {
    use futures_util::stream::{self, StreamExt as _, TryStreamExt as _};

    let mut frontier = vec![source.path.clone()];
    let mut visited = HashSet::new();
    let mut entry_count = 0_usize;
    let mut downloads = Vec::new();

    while !frontier.is_empty() {
        let batch: Vec<String> = frontier
            .drain(..)
            .filter(|dir| visited.insert(dir.clone()))
            .collect();
        if batch.is_empty() {
            break;
        }

        let listings = stream::iter(batch)
            .map(|directory| async move {
                let mut api_url = endpoints.api_base.clone();
                {
                    let mut segments = api_url
                        .path_segments_mut()
                        .map_err(|_| SkillInstallError::Other("invalid GitHub API URL".into()))?;
                    segments.extend(["repos", &source.owner, &source.repo, "contents"]);
                    for segment in directory.split('/') {
                        segments.push(segment);
                    }
                }
                api_url
                    .query_pairs_mut()
                    .append_pair("ref", &source.reference);

                let mut request = client
                    .get(api_url)
                    .header("Accept", "application/vnd.github+json");
                if let Some(token) = bearer_token {
                    request = request.bearer_auth(token);
                }
                let entries = request
                    .send()
                    .await
                    .map_err(SkillInstallError::Network)?
                    .error_for_status()
                    .map_err(SkillInstallError::Network)?
                    .json::<Vec<GitHubContentEntry>>()
                    .await
                    .map_err(SkillInstallError::Network)?;

                // The Contents API caps each directory listing and does not paginate it.
                if entries.len() >= 1_000 {
                    return Err(SkillInstallError::Other(format!(
                        "GitHub directory {directory} reached the Contents API limit; use an archive source instead"
                    )));
                }
                Ok::<Vec<GitHubContentEntry>, SkillInstallError>(entries)
            })
            .buffer_unordered(MAX_CONCURRENT_GITHUB_REQUESTS)
            .try_collect::<Vec<_>>()
            .await?;

        for entries in listings {
            for entry in entries {
                entry_count += 1;
                if entry_count > max_source_files {
                    return Err(SkillInstallError::Other(format!(
                        "GitHub skill source contains too many entries: exceeds {max_source_files}"
                    )));
                }
                if !entry.path.starts_with(path_prefix) || archive_path_is_unsafe(&entry.path) {
                    return Err(SkillInstallError::PathTraversal(entry.path));
                }
                if entry.entry_type == "dir" {
                    frontier.push(entry.path);
                    continue;
                }
                if entry.entry_type != "file" {
                    continue;
                }

                let download_url = entry.download_url.ok_or_else(|| {
                    SkillInstallError::Other("GitHub file entry has no download URL".into())
                })?;
                let raw_url = url::Url::parse(&download_url)
                    .map_err(|error| SkillInstallError::Other(error.to_string()))?;
                endpoints.validate_raw_url(&raw_url)?;

                let relative_path = entry
                    .path
                    .strip_prefix(path_prefix)
                    .ok_or_else(|| SkillInstallError::PathTraversal(entry.path.clone()))?
                    .to_string();

                downloads.push(PlannedGitHubDownload {
                    raw_url,
                    relative_path,
                });
            }
        }
    }

    Ok(downloads)
}

async fn download_github_files(
    client: &Client,
    downloads: Vec<PlannedGitHubDownload>,
    destination: &Path,
    bearer_token: Option<&str>,
    max_source_size: u64,
) -> Result<(), SkillInstallError> {
    use futures_util::stream::{self, StreamExt as _, TryStreamExt as _};
    use tokio::io::AsyncWriteExt;

    let mut parents = BTreeSet::new();
    for item in &downloads {
        let output_path = destination.join(&item.relative_path);
        if let Some(parent) = output_path.parent() {
            parents.insert(parent.to_path_buf());
        }
    }
    for parent in parents {
        tokio::fs::create_dir_all(&parent)
            .await
            .map_err(|error| output_error("create parent directory for", &parent, error))?;
    }

    let total_bytes = AtomicU64::new(0);
    let total_bytes_ref = &total_bytes;

    stream::iter(downloads)
        .map(|item| async move {
            let mut raw_request = client.get(item.raw_url);
            if let Some(token) = bearer_token {
                raw_request = raw_request.bearer_auth(token);
            }
            let response = raw_request
                .send()
                .await
                .map_err(SkillInstallError::Network)?
                .error_for_status()
                .map_err(SkillInstallError::Network)?;

            if let Some(length) = response.content_length()
                && total_bytes_ref
                    .load(Ordering::Acquire)
                    .saturating_add(length)
                    > max_source_size
            {
                return Err(SkillInstallError::Other(format!(
                    "GitHub skill source is too large: exceeds {max_source_size} byte limit"
                )));
            }

            let output_path = destination.join(&item.relative_path);
            let mut output = tokio::fs::File::create(&output_path)
                .await
                .map_err(|error| output_error("create", &output_path, error))?;
            let mut stream = response.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(SkillInstallError::Network)?;
                let chunk_len = chunk.len() as u64;
                let prev = total_bytes_ref.fetch_add(chunk_len, Ordering::AcqRel);
                if prev.saturating_add(chunk_len) > max_source_size {
                    return Err(SkillInstallError::Other(format!(
                        "GitHub skill source is too large: exceeds {max_source_size} byte limit"
                    )));
                }
                output
                    .write_all(&chunk)
                    .await
                    .map_err(|error| output_error("write to", &output_path, error))?;
            }
            output
                .flush()
                .await
                .map_err(|error| output_error("flush", &output_path, error))?;
            Ok::<(), SkillInstallError>(())
        })
        .buffer_unordered(MAX_CONCURRENT_GITHUB_REQUESTS)
        .try_collect::<Vec<()>>()
        .await?;

    Ok(())
}

fn output_error(operation: &str, path: &Path, error: std::io::Error) -> SkillInstallError {
    let kind = error.kind();
    let cause =
        AnyhowError::new(error).context(format!("failed to {operation} {}", path.display()));
    SkillInstallError::Io(std::io::Error::new(kind, cause.into_boxed_dyn_error()))
}

async fn fetch_archive_data(
    url_base: &str,
    tmp_path: &std::path::Path,
    bearer_token: Option<&str>,
) -> Result<(FetchedSource, String), SkillInstallError> {
    let is_file = url_base.starts_with("file://");
    let is_local = url_base.starts_with('/') || url_base.chars().nth(1) == Some(':');

    if is_file || is_local {
        fetch_local_data(url_base, is_file, tmp_path)
    } else {
        fetch_remote_data(url_base, tmp_path, bearer_token).await
    }
}

fn fetch_local_data(
    url_base: &str,
    is_file: bool,
    tmp_path: &std::path::Path,
) -> Result<(FetchedSource, String), SkillInstallError> {
    let path_str = if is_file {
        url_base.strip_prefix("file://").unwrap_or("")
    } else {
        url_base
    };
    if path_str.is_empty() {
        return Err(SkillInstallError::Validation("empty file:// path".into()));
    }
    let path = Path::new(path_str);

    // SECURITY: Prevent information disclosure by validating that file:// URL paths resolve within the project root.
    if is_file {
        let project_root = std::env::current_dir()
            .ok()
            .and_then(|cwd| crate::config::Config::find_config(&cwd).ok())
            .map(|config_path| crate::config::Config::project_root(&config_path))
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

        let canonical_root = project_root.canonicalize().map_err(|e| {
            SkillInstallError::Other(format!("Failed to canonicalize project root: {}", e))
        })?;

        let absolute_path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            canonical_root.join(path)
        };

        let canonical_path = absolute_path.canonicalize().map_err(|_| {
            SkillInstallError::Validation(format!(
                "file:// URL path does not exist or is invalid: {}",
                path.display()
            ))
        })?;

        if !canonical_path.starts_with(&canonical_root) {
            return Err(SkillInstallError::Validation(format!(
                "file:// URL path resolves outside project root: {}",
                url_base
            )));
        }
    }

    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if path.is_dir() {
        copy_dir_recursively(path, tmp_path)?;
        return Ok((FetchedSource::DirectoryCopied, String::new()));
    }
    let data = std::fs::read(path).map_err(SkillInstallError::Io)?;
    Ok((FetchedSource::Archive(data), ext))
}

async fn fetch_remote_data(
    url_base: &str,
    tmp_path: &std::path::Path,
    bearer_token: Option<&str>,
) -> Result<(FetchedSource, String), SkillInstallError> {
    // SECURITY: Extension from URL path only (query/fragment stripped).
    // Previous `rsplit('.')` on the raw URL turned `archive.zip?token=x`
    // into ext `zip?token=x` → spurious "unknown archive format".
    let ext = archive_ext_from_url(url_base);

    let client = if bearer_token.filter(|token| !token.is_empty()).is_some() {
        Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(SkillInstallError::Network)?
    } else {
        Client::new()
    };
    let resp = fetch_remote_response(&client, url_base, bearer_token)
        .await?
        .error_for_status()
        .map_err(SkillInstallError::Network)?;

    let data = download_archive(resp, tmp_path).await?;
    Ok((FetchedSource::Archive(data), ext))
}

/// Unpack a marketplace ZIP response using the normal installation limits.
pub(crate) async fn unpack_marketplace_zip_response(
    resp: reqwest::Response,
) -> Result<TempDir, SkillInstallError> {
    let tmp = TempDir::new().map_err(SkillInstallError::Io)?;
    let data = download_archive(resp, tmp.path()).await?;
    unpack_zip_with_policy(std::io::Cursor::new(data), tmp.path(), None, true)?;
    Ok(tmp)
}

async fn download_archive(
    resp: reqwest::Response,
    tmp_path: &std::path::Path,
) -> Result<Vec<u8>, SkillInstallError> {
    const MAX_DOWNLOAD_SIZE: u64 = 100 * 1024 * 1024; // 100 MB

    // Check Content-Length header if available
    if let Some(content_length) = resp.content_length()
        && content_length > MAX_DOWNLOAD_SIZE
    {
        return Err(SkillInstallError::Other(format!(
            "download too large: {content_length} bytes exceeds {MAX_DOWNLOAD_SIZE} byte limit"
        )));
    }

    let download_path = tmp_path.join("download.tmp");
    let mut tmpfile = tokio::fs::File::create(&download_path)
        .await
        .map_err(SkillInstallError::Io)?;
    let mut stream = resp.bytes_stream();
    let mut total_bytes: u64 = 0;
    use futures_util::StreamExt as _;
    use tokio::io::AsyncWriteExt;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(SkillInstallError::Network)?;
        total_bytes += chunk.len() as u64;
        if total_bytes > MAX_DOWNLOAD_SIZE {
            let _ = tokio::fs::remove_file(&download_path).await;
            return Err(SkillInstallError::Other(format!(
                "download too large: exceeded {MAX_DOWNLOAD_SIZE} byte limit while streaming"
            )));
        }
        tmpfile
            .write_all(&chunk)
            .await
            .map_err(SkillInstallError::Io)?;
    }
    tmpfile.flush().await.map_err(SkillInstallError::Io)?;

    let data = tokio::fs::read(&download_path)
        .await
        .map_err(SkillInstallError::Io)?;
    let _ = tokio::fs::remove_file(&download_path).await;
    Ok(data)
}

async fn fetch_remote_response(
    client: &Client,
    url: &str,
    bearer_token: Option<&str>,
) -> Result<reqwest::Response, SkillInstallError> {
    let authenticated = bearer_token.filter(|token| !token.is_empty());
    let mut current = url::Url::parse(url)
        .map_err(|error| SkillInstallError::Other(format!("invalid archive URL: {error}")))?;
    for _ in 0..=5 {
        if authenticated.is_some() && current.scheme() != "https" {
            return Err(SkillInstallError::Validation(
                "archive URL must use HTTPS".into(),
            ));
        }
        if authenticated.is_some() && !is_trusted_github_archive_url(&current) {
            return Err(SkillInstallError::Validation(
                "authenticated GitHub archive URL is untrusted".into(),
            ));
        }
        let mut request = client.get(current.clone());
        if let Some(token) = authenticated {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.map_err(SkillInstallError::Network)?;
        if !response.status().is_redirection() {
            return Ok(response);
        }
        let location = response
            .headers()
            .get(LOCATION)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| {
                SkillInstallError::Other("redirect response had no valid location".into())
            })?;
        let next = current.join(location).map_err(|error| {
            SkillInstallError::Other(format!("invalid archive redirect: {error}"))
        })?;
        if authenticated.is_some() && next.scheme() != "https" {
            return Err(SkillInstallError::Validation(
                "archive redirect URL must use HTTPS".into(),
            ));
        }
        if authenticated.is_some() && !is_trusted_github_archive_url(&next) {
            return Err(SkillInstallError::Validation(
                "authenticated GitHub archive redirected to an untrusted host".into(),
            ));
        }
        current = next;
    }
    Err(SkillInstallError::Other(
        "too many redirects while fetching archive".into(),
    ))
}

fn is_trusted_github_archive_url(url: &url::Url) -> bool {
    url.scheme() == "https" && matches!(url.host_str(), Some("github.com" | "codeload.github.com"))
}

/// Extract the archive extension from a URL or path, ignoring query strings
/// and fragments (e.g. `archive.zip?token=abc` → `zip`).
/// Falls back to plain `rsplit('.')` when the input is not a valid URL
/// (e.g. bare filesystem paths used in tests).
fn archive_ext_from_url(url_base: &str) -> String {
    // Strip fragment (`#subpath`) first — callers split it before, but be safe.
    let without_fragment = url_base.split('#').next().unwrap_or(url_base);
    // If it parses as URL, use only the path so `?query` never pollutes ext.
    if let Ok(parsed) = url::Url::parse(without_fragment)
        && let Some(path) = parsed.path().rsplit('/').next()
        && let Some(ext) = path.rsplit('.').next()
    {
        // No dot in last segment → no extension.
        if ext.len() != path.len() {
            return ext.to_ascii_lowercase();
        }
        return String::new();
    }
    // Fallback for bare paths: strip query manually then take ext.
    let without_query = without_fragment
        .split('?')
        .next()
        .unwrap_or(without_fragment);
    without_query
        .rsplit('/')
        .next()
        .and_then(|last| last.rsplit('.').next())
        .filter(|ext| ext.len() != without_query.rsplit('/').next().unwrap_or("").len())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn copy_archive_entry(
    reader: &mut impl std::io::Read,
    writer: &mut impl std::io::Write,
    limit: u64,
) -> Result<u64, SkillInstallError> {
    let mut limited = reader.take(limit.saturating_add(1));
    let written = std::io::copy(&mut limited, writer).map_err(SkillInstallError::Io)?;
    if written > limit {
        return Err(SkillInstallError::Other(format!(
            "decompressed archive too large: exceeds {limit} byte limit"
        )));
    }
    Ok(written)
}

fn unpack_zip(
    reader: impl std::io::Read + std::io::Seek,
    dest: &std::path::Path,
    subpath: Option<&str>,
) -> Result<(), SkillInstallError> {
    unpack_zip_with_policy(reader, dest, subpath, false)
}

fn unpack_zip_with_policy(
    reader: impl std::io::Read + std::io::Seek,
    dest: &std::path::Path,
    subpath: Option<&str>,
    reject_symlinked_manifests: bool,
) -> Result<(), SkillInstallError> {
    let mut zip = ZipArchive::new(reader).map_err(SkillInstallError::ZipArchive)?;

    if zip.len() > MAX_ARCHIVE_ENTRIES {
        return Err(SkillInstallError::Other(format!(
            "archive contains too many entries: {} exceeds {MAX_ARCHIVE_ENTRIES}",
            zip.len()
        )));
    }

    let common_root = zip_common_root(&mut zip)?;
    let mut extracted_bytes = 0_u64;

    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(SkillInstallError::ZipArchive)?;
        let full_name = file
            .name()
            .map_err(SkillInstallError::ZipArchive)?
            .into_owned();

        if archive_path_is_unsafe(&full_name) {
            return Err(SkillInstallError::PathTraversal(full_name));
        }

        let Some(final_rel_path) = zip_entry_rel_path(&full_name, common_root.as_deref(), subpath)
        else {
            continue;
        };

        if final_rel_path.is_empty() {
            continue;
        }

        let outpath = dest.join(final_rel_path);
        if reject_symlinked_manifests
            && file.is_symlink()
            && outpath
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    let name = if cfg!(windows) {
                        name.trim_end_matches([' ', '.'])
                    } else {
                        name
                    };
                    name.eq_ignore_ascii_case("SKILL.md")
                })
        {
            return Err(SkillInstallError::Other(
                "marketplace archive contains a symlinked SKILL.md manifest".into(),
            ));
        }
        if file.is_dir() {
            std::fs::create_dir_all(&outpath).map_err(SkillInstallError::Io)?;
        } else {
            if let Some(parent) = outpath.parent() {
                std::fs::create_dir_all(parent).map_err(SkillInstallError::Io)?;
            }
            let mut out = std::fs::File::create(&outpath).map_err(SkillInstallError::Io)?;
            let remaining = MAX_ZIP_DECOMPRESSED_SIZE.saturating_sub(extracted_bytes);
            let written = copy_archive_entry(&mut file, &mut out, remaining)?;
            extracted_bytes = extracted_bytes.saturating_add(written);
        }
    }
    Ok(())
}

fn zip_common_root(
    zip: &mut ZipArchive<impl std::io::Read + std::io::Seek>,
) -> Result<Option<String>, SkillInstallError> {
    if zip.is_empty() {
        return Ok(None);
    }
    let first_name = zip
        .by_index(0)
        .map_err(SkillInstallError::ZipArchive)?
        .name()
        .map_err(SkillInstallError::ZipArchive)?
        .into_owned();
    let root = first_name.split('/').next().unwrap_or("");
    // zip v9: file_names() is fallible (invalid names -> ZipError).
    // Collect once, propagate error instead of panicking or skipping.
    let names: Vec<std::borrow::Cow<'_, str>> = zip
        .file_names()
        .collect::<Result<Vec<_>, _>>()
        .map_err(SkillInstallError::ZipArchive)?;
    // Performance optimization: Avoid allocating a new formatted String (`format!("{root}/")`)
    // for every entry in the archive. Instead, check if the name starts with `root` followed by `/`
    // using zero heap allocations.
    let is_prefixed = |n: &str| n.strip_prefix(root).is_some_and(|r| r.starts_with('/'));
    if !root.is_empty()
        && names.iter().all(|n| n == root || is_prefixed(n))
        && names.iter().any(|n| is_prefixed(n))
    {
        Ok(Some(root.to_string()))
    } else {
        Ok(None)
    }
}

fn zip_entry_rel_path<'a>(
    full_name: &'a str,
    common_root: Option<&str>,
    subpath: Option<&str>,
) -> Option<&'a str> {
    let rel_path = if let Some(root) = common_root {
        // Strip root only at a component boundary: "root/" prefix or exact match.
        // Performance optimization: Use zero-allocation prefix slicing rather than
        // allocating formatted strings (`format!("{root}/")`) per entry.
        if let Some(rest) = full_name
            .strip_prefix(root)
            .and_then(|r| r.strip_prefix('/'))
        {
            rest
        } else if full_name == root {
            ""
        } else {
            full_name
        }
    } else {
        full_name
    };

    if let Some(sub) = subpath {
        // Normalize trailing slash: "src/" → "src"
        let sub = sub.trim_end_matches('/');
        // Strip subpath only at a component boundary.
        // Performance optimization: Zero-allocation prefix slicing.
        if let Some(rest) = rel_path.strip_prefix(sub).and_then(|r| r.strip_prefix('/')) {
            Some(rest)
        } else if rel_path == sub {
            Some("")
        } else {
            None
        }
    } else {
        Some(rel_path)
    }
}

fn check_archive_entry_count(count: usize) -> Result<(), SkillInstallError> {
    if count > MAX_ARCHIVE_ENTRIES {
        return Err(SkillInstallError::Other(format!(
            "archive contains too many entries: {count} exceeds {MAX_ARCHIVE_ENTRIES}"
        )));
    }
    Ok(())
}

fn unpack_tar_gz(
    reader: impl std::io::Read,
    dest: &std::path::Path,
    subpath: Option<&str>,
) -> Result<(), SkillInstallError> {
    // Limit decompressed size to prevent zip bombs
    const MAX_DECOMPRESSED_SIZE: u64 = 500 * 1024 * 1024; // 500 MB

    let mut decompressed = Vec::new();
    let gz = GzDecoder::new(reader);
    let mut limited = std::io::Read::take(gz, MAX_DECOMPRESSED_SIZE + 1);
    std::io::Read::read_to_end(&mut limited, &mut decompressed).map_err(SkillInstallError::Io)?;

    if decompressed.len() as u64 > MAX_DECOMPRESSED_SIZE {
        return Err(SkillInstallError::Other(format!(
            "decompressed archive too large: exceeds {MAX_DECOMPRESSED_SIZE} byte limit"
        )));
    }

    // First pass: determine common root
    let common_root = {
        let mut archive = Archive::new(std::io::Cursor::new(&decompressed));
        tar_common_root_from_archive(&mut archive)?
    };

    // Second pass: extract entries
    let mut archive = Archive::new(std::io::Cursor::new(&decompressed));
    let mut entry_count = 0usize;
    for entry in archive.entries().map_err(SkillInstallError::Io)? {
        entry_count += 1;
        check_archive_entry_count(entry_count)?;
        let mut entry = entry.map_err(SkillInstallError::Io)?;

        let entry_type = entry.header().entry_type();
        if !entry_type.is_file() && !entry_type.is_dir() {
            continue;
        }

        let full_path = entry.path().map_err(SkillInstallError::Io)?;
        let full_path_string = full_path.to_string_lossy();

        if archive_path_is_unsafe(&full_path_string) {
            return Err(SkillInstallError::PathTraversal(
                full_path_string.into_owned(),
            ));
        }

        let Some(final_rel_path) = tar_entry_rel_path(&full_path, common_root.as_deref(), subpath)
        else {
            continue;
        };

        if final_rel_path.as_os_str().is_empty() {
            continue;
        }

        let outpath = dest.join(&final_rel_path);
        if let Some(parent) = outpath.parent() {
            std::fs::create_dir_all(parent).map_err(SkillInstallError::Io)?;
        }
        entry.unpack(&outpath).map_err(SkillInstallError::Io)?;
    }
    Ok(())
}

fn tar_common_root_from_archive(
    archive: &mut Archive<impl std::io::Read>,
) -> Result<Option<String>, SkillInstallError> {
    let mut root: Option<String> = None;
    let mut has_nested = false;
    let mut entry_count = 0usize;

    for entry in archive.entries().map_err(SkillInstallError::Io)? {
        entry_count += 1;
        check_archive_entry_count(entry_count)?;
        let entry = entry.map_err(SkillInstallError::Io)?;
        let path = entry.path().map_err(SkillInstallError::Io)?;

        if path.components().count() > 1 {
            has_nested = true;
        }

        let first_component = path.components().next().and_then(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        });

        let Some(ref component) = first_component else {
            return Ok(None);
        };

        match &root {
            None => root = Some(component.clone()),
            Some(r) if r != component => return Ok(None),
            _ => {}
        }
    }

    if has_nested { Ok(root) } else { Ok(None) }
}

fn tar_entry_rel_path(
    full_path: &std::path::Path,
    common_root: Option<&str>,
    subpath: Option<&str>,
) -> Option<PathBuf> {
    let rel_path = if let Some(root) = common_root {
        if full_path.starts_with(root) {
            full_path
                .strip_prefix(root)
                .unwrap_or(full_path)
                .to_path_buf()
        } else {
            full_path.to_path_buf()
        }
    } else {
        full_path.to_path_buf()
    };

    if let Some(sub) = subpath {
        let sub = sub.trim_end_matches('/');
        let sub_path = std::path::Path::new(sub);
        if rel_path.starts_with(sub_path) {
            Some(
                rel_path
                    .strip_prefix(sub_path)
                    .unwrap_or(&rel_path)
                    .to_path_buf(),
            )
        } else {
            None
        }
    } else {
        Some(rel_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::io::Write;
    use zip::ZipWriter;
    use zip::write::FileOptions;

    async fn spawn_http_server(responses: Vec<&'static [u8]>) -> std::net::SocketAddr {
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let _ = listener.set_nonblocking(false);
            if ready_tx.send(listener.local_addr().unwrap()).is_err() {
                return;
            }
            for response in responses {
                let (mut connection, _) = match listener.accept() {
                    Ok(conn) => conn,
                    Err(_) => break,
                };
                let _ = connection.set_nonblocking(false);
                let _ = connection.set_read_timeout(Some(std::time::Duration::from_millis(200)));
                let _ = connection.set_write_timeout(Some(std::time::Duration::from_millis(200)));
                use std::io::{Read, Write};
                let mut request = [0_u8; 512];
                let _ = connection.read(&mut request);
                let _ = connection.write_all(response);
                let _ = connection.flush();
                let _ = connection.shutdown(std::net::Shutdown::Write);
                let mut dummy = [0_u8; 256];
                let _ = connection.read(&mut dummy);
            }
        });
        ready_rx.await.unwrap()
    }

    #[test]
    fn github_tree_source_parses_owner_repo_ref_and_path() {
        assert_eq!(
            parse_github_tree_source(
                "https://github.com/octo/skills/tree/main/skills/accessibility"
            )
            .unwrap(),
            Some(GitHubTreeSource {
                owner: "octo".into(),
                repo: "skills".into(),
                reference: "main".into(),
                path: "skills/accessibility".into(),
            })
        );
        assert!(
            parse_github_tree_source("https://github.com/octo/skills/archive/HEAD.zip")
                .unwrap()
                .is_none()
        );
        assert!(
            parse_github_tree_source("https://example.com/octo/skills/tree/main/skills/foo")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn github_tree_source_decodes_once_and_normalizes_trailing_slashes() {
        let source = parse_github_tree_source(
            "https://github.com/%6Fcto/%73kills/tree/feature%2Fdocs/skills/My%20Skill%2520/",
        )
        .unwrap()
        .unwrap();
        assert_eq!(source.owner, "octo");
        assert_eq!(source.repo, "skills");
        assert_eq!(source.reference, "feature/docs");
        assert_eq!(source.path, "skills/My Skill%20");
    }

    #[test]
    fn github_tree_source_rejects_unsafe_components() {
        for path in [
            "skills//private",
            "skills%2Fprivate",
            "skills/%5Cprivate",
            "skills/%00",
            "/",
        ] {
            assert!(
                parse_github_tree_source(&format!(
                    "https://github.com/octo/skills/tree/main/{path}"
                ))
                .is_err(),
                "accepted {path}"
            );
        }
        assert!(
            parse_github_tree_source("/tmp/skill-source")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn blocking_install_selects_nested_local_skill_directory() {
        let source = TempDir::new().unwrap();
        let target = TempDir::new().unwrap();
        let nested = source.path().join("skills/example");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(
            nested.join("SKILL.md"),
            "---\nname: example\nversion: 1.0.0\n---\n",
        )
        .unwrap();
        std::fs::write(nested.join("guide.md"), "Supporting material").unwrap();
        std::fs::write(source.path().join("README.md"), "Repository overview").unwrap();

        blocking_fetch_and_install_skill("example", source.path().to_str().unwrap(), target.path())
            .unwrap();

        let installed = target.path().join("example");
        assert!(installed.join("SKILL.md").is_file());
        assert!(installed.join("guide.md").is_file());
        assert!(!installed.join("README.md").exists());
    }

    #[test]
    fn authenticated_archive_urls_require_https_and_github_hosts() {
        for value in [
            "https://github.com/org/repo/archive/refs/heads/main.zip",
            "https://codeload.github.com/org/repo/zip/refs/heads/main",
        ] {
            assert!(is_trusted_github_archive_url(
                &url::Url::parse(value).unwrap()
            ));
        }
        for value in [
            "http://github.com/org/repo/archive.zip",
            "https://github.example.com/org/repo/archive.zip",
            "https://example.com/archive.zip",
        ] {
            assert!(!is_trusted_github_archive_url(
                &url::Url::parse(value).unwrap()
            ));
        }
    }

    #[test]
    fn archive_entry_copy_enforces_decompressed_limit() {
        let mut output = Vec::new();
        let error = copy_archive_entry(&mut Cursor::new(b"1234"), &mut output, 3).unwrap_err();
        assert!(error.to_string().contains("decompressed archive too large"));
    }

    #[test]
    fn test_zip_absolute_path_rejection() {
        let mut buf = Vec::new();
        {
            let mut zip = ZipWriter::new(Cursor::new(&mut buf));
            zip.start_file("C:/absolute/path/SKILL.md", FileOptions::<()>::default())
                .unwrap();
            zip.write_all(b"name: test-skill").unwrap();
            zip.finish().unwrap();
        }

        let temp_root = tempfile::tempdir().unwrap();
        let result = install_from_zip("test-skill", Cursor::new(buf), temp_root.path());

        match result {
            Err(SkillInstallError::PathTraversal(path)) => {
                assert!(
                    path.contains("C:/absolute/path/SKILL.md")
                        || path.contains(r"C:\absolute\path\SKILL.md")
                );
            }
            other => panic!("Expected PathTraversal error, got {:?}", other),
        }
    }

    #[test]
    fn test_zip_parent_traversal_rejection() {
        let mut buf = Vec::new();
        {
            let mut zip = ZipWriter::new(Cursor::new(&mut buf));
            zip.start_file("../outside.md", FileOptions::<()>::default())
                .unwrap();
            zip.write_all(b"content").unwrap();
            zip.finish().unwrap();
        }

        let temp_root = tempfile::tempdir().unwrap();
        let result = install_from_zip("test-skill", Cursor::new(buf), temp_root.path());

        match result {
            Err(SkillInstallError::PathTraversal(path)) => {
                assert!(path.contains("../outside.md"));
            }
            other => panic!("Expected PathTraversal error, got {:?}", other),
        }
    }

    #[test]
    fn test_zip_root_dir_rejection() {
        let mut buf = Vec::new();
        {
            let mut zip = ZipWriter::new(Cursor::new(&mut buf));
            zip.start_file("/absolute/path/SKILL.md", FileOptions::<()>::default())
                .unwrap();
            zip.write_all(b"content").unwrap();
            zip.finish().unwrap();
        }

        let temp_root = tempfile::tempdir().unwrap();
        let result = install_from_zip("test-skill", Cursor::new(buf), temp_root.path());

        match result {
            Err(SkillInstallError::PathTraversal(path)) => {
                assert!(path.contains("/absolute/path/SKILL.md"));
            }
            other => panic!("Expected PathTraversal error, got {:?}", other),
        }
    }

    #[test]
    fn test_zip_entry_count_limit_rejection() {
        let mut buf = Vec::new();
        {
            let mut zip = ZipWriter::new(Cursor::new(&mut buf));
            for index in 0..=MAX_ARCHIVE_ENTRIES {
                zip.start_file(format!("file-{index}"), FileOptions::<()>::default())
                    .unwrap();
            }
            zip.finish().unwrap();
        }

        let destination = tempfile::tempdir().unwrap();
        let error = unpack_zip(Cursor::new(buf), destination.path(), None).unwrap_err();
        assert!(error.to_string().contains("too many entries"));
    }

    // --- zip_common_root tests ---

    fn make_zip(entries: &[&str]) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut zip = ZipWriter::new(Cursor::new(&mut buf));
            for entry in entries {
                zip.start_file(entry.to_string(), FileOptions::<()>::default())
                    .unwrap();
                zip.write_all(b"x").unwrap();
            }
            zip.finish().unwrap();
        }
        buf
    }

    #[test]
    fn test_zip_common_root_single_prefix() {
        let buf = make_zip(&["foo/a.txt", "foo/b.txt"]);
        let mut zip = ZipArchive::new(Cursor::new(buf)).unwrap();
        assert_eq!(zip_common_root(&mut zip).unwrap(), Some("foo".to_string()));
    }

    #[test]
    fn test_zip_common_root_no_prefix() {
        let buf = make_zip(&["a.txt", "b.txt"]);
        let mut zip = ZipArchive::new(Cursor::new(buf)).unwrap();
        assert_eq!(zip_common_root(&mut zip).unwrap(), None);
    }

    #[test]
    fn test_zip_common_root_different_prefixes() {
        let buf = make_zip(&["foo/a.txt", "bar/b.txt"]);
        let mut zip = ZipArchive::new(Cursor::new(buf)).unwrap();
        assert_eq!(zip_common_root(&mut zip).unwrap(), None);
    }

    // --- zip_entry_rel_path tests ---

    #[test]
    fn test_zip_entry_rel_path_strips_root() {
        assert_eq!(
            zip_entry_rel_path("foo/a.txt", Some("foo"), None),
            Some("a.txt")
        );
    }

    #[test]
    fn test_zip_entry_rel_path_strips_subpath() {
        assert_eq!(
            zip_entry_rel_path("sub/file.txt", None, Some("sub")),
            Some("file.txt")
        );
    }

    #[test]
    fn test_zip_entry_rel_path_strips_root_and_subpath() {
        assert_eq!(
            zip_entry_rel_path("foo/sub/file.txt", Some("foo"), Some("sub")),
            Some("file.txt")
        );
    }

    #[test]
    fn test_zip_entry_rel_path_no_match_subpath() {
        assert_eq!(
            zip_entry_rel_path("other/file.txt", None, Some("sub")),
            None
        );
    }

    #[test]
    fn test_zip_entry_rel_path_component_boundary_safety() {
        // root="docs" should NOT strip from "docs2/file.txt"
        assert_eq!(
            zip_entry_rel_path("docs2/file.txt", Some("docs"), None),
            Some("docs2/file.txt")
        );
    }

    // --- tar_common_root tests ---

    fn make_tar_gz(entries: &[&str]) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let encoder = flate2::write::GzEncoder::new(&mut buf, flate2::Compression::default());
            let mut builder = tar::Builder::new(encoder);
            for entry in entries {
                let content = b"x";
                let mut header = tar::Header::new_gnu();
                header.set_size(content.len() as u64);
                header.set_mode(0o644);
                header.set_cksum();
                builder
                    .append_data(&mut header, *entry, &content[..])
                    .unwrap();
            }
            builder.finish().unwrap();
        }
        buf
    }

    #[test]
    fn test_tar_common_root_single_prefix() {
        let buf = make_tar_gz(&["foo/a.txt", "foo/b.txt"]);
        let mut decompressed = Vec::new();
        let mut gz = flate2::read::GzDecoder::new(Cursor::new(buf));
        std::io::Read::read_to_end(&mut gz, &mut decompressed).unwrap();
        let mut archive = tar::Archive::new(Cursor::new(&decompressed));
        assert_eq!(
            tar_common_root_from_archive(&mut archive).unwrap(),
            Some("foo".to_string())
        );
    }

    #[test]
    fn test_tar_common_root_no_prefix() {
        let buf = make_tar_gz(&["a.txt", "b.txt"]);
        let mut decompressed = Vec::new();
        let mut gz = flate2::read::GzDecoder::new(Cursor::new(buf));
        std::io::Read::read_to_end(&mut gz, &mut decompressed).unwrap();
        let mut archive = tar::Archive::new(Cursor::new(&decompressed));
        assert_eq!(tar_common_root_from_archive(&mut archive).unwrap(), None);
    }

    #[test]
    fn test_tar_common_root_different_prefixes() {
        let buf = make_tar_gz(&["foo/a.txt", "bar/b.txt"]);
        let mut decompressed = Vec::new();
        let mut gz = flate2::read::GzDecoder::new(Cursor::new(buf));
        std::io::Read::read_to_end(&mut gz, &mut decompressed).unwrap();
        let mut archive = tar::Archive::new(Cursor::new(&decompressed));
        assert_eq!(tar_common_root_from_archive(&mut archive).unwrap(), None);
    }

    // --- tar_entry_rel_path tests ---

    #[test]
    fn test_tar_entry_rel_path_strips_root() {
        let p = Path::new("foo/a.txt");
        assert_eq!(
            tar_entry_rel_path(p, Some("foo"), None),
            Some(PathBuf::from("a.txt"))
        );
    }

    #[test]
    fn test_tar_entry_rel_path_strips_subpath() {
        let p = Path::new("sub/file.txt");
        assert_eq!(
            tar_entry_rel_path(p, None, Some("sub")),
            Some(PathBuf::from("file.txt"))
        );
    }

    #[test]
    fn test_tar_entry_rel_path_strips_root_and_subpath() {
        let p = Path::new("foo/sub/file.txt");
        assert_eq!(
            tar_entry_rel_path(p, Some("foo"), Some("sub")),
            Some(PathBuf::from("file.txt"))
        );
    }

    #[test]
    fn test_tar_entry_rel_path_no_match_subpath() {
        let p = Path::new("other/file.txt");
        assert_eq!(tar_entry_rel_path(p, None, Some("sub")), None);
    }

    // --- fetch_local_data tests ---

    #[test]
    fn test_fetch_local_data_file() {
        let tmp = tempfile::tempdir().unwrap();
        let file_path = tmp.path().join("test.zip");
        std::fs::write(&file_path, b"fake zip data").unwrap();

        let (source, ext) =
            fetch_local_data(file_path.to_str().unwrap(), false, tmp.path()).unwrap();
        assert!(matches!(source, FetchedSource::Archive(data) if data == b"fake zip data"));
        assert_eq!(ext, "zip");
    }

    #[test]
    fn test_fetch_local_data_directory() {
        let src_dir = tempfile::tempdir().unwrap();
        std::fs::write(src_dir.path().join("SKILL.md"), b"name: test").unwrap();

        let dest_dir = tempfile::tempdir().unwrap();
        let (source, ext) =
            fetch_local_data(src_dir.path().to_str().unwrap(), false, dest_dir.path()).unwrap();
        assert!(matches!(source, FetchedSource::DirectoryCopied));
        assert_eq!(ext, "");
        // Verify the file was copied
        assert!(dest_dir.path().join("SKILL.md").exists());
    }

    #[test]
    fn test_fetch_local_data_file_uri() {
        let project_root = std::env::current_dir().unwrap();
        let test_dir = project_root.join("target/tmp_test_file_uri");
        std::fs::create_dir_all(&test_dir).unwrap();
        let file_path = test_dir.join("archive.tar.gz");
        std::fs::write(&file_path, b"fake tar data").unwrap();

        let uri = format!("file://{}", file_path.to_str().unwrap());
        let tmp = tempfile::tempdir().unwrap();
        let (source, ext) = fetch_local_data(&uri, true, tmp.path()).unwrap();
        assert!(matches!(source, FetchedSource::Archive(data) if data == b"fake tar data"));
        assert_eq!(ext, "gz");

        let _ = std::fs::remove_dir_all(test_dir);
    }

    #[test]
    fn test_fetch_local_data_file_uri_escapes_project_root() {
        let tmp = tempfile::tempdir().unwrap();
        let file_path = tmp.path().join("archive.tar.gz");
        std::fs::write(&file_path, b"fake tar data").unwrap();

        let uri = format!("file://{}", file_path.to_str().unwrap());
        let dest = tempfile::tempdir().unwrap();
        let result = fetch_local_data(&uri, true, dest.path());

        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.to_string().contains("resolves outside project root"));
    }

    // --- unpack_zip end-to-end tests ---

    #[test]
    fn test_unpack_zip_basic_extraction() {
        let mut buf = Vec::new();
        {
            let mut zip = ZipWriter::new(Cursor::new(&mut buf));
            zip.start_file("SKILL.md", FileOptions::<()>::default())
                .unwrap();
            zip.write_all(b"name: my-skill").unwrap();
            zip.start_file("src/main.rs", FileOptions::<()>::default())
                .unwrap();
            zip.write_all(b"fn main() {}").unwrap();
            zip.finish().unwrap();
        }

        let dest = tempfile::tempdir().unwrap();
        unpack_zip(Cursor::new(&buf), dest.path(), None).unwrap();

        assert!(dest.path().join("SKILL.md").exists());
        assert!(dest.path().join("src/main.rs").exists());
        assert_eq!(
            std::fs::read_to_string(dest.path().join("SKILL.md")).unwrap(),
            "name: my-skill"
        );
    }

    #[test]
    fn test_unpack_zip_marketplace_rejects_symlinked_skill_manifest() {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("archive/README.md", FileOptions::<()>::default())
            .unwrap();
        zip.add_symlink(
            "archive/plugin/skills/example/SKILL.md",
            "manifest.md",
            FileOptions::<()>::default(),
        )
        .unwrap();
        let zip = zip.finish().unwrap().into_inner();
        let dest = tempfile::tempdir().unwrap();

        let error = unpack_zip_with_policy(Cursor::new(&zip), dest.path(), None, true).unwrap_err();
        assert!(error.to_string().contains("symlinked SKILL.md"));
        assert!(!dest.path().join("plugin/skills/example/SKILL.md").exists());

        unpack_zip(Cursor::new(&zip), dest.path(), None).unwrap();
        assert!(dest.path().join("plugin/skills/example/SKILL.md").is_file());
    }

    #[test]
    fn test_unpack_zip_with_common_root_stripping() {
        // Archive where all files share a common root "my-skill-v1/"
        let mut buf = Vec::new();
        {
            let mut zip = ZipWriter::new(Cursor::new(&mut buf));
            zip.add_directory("my-skill-v1/", FileOptions::<()>::default())
                .unwrap();
            zip.start_file("my-skill-v1/SKILL.md", FileOptions::<()>::default())
                .unwrap();
            zip.write_all(b"name: skill").unwrap();
            zip.start_file("my-skill-v1/lib.rs", FileOptions::<()>::default())
                .unwrap();
            zip.write_all(b"pub mod lib;").unwrap();
            zip.finish().unwrap();
        }

        let dest = tempfile::tempdir().unwrap();
        unpack_zip(Cursor::new(&buf), dest.path(), None).unwrap();

        // Common root "my-skill-v1" should be stripped
        assert!(dest.path().join("SKILL.md").exists());
        assert!(dest.path().join("lib.rs").exists());
    }

    #[test]
    fn test_unpack_zip_with_subpath_filter() {
        let mut buf = Vec::new();
        {
            let mut zip = ZipWriter::new(Cursor::new(&mut buf));
            zip.start_file("docs/readme.md", FileOptions::<()>::default())
                .unwrap();
            zip.write_all(b"docs").unwrap();
            zip.start_file("src/SKILL.md", FileOptions::<()>::default())
                .unwrap();
            zip.write_all(b"name: skill").unwrap();
            zip.start_file("src/code.rs", FileOptions::<()>::default())
                .unwrap();
            zip.write_all(b"code").unwrap();
            zip.finish().unwrap();
        }

        let dest = tempfile::tempdir().unwrap();
        unpack_zip(Cursor::new(&buf), dest.path(), Some("src")).unwrap();

        // Only files under "src/" should be extracted, with "src/" stripped
        assert!(dest.path().join("SKILL.md").exists());
        assert!(dest.path().join("code.rs").exists());
        assert!(!dest.path().join("docs").exists());
        assert!(!dest.path().join("readme.md").exists());
    }

    // --- unpack_tar_gz end-to-end tests ---

    #[test]
    fn test_unpack_tar_gz_basic_extraction() {
        let buf = make_tar_gz(&["SKILL.md", "src/main.rs"]);

        let dest = tempfile::tempdir().unwrap();
        unpack_tar_gz(Cursor::new(&buf), dest.path(), None).unwrap();

        assert!(dest.path().join("SKILL.md").exists());
        assert!(dest.path().join("src/main.rs").exists());
    }

    #[test]
    fn test_unpack_tar_gz_with_common_root_stripping() {
        let buf = make_tar_gz(&["root/SKILL.md", "root/lib.rs"]);

        let dest = tempfile::tempdir().unwrap();
        unpack_tar_gz(Cursor::new(&buf), dest.path(), None).unwrap();

        // Common root "root" should be stripped
        assert!(dest.path().join("SKILL.md").exists());
        assert!(dest.path().join("lib.rs").exists());
    }

    #[test]
    fn test_unpack_tar_gz_with_subpath_filter() {
        let buf = make_tar_gz(&[
            "root/docs/readme.md",
            "root/src/SKILL.md",
            "root/src/code.rs",
        ]);

        let dest = tempfile::tempdir().unwrap();
        unpack_tar_gz(Cursor::new(&buf), dest.path(), Some("src")).unwrap();

        // Only files under "src/" after root stripping
        assert!(dest.path().join("SKILL.md").exists());
        assert!(dest.path().join("code.rs").exists());
        assert!(!dest.path().join("docs").exists());
    }

    fn make_empty_entries_tar_gz(paths: impl IntoIterator<Item = String>) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let encoder = flate2::write::GzEncoder::new(&mut buf, flate2::Compression::fast());
            let mut builder = tar::Builder::new(encoder);
            for path in paths {
                let mut header = tar::Header::new_gnu();
                header.set_size(0);
                header.set_mode(0o644);
                header.set_cksum();
                builder
                    .append_data(&mut header, path, std::io::empty())
                    .unwrap();
            }
            builder.finish().unwrap();
        }
        buf
    }

    #[test]
    fn test_tar_gz_entry_count_limit_rejection_common_root() {
        let buf = make_empty_entries_tar_gz(
            (0..=MAX_ARCHIVE_ENTRIES).map(|index| format!("pkg/file-{index}")),
        );

        let dest = tempfile::tempdir().unwrap();
        let error = unpack_tar_gz(Cursor::new(&buf), dest.path(), None).unwrap_err();
        assert!(
            error.to_string().contains("too many entries"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn test_tar_gz_entry_count_limit_rejection_mixed_roots() {
        let buf = make_empty_entries_tar_gz((0..=MAX_ARCHIVE_ENTRIES).map(|index| {
            if index == 0 {
                format!("alpha/file-{index}")
            } else {
                format!("beta/file-{index}")
            }
        }));

        let dest = tempfile::tempdir().unwrap();
        let error = unpack_tar_gz(Cursor::new(&buf), dest.path(), None).unwrap_err();
        assert!(
            error.to_string().contains("too many entries"),
            "unexpected error: {error}"
        );

        // Also ensure entry counting happens before subpath filtering.
        let filtered_dest = tempfile::tempdir().unwrap();
        let filtered_error =
            unpack_tar_gz(Cursor::new(&buf), filtered_dest.path(), Some("nonexistent"))
                .unwrap_err();
        assert!(
            filtered_error.to_string().contains("too many entries"),
            "unexpected error: {filtered_error}"
        );
    }

    #[test]
    fn test_tar_gz_entry_count_limit_boundary() {
        let buf = make_empty_entries_tar_gz(
            (0..MAX_ARCHIVE_ENTRIES).map(|index| format!("pkg/file-{index}")),
        );

        let dest = tempfile::tempdir().unwrap();
        unpack_tar_gz(Cursor::new(&buf), dest.path(), None).unwrap();
        assert!(dest.path().join("file-0").exists());
        assert!(
            dest.path()
                .join(format!("file-{}", MAX_ARCHIVE_ENTRIES - 1))
                .exists()
        );
    }

    // --- find_best_skill_dir tests ---

    #[test]
    fn test_find_best_skill_dir_root_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("SKILL.md"), b"name: test").unwrap();
        assert_eq!(find_best_skill_dir(tmp.path(), "test"), tmp.path());
    }

    #[test]
    fn test_find_best_skill_dir_matching_subdir() {
        let tmp = tempfile::tempdir().unwrap();
        let sub = tmp.path().join("my-skill");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("SKILL.md"), b"name: my-skill").unwrap();
        assert_eq!(find_best_skill_dir(tmp.path(), "my-skill"), sub);
    }

    #[test]
    fn test_find_best_skill_dir_sole_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        let sub = tmp.path().join("some-other-name");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("SKILL.md"), b"name: test").unwrap();
        // Only one manifest found, should return its parent even if name doesn't match
        assert_eq!(find_best_skill_dir(tmp.path(), "my-skill"), sub);
    }

    #[test]
    fn test_find_best_skill_dir_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        // No SKILL.md anywhere
        std::fs::write(tmp.path().join("README.md"), b"hello").unwrap();
        assert_eq!(find_best_skill_dir(tmp.path(), "test"), tmp.path());
    }

    // --- copy_dir_recursively tests ---

    #[test]
    fn test_copy_dir_recursively_basic() {
        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("a.txt"), b"hello").unwrap();
        std::fs::create_dir_all(src.path().join("sub")).unwrap();
        std::fs::write(src.path().join("sub/b.txt"), b"world").unwrap();

        let dst = tempfile::tempdir().unwrap();
        let target = dst.path().join("output");
        copy_dir_recursively(src.path(), &target).unwrap();

        assert_eq!(
            std::fs::read_to_string(target.join("a.txt")).unwrap(),
            "hello"
        );
        assert_eq!(
            std::fs::read_to_string(target.join("sub/b.txt")).unwrap(),
            "world"
        );
    }

    // --- archive_path_is_unsafe tests ---

    #[test]
    fn test_archive_path_is_unsafe_safe_paths() {
        assert!(!archive_path_is_unsafe("foo/bar.txt"));
        assert!(!archive_path_is_unsafe("SKILL.md"));
        assert!(!archive_path_is_unsafe("src/lib.rs"));
    }

    #[test]
    fn test_archive_path_is_unsafe_backslash_prefix() {
        assert!(archive_path_is_unsafe("\\\\server\\share"));
    }

    #[test]
    fn test_archive_ext_strips_query_and_fragment() {
        assert_eq!(
            archive_ext_from_url("https://example.com/skill.zip?token=abc"),
            "zip"
        );
        assert_eq!(
            archive_ext_from_url("https://example.com/a/archive.tar.gz#subpath"),
            "gz"
        );
        assert_eq!(
            archive_ext_from_url("https://example.com/archive.ZIP"),
            "zip"
        );
        assert_eq!(archive_ext_from_url("/tmp/local/archive.tgz"), "tgz");
    }

    #[tokio::test]
    async fn test_tar_windows_drive_path_rejection() {
        let temp_root = tempfile::tempdir().unwrap();
        let archive_path = temp_root.path().join("malicious.tar.gz");
        {
            let archive_file = std::fs::File::create(&archive_path).unwrap();
            let encoder =
                flate2::write::GzEncoder::new(archive_file, flate2::Compression::default());
            let mut builder = tar::Builder::new(encoder);
            let content = b"name: test-skill";
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_cksum();

            // Bypass tar crate's path validation which fails on Windows during archive creation
            // by injecting the path bytes directly into the raw header name field
            let malicious_path = b"C:/absolute/path/SKILL.md";
            let mut name_bytes = [0u8; 100];
            name_bytes[..malicious_path.len()].copy_from_slice(malicious_path);
            header.as_gnu_mut().unwrap().name = name_bytes;
            header.set_cksum(); // Re-calculate checksum after modifying name

            builder.append(&header, &content[..]).unwrap();
            builder.finish().unwrap();
        }

        let result = fetch_and_unpack_to_tempdir(archive_path.to_str().unwrap()).await;

        match result {
            Err(SkillInstallError::PathTraversal(path)) => {
                assert!(path.contains("C:/absolute/path/SKILL.md"));
            }
            other => panic!("Expected PathTraversal error, got {:?}", other),
        }
    }

    fn redirect_client() -> Client {
        Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap()
    }

    #[tokio::test]
    async fn authenticated_archive_rejects_untrusted_initial_url() {
        let client = redirect_client();
        let result = fetch_remote_response(
            &client,
            "https://evil.example/org/repo/archive.zip",
            Some("token"),
        )
        .await;
        assert!(matches!(
            result,
            Err(SkillInstallError::Validation(message))
                if message == "authenticated GitHub archive URL is untrusted"
        ));

        let result = fetch_remote_response(&client, "not a URL", Some("token")).await;
        assert!(matches!(
            result,
            Err(SkillInstallError::Other(message)) if message.starts_with("invalid archive URL:")
        ));
    }

    #[tokio::test]
    async fn fetch_remote_data_rejects_untrusted_authenticated_url() {
        let temp = tempfile::tempdir().unwrap();
        let result = fetch_remote_data(
            "https://evil.example/org/repo/archive.zip",
            temp.path(),
            Some("token"),
        )
        .await;
        assert!(matches!(
            result,
            Err(SkillInstallError::Validation(message))
                if message == "authenticated GitHub archive URL is untrusted"
        ));
    }

    #[tokio::test]
    async fn fetch_remote_response_rejects_redirect_without_location() {
        let address =
            spawn_http_server(vec![b"HTTP/1.1 302 Found\r\nContent-Length: 0\r\n\r\n"]).await;
        let result = fetch_remote_response(
            &redirect_client(),
            &format!("http://{address}/archive.zip"),
            None,
        )
        .await;
        assert!(matches!(
            result,
            Err(SkillInstallError::Other(message))
                if message == "redirect response had no valid location"
        ));
    }

    #[tokio::test]
    async fn fetch_remote_response_rejects_invalid_redirect_location() {
        let address = spawn_http_server(vec![
            b"HTTP/1.1 302 Found\r\nLocation: http://[\r\nContent-Length: 0\r\n\r\n",
        ])
        .await;
        let result = fetch_remote_response(
            &redirect_client(),
            &format!("http://{address}/archive.zip"),
            None,
        )
        .await;
        assert!(matches!(
            result,
            Err(SkillInstallError::Other(message))
                if message.starts_with("invalid archive redirect:")
        ));
    }

    #[tokio::test]
    async fn fetch_remote_response_rejects_too_many_redirects() {
        let address = spawn_http_server(vec![
            b"HTTP/1.1 302 Found\r\nLocation: /r1\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            b"HTTP/1.1 302 Found\r\nLocation: /r2\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            b"HTTP/1.1 302 Found\r\nLocation: /r3\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            b"HTTP/1.1 302 Found\r\nLocation: /r4\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            b"HTTP/1.1 302 Found\r\nLocation: /r5\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            b"HTTP/1.1 302 Found\r\nLocation: /r6\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
        ])
        .await;
        let result = fetch_remote_response(
            &redirect_client(),
            &format!("http://{address}/archive.zip"),
            None,
        )
        .await;
        assert!(matches!(
            result,
            Err(SkillInstallError::Other(message))
                if message == "too many redirects while fetching archive"
        ));
    }

    #[tokio::test]
    async fn fetch_remote_data_uses_async_temporary_file_operations() {
        let address =
            spawn_http_server(vec![b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\narchive"]).await;
        let temp = tempfile::tempdir().unwrap();
        let (source, extension) =
            fetch_remote_data(&format!("http://{address}/archive.zip"), temp.path(), None)
                .await
                .unwrap();
        assert_eq!(extension, "zip");
        assert!(matches!(source, FetchedSource::Archive(data) if data == b"archive"));
        assert!(!temp.path().join("download.tmp").exists());
    }

    #[tokio::test]
    async fn fetch_remote_data_follows_redirects_without_authentication() {
        let address = spawn_http_server(vec![
            b"HTTP/1.1 302 Found\r\nLocation: /archive.zip\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 7\r\n\r\narchive",
        ])
        .await;
        let temp = tempfile::tempdir().unwrap();
        let (source, _) = fetch_remote_data(
            &format!("http://{address}/redirect-start.zip"),
            temp.path(),
            None,
        )
        .await
        .unwrap();
        assert!(matches!(source, FetchedSource::Archive(data) if data == b"archive"));
    }

    // --- GitHub tree concurrent fetch tests ---

    #[derive(Clone)]
    struct MockHttpResponse {
        status: u16,
        content_type: &'static str,
        body: Vec<u8>,
    }

    impl MockHttpResponse {
        fn json(body: String) -> Self {
            Self {
                status: 200,
                content_type: "application/json",
                body: body.into_bytes(),
            }
        }

        fn text(body: impl Into<Vec<u8>>) -> Self {
            Self {
                status: 200,
                content_type: "text/plain",
                body: body.into(),
            }
        }

        fn not_found() -> Self {
            Self {
                status: 404,
                content_type: "application/json",
                body: br#"{"message":"Not Found"}"#.to_vec(),
            }
        }
    }

    type RecordedRequests = std::sync::Arc<std::sync::Mutex<Vec<(String, Option<String>)>>>;

    struct MockGitHubServer {
        base_url: url::Url,
        requests: RecordedRequests,
        shutdown_tx: Option<tokio::sync::oneshot::Sender<()>>,
    }

    impl MockGitHubServer {
        async fn spawn<F>(delay: std::time::Duration, handler: F) -> Self
        where
            F: Fn(&str) -> MockHttpResponse + Send + Sync + 'static,
        {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};

            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let requests_clone = std::sync::Arc::clone(&requests);
            let handler = std::sync::Arc::new(handler);
            let (shutdown_tx, mut shutdown_rx) = tokio::sync::oneshot::channel::<()>();

            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = &mut shutdown_rx => break,
                        accepted = listener.accept() => {
                            let Ok((mut stream, _)) = accepted else {
                                break;
                            };
                            let requests = std::sync::Arc::clone(&requests_clone);
                            let handler = std::sync::Arc::clone(&handler);
                            tokio::spawn(async move {
                                let mut buf = vec![0_u8; 8192];
                                let n = match stream.read(&mut buf).await {
                                    Ok(n) if n > 0 => n,
                                    _ => return,
                                };
                                let req_text = String::from_utf8_lossy(&buf[..n]);
                                let first_line = req_text.lines().next().unwrap_or("");
                                let target = first_line
                                    .split_whitespace()
                                    .nth(1)
                                    .unwrap_or("")
                                    .to_string();
                                let auth_header = req_text.lines().find_map(|line| {
                                    let (name, value) = line.split_once(':')?;
                                    name.eq_ignore_ascii_case("authorization")
                                        .then(|| value.trim().to_string())
                                });
                                requests.lock().unwrap().push((target.clone(), auth_header));

                                if !delay.is_zero() {
                                    tokio::time::sleep(delay).await;
                                }

                                let response = handler(&target);
                                let reason = match response.status {
                                    200 => "OK",
                                    404 => "Not Found",
                                    _ => "Error",
                                };
                                let header = format!(
                                    "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    response.status,
                                    reason,
                                    response.content_type,
                                    response.body.len()
                                );
                                let _ = stream.write_all(header.as_bytes()).await;
                                let _ = stream.write_all(&response.body).await;
                                let _ = stream.flush().await;
                            });
                        }
                    }
                }
            });

            Self {
                base_url: url::Url::parse(&format!("http://{addr}")).unwrap(),
                requests,
                shutdown_tx: Some(shutdown_tx),
            }
        }

        fn endpoints(&self) -> GitHubEndpoints {
            GitHubEndpoints {
                api_base: self.base_url.clone(),
                raw_base: self.base_url.clone(),
            }
        }

        fn recorded_requests(&self) -> Vec<(String, Option<String>)> {
            self.requests.lock().unwrap().clone()
        }
    }

    impl Drop for MockGitHubServer {
        fn drop(&mut self) {
            if let Some(tx) = self.shutdown_tx.take() {
                let _ = tx.send(());
            }
        }
    }

    #[tokio::test]
    async fn github_tree_source_uses_git_trees_api_and_downloads_files() {
        let server = MockGitHubServer::spawn(std::time::Duration::ZERO, |path| {
            if path == "/repos/octo/skills/git/trees/main?recursive=1" {
                MockHttpResponse::json(
                    serde_json::json!({
                        "truncated": false,
                        "tree": [
                            { "path": "README.md", "type": "blob", "mode": "100644" },
                            { "path": "skills/demo", "type": "tree", "mode": "040000" },
                            { "path": "skills/demo/SKILL.md", "type": "blob", "mode": "100644" },
                            { "path": "skills/demo/refs/guide.md", "type": "blob", "mode": "100644" },
                            { "path": "skills/demo/link", "type": "blob", "mode": "120000" },
                            { "path": "skills/other/SKILL.md", "type": "blob", "mode": "100644" }
                        ]
                    })
                    .to_string(),
                )
            } else if path == "/octo/skills/main/skills/demo/SKILL.md" {
                MockHttpResponse::text("---\nname: demo\n---\n")
            } else if path == "/octo/skills/main/skills/demo/refs/guide.md" {
                MockHttpResponse::text("guide body")
            } else {
                MockHttpResponse::not_found()
            }
        })
        .await;

        let source = GitHubTreeSource {
            owner: "octo".into(),
            repo: "skills".into(),
            reference: "main".into(),
            path: "skills/demo".into(),
        };
        let dest = tempfile::tempdir().unwrap();
        fetch_github_tree_source_with_endpoints(
            &source,
            dest.path(),
            Some("secret-token"),
            &server.endpoints(),
            MAX_GITHUB_SOURCE_FILES,
            MAX_GITHUB_SOURCE_SIZE,
        )
        .await
        .unwrap();

        assert_eq!(
            std::fs::read_to_string(dest.path().join("SKILL.md")).unwrap(),
            "---\nname: demo\n---\n"
        );
        assert_eq!(
            std::fs::read_to_string(dest.path().join("refs/guide.md")).unwrap(),
            "guide body"
        );
        assert!(!dest.path().join("link").exists());
        assert!(!dest.path().join("README.md").exists());

        let requests = server.recorded_requests();
        let api_requests: Vec<_> = requests
            .iter()
            .filter(|(path, _)| path.starts_with("/repos/"))
            .collect();
        assert_eq!(api_requests.len(), 1);
        assert_eq!(
            api_requests[0].0,
            "/repos/octo/skills/git/trees/main?recursive=1"
        );
        // Verify bearer token was attached to both Git Trees API and raw downloads
        assert!(
            requests
                .iter()
                .all(|(_, auth)| auth.as_deref() == Some("Bearer secret-token"))
        );
    }

    #[tokio::test]
    async fn github_tree_source_falls_back_to_contents_api_when_truncated() {
        let base_holder = std::sync::Arc::new(std::sync::OnceLock::<String>::new());
        let base_for_handler = std::sync::Arc::clone(&base_holder);

        let server = MockGitHubServer::spawn(std::time::Duration::ZERO, move |path| {
            let base = base_for_handler.get().unwrap();
            match path {
                "/repos/octo/skills/git/trees/main?recursive=1" => {
                    MockHttpResponse::json(r#"{"truncated":true,"tree":[]}"#.to_string())
                }
                "/repos/octo/skills/contents/skills/demo?ref=main" => MockHttpResponse::json(
                    serde_json::json!([
                        {
                            "path": "skills/demo/SKILL.md",
                            "type": "file",
                            "download_url": format!("{base}/raw/skills/demo/SKILL.md")
                        },
                        {
                            "path": "skills/demo/sub",
                            "type": "dir",
                            "download_url": null
                        }
                    ])
                    .to_string(),
                ),
                "/repos/octo/skills/contents/skills/demo/sub?ref=main" => MockHttpResponse::json(
                    serde_json::json!([
                        {
                            "path": "skills/demo/sub/doc.md",
                            "type": "file",
                            "download_url": format!("{base}/raw/skills/demo/sub/doc.md")
                        }
                    ])
                    .to_string(),
                ),
                "/raw/skills/demo/SKILL.md" => MockHttpResponse::text("manifest"),
                "/raw/skills/demo/sub/doc.md" => MockHttpResponse::text("nested doc"),
                _ => MockHttpResponse::not_found(),
            }
        })
        .await;
        base_holder
            .set(server.base_url.as_str().trim_end_matches('/').to_string())
            .unwrap();

        let source = GitHubTreeSource {
            owner: "octo".into(),
            repo: "skills".into(),
            reference: "main".into(),
            path: "skills/demo".into(),
        };
        let dest = tempfile::tempdir().unwrap();
        fetch_github_tree_source_with_endpoints(
            &source,
            dest.path(),
            None,
            &server.endpoints(),
            MAX_GITHUB_SOURCE_FILES,
            MAX_GITHUB_SOURCE_SIZE,
        )
        .await
        .unwrap();

        assert_eq!(
            std::fs::read_to_string(dest.path().join("SKILL.md")).unwrap(),
            "manifest"
        );
        assert_eq!(
            std::fs::read_to_string(dest.path().join("sub/doc.md")).unwrap(),
            "nested doc"
        );
        let requests = server.recorded_requests();
        assert!(
            requests
                .iter()
                .any(|(path, _)| path.starts_with("/repos/octo/skills/contents/"))
        );
    }

    #[tokio::test]
    async fn github_tree_source_falls_back_to_contents_api_for_slash_reference() {
        let base_holder = std::sync::Arc::new(std::sync::OnceLock::<String>::new());
        let base_for_handler = std::sync::Arc::clone(&base_holder);

        let server = MockGitHubServer::spawn(std::time::Duration::ZERO, move |path| {
            let base = base_for_handler.get().unwrap();
            match path {
                "/repos/octo/skills/contents/skills/demo?ref=feature%2Fdocs" => {
                    MockHttpResponse::json(
                        serde_json::json!([
                            {
                                "path": "skills/demo/SKILL.md",
                                "type": "file",
                                "download_url": format!("{base}/raw/SKILL.md")
                            }
                        ])
                        .to_string(),
                    )
                }
                "/raw/SKILL.md" => MockHttpResponse::text("slash-ref-manifest"),
                _ => MockHttpResponse::not_found(),
            }
        })
        .await;
        base_holder
            .set(server.base_url.as_str().trim_end_matches('/').to_string())
            .unwrap();

        let source = GitHubTreeSource {
            owner: "octo".into(),
            repo: "skills".into(),
            reference: "feature/docs".into(),
            path: "skills/demo".into(),
        };
        let dest = tempfile::tempdir().unwrap();
        fetch_github_tree_source_with_endpoints(
            &source,
            dest.path(),
            None,
            &server.endpoints(),
            MAX_GITHUB_SOURCE_FILES,
            MAX_GITHUB_SOURCE_SIZE,
        )
        .await
        .unwrap();

        assert_eq!(
            std::fs::read_to_string(dest.path().join("SKILL.md")).unwrap(),
            "slash-ref-manifest"
        );
        let requests = server.recorded_requests();
        assert!(
            !requests
                .iter()
                .any(|(path, _)| path.contains("/git/trees/"))
        );
    }

    #[tokio::test]
    async fn github_tree_source_enforces_max_source_size_under_concurrent_downloads() {
        let server = MockGitHubServer::spawn(std::time::Duration::from_millis(5), |path| {
            if path == "/repos/octo/skills/git/trees/main?recursive=1" {
                let entries: Vec<_> = (0..8)
                    .map(|index| {
                        serde_json::json!({
                            "path": format!("skills/demo/file-{index}.txt"),
                            "type": "blob"
                        })
                    })
                    .collect();
                MockHttpResponse::json(
                    serde_json::json!({
                        "truncated": false,
                        "tree": entries
                    })
                    .to_string(),
                )
            } else if path.starts_with("/octo/skills/main/skills/demo/file-") {
                MockHttpResponse::text(vec![b'a'; 200])
            } else {
                MockHttpResponse::not_found()
            }
        })
        .await;

        let source = GitHubTreeSource {
            owner: "octo".into(),
            repo: "skills".into(),
            reference: "main".into(),
            path: "skills/demo".into(),
        };
        let dest = tempfile::tempdir().unwrap();
        let error = fetch_github_tree_source_with_endpoints(
            &source,
            dest.path(),
            None,
            &server.endpoints(),
            MAX_GITHUB_SOURCE_FILES,
            1000,
        )
        .await
        .unwrap_err();

        assert!(
            matches!(error, SkillInstallError::Other(ref message) if message.contains("exceeds 1000 byte limit")),
            "expected size limit error, got {error:?}"
        );
    }

    #[tokio::test]
    async fn github_tree_source_rejects_path_traversal_and_untrusted_hosts() {
        // 1. Path traversal in Git Trees response
        let traversal_server = MockGitHubServer::spawn(std::time::Duration::ZERO, |path| {
            if path == "/repos/octo/skills/git/trees/main?recursive=1" {
                MockHttpResponse::json(
                    serde_json::json!({
                        "truncated": false,
                        "tree": [
                            { "path": "skills/demo/../escape.txt", "type": "blob" }
                        ]
                    })
                    .to_string(),
                )
            } else {
                MockHttpResponse::not_found()
            }
        })
        .await;

        let source = GitHubTreeSource {
            owner: "octo".into(),
            repo: "skills".into(),
            reference: "main".into(),
            path: "skills/demo".into(),
        };
        let dest = tempfile::tempdir().unwrap();
        let err = fetch_github_tree_source_with_endpoints(
            &source,
            dest.path(),
            None,
            &traversal_server.endpoints(),
            MAX_GITHUB_SOURCE_FILES,
            MAX_GITHUB_SOURCE_SIZE,
        )
        .await
        .unwrap_err();
        assert!(
            matches!(err, SkillInstallError::PathTraversal(ref p) if p == "skills/demo/../escape.txt"),
            "expected PathTraversal, got {err:?}"
        );

        // 2. Untrusted host in Contents API fallback
        let untrusted_server = MockGitHubServer::spawn(std::time::Duration::ZERO, |path| {
            if path == "/repos/octo/skills/git/trees/main?recursive=1" {
                MockHttpResponse::json(r#"{"truncated":true,"tree":[]}"#.to_string())
            } else if path == "/repos/octo/skills/contents/skills/demo?ref=main" {
                MockHttpResponse::json(
                    serde_json::json!([
                        {
                            "path": "skills/demo/SKILL.md",
                            "type": "file",
                            "download_url": "https://evil.example/SKILL.md"
                        }
                    ])
                    .to_string(),
                )
            } else {
                MockHttpResponse::not_found()
            }
        })
        .await;

        let err = fetch_github_tree_source_with_endpoints(
            &source,
            dest.path(),
            None,
            &untrusted_server.endpoints(),
            MAX_GITHUB_SOURCE_FILES,
            MAX_GITHUB_SOURCE_SIZE,
        )
        .await
        .unwrap_err();
        assert!(
            matches!(err, SkillInstallError::Validation(ref msg) if msg.contains("untrusted host")),
            "expected untrusted host validation error, got {err:?}"
        );
    }

    #[tokio::test]
    async fn github_tree_source_concurrent_fetch_beats_serial_waterfall_latency() {
        let per_request_delay = std::time::Duration::from_millis(30);
        let base_holder = std::sync::Arc::new(std::sync::OnceLock::<String>::new());
        let base_for_handler = std::sync::Arc::clone(&base_holder);

        let server = MockGitHubServer::spawn(per_request_delay, move |path| {
            let base = base_for_handler.get().unwrap();
            if path == "/repos/octo/skills/git/trees/main?recursive=1" {
                let mut entries = vec![
                    serde_json::json!({ "path": "skills/demo/SKILL.md", "type": "blob" }),
                ];
                for dir in ["a", "b", "c"] {
                    for file in 0..4 {
                        entries.push(serde_json::json!({
                            "path": format!("skills/demo/{dir}/f{file}.md"),
                            "type": "blob"
                        }));
                    }
                }
                MockHttpResponse::json(
                    serde_json::json!({ "truncated": false, "tree": entries }).to_string(),
                )
            } else if path == "/repos/octo/skills/contents/skills/demo?ref=main" {
                MockHttpResponse::json(
                    serde_json::json!([
                        {
                            "path": "skills/demo/SKILL.md",
                            "type": "file",
                            "download_url": format!("{base}/octo/skills/main/skills/demo/SKILL.md")
                        },
                        { "path": "skills/demo/a", "type": "dir", "download_url": null },
                        { "path": "skills/demo/b", "type": "dir", "download_url": null },
                        { "path": "skills/demo/c", "type": "dir", "download_url": null }
                    ])
                    .to_string(),
                )
            } else if let Some(dir) = path
                .strip_prefix("/repos/octo/skills/contents/skills/demo/")
                .and_then(|rest| rest.strip_suffix("?ref=main"))
            {
                let entries: Vec<_> = (0..4)
                    .map(|file| {
                        serde_json::json!({
                            "path": format!("skills/demo/{dir}/f{file}.md"),
                            "type": "file",
                            "download_url": format!("{base}/octo/skills/main/skills/demo/{dir}/f{file}.md")
                        })
                    })
                    .collect();
                MockHttpResponse::json(serde_json::Value::Array(entries).to_string())
            } else if path.starts_with("/octo/skills/main/skills/demo/") {
                MockHttpResponse::text(format!("content for {path}"))
            } else {
                MockHttpResponse::not_found()
            }
        })
        .await;
        base_holder
            .set(server.base_url.as_str().trim_end_matches('/').to_string())
            .unwrap();

        let source = GitHubTreeSource {
            owner: "octo".into(),
            repo: "skills".into(),
            reference: "main".into(),
            path: "skills/demo".into(),
        };

        // Baseline: simulate previous serial Contents API + serial file download waterfall
        let serial_start = std::time::Instant::now();
        let client = github_http_client().unwrap();
        let mut serial_api_requests = 0_usize;
        let mut queue = std::collections::VecDeque::from([source.path.clone()]);
        while let Some(dir) = queue.pop_front() {
            let mut api_url = server.base_url.clone();
            {
                let mut segs = api_url.path_segments_mut().unwrap();
                segs.extend(["repos", &source.owner, &source.repo, "contents"]);
                for s in dir.split('/') {
                    segs.push(s);
                }
            }
            api_url
                .query_pairs_mut()
                .append_pair("ref", &source.reference);
            serial_api_requests += 1;
            let entries: Vec<GitHubContentEntry> = client
                .get(api_url)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            for entry in entries {
                if entry.entry_type == "dir" {
                    queue.push_back(entry.path);
                } else if entry.entry_type == "file" {
                    let _ = client
                        .get(entry.download_url.unwrap())
                        .send()
                        .await
                        .unwrap()
                        .bytes()
                        .await
                        .unwrap();
                }
            }
        }
        let serial_elapsed = serial_start.elapsed();

        // Optimized: Git Trees API + bounded-concurrent file downloads
        server.requests.lock().unwrap().clear();
        let dest = tempfile::tempdir().unwrap();
        let opt_start = std::time::Instant::now();
        fetch_github_tree_source_with_endpoints(
            &source,
            dest.path(),
            None,
            &server.endpoints(),
            MAX_GITHUB_SOURCE_FILES,
            MAX_GITHUB_SOURCE_SIZE,
        )
        .await
        .unwrap();
        let opt_elapsed = opt_start.elapsed();
        let opt_api_requests = server
            .recorded_requests()
            .iter()
            .filter(|(path, _)| path.starts_with("/repos/"))
            .count();

        println!(
            "GitHub tree fetch latency: serial={serial_elapsed:?} ({serial_api_requests} API calls) -> concurrent={opt_elapsed:?} ({opt_api_requests} API calls)"
        );

        assert_eq!(serial_api_requests, 4);
        assert_eq!(opt_api_requests, 1);
        assert!(
            opt_elapsed * 2 < serial_elapsed,
            "expected concurrent fetch ({opt_elapsed:?}) to be >2x faster than serial baseline ({serial_elapsed:?})"
        );
        assert!(dest.path().join("SKILL.md").is_file());
        assert!(dest.path().join("c/f3.md").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn install_rejects_symlink_at_agents_skills_and_leaves_outside_untouched() {
        use std::os::unix::fs::symlink;

        let workspace = TempDir::new().unwrap();
        let project = workspace.path().join("project");
        let outside = workspace.path().join("outside");
        let src = workspace.path().join("src");
        std::fs::create_dir_all(project.join(".agents")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(
            src.join("SKILL.md"),
            "---\nname: probe-skill\nversion: 1.0.0\n---\n",
        )
        .unwrap();

        let target_root = project.join(".agents/skills");
        symlink(&outside, &target_root).unwrap();

        let err = install_from_dir("probe-skill", &src, &target_root).unwrap_err();
        assert!(matches!(err, SkillInstallError::Validation(_)));
        assert!(!outside.join("probe-skill/SKILL.md").exists());
    }

    #[cfg(unix)]
    #[test]
    fn install_rejects_symlink_at_agents_dir() {
        use std::os::unix::fs::symlink;

        let workspace = TempDir::new().unwrap();
        let project = workspace.path().join("project");
        let outside = workspace.path().join("outside");
        let src = workspace.path().join("src");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(outside.join("skills")).unwrap();
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(
            src.join("SKILL.md"),
            "---\nname: probe-skill\nversion: 1.0.0\n---\n",
        )
        .unwrap();

        symlink(&outside, project.join(".agents")).unwrap();
        let target_root = project.join(".agents/skills");

        let err = install_from_dir("probe-skill", &src, &target_root).unwrap_err();
        assert!(matches!(err, SkillInstallError::Validation(_)));
        assert!(!outside.join("skills/probe-skill/SKILL.md").exists());
    }

    #[cfg(unix)]
    #[test]
    fn install_rejects_symlink_at_skill_dir_backup_and_registry() {
        use std::os::unix::fs::symlink;

        let workspace = TempDir::new().unwrap();
        let outside = workspace.path().join("outside");
        let src = workspace.path().join("src");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(
            src.join("SKILL.md"),
            "---\nname: probe-skill\nversion: 1.0.0\n---\n",
        )
        .unwrap();

        // 1. Symlink at <skill_id>
        let project1 = workspace.path().join("project1");
        let target1 = project1.join(".agents/skills");
        std::fs::create_dir_all(&target1).unwrap();
        let outside_skill = outside.join("existing-skill");
        std::fs::create_dir_all(&outside_skill).unwrap();
        std::fs::write(outside_skill.join("sentinel.txt"), "keep").unwrap();
        symlink(&outside_skill, target1.join("probe-skill")).unwrap();

        let err = install_from_dir("probe-skill", &src, &target1).unwrap_err();
        assert!(matches!(err, SkillInstallError::Validation(_)));
        assert_eq!(
            std::fs::read_to_string(outside_skill.join("sentinel.txt")).unwrap(),
            "keep"
        );

        // 2. Symlink at <skill_id>.backup
        let project2 = workspace.path().join("project2");
        let target2 = project2.join(".agents/skills");
        std::fs::create_dir_all(target2.join("probe-skill")).unwrap();
        let outside_backup = outside.join("outside-backup");
        std::fs::create_dir_all(&outside_backup).unwrap();
        std::fs::write(outside_backup.join("keep.txt"), "safe").unwrap();
        symlink(&outside_backup, target2.join("probe-skill.backup")).unwrap();

        let err = install_from_dir("probe-skill", &src, &target2).unwrap_err();
        assert!(matches!(err, SkillInstallError::Validation(_)));
        assert!(outside_backup.join("keep.txt").exists());

        // 3. Symlink at registry.json
        let project3 = workspace.path().join("project3");
        let target3 = project3.join(".agents/skills");
        std::fs::create_dir_all(&target3).unwrap();
        let outside_reg = outside.join("outside-registry.json");
        std::fs::write(&outside_reg, "{\"sentinel\":true}").unwrap();
        symlink(&outside_reg, target3.join("registry.json")).unwrap();

        let err = install_from_dir("probe-skill", &src, &target3).unwrap_err();
        assert!(matches!(err, SkillInstallError::Validation(_)));
        assert_eq!(
            std::fs::read_to_string(&outside_reg).unwrap(),
            "{\"sentinel\":true}"
        );
    }
}
