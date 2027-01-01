//! Shared crate-internal filesystem confinement and no-follow capability helpers.

use anyhow::{Context, Result};
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::ambient_authority;
use cap_std::fs::{Dir as CapabilityDir, OpenOptions as CapabilityOpenOptions};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Components, Path, PathBuf};
use thiserror::Error;

/// Typed errors returned by shared filesystem confinement helpers so callers
/// can map them to their exact domain-specific error messages.
#[derive(Debug, Error)]
pub(crate) enum ConfinementError {
    #[error("directory path is not absolute: {0}")]
    #[allow(dead_code)]
    NotAbsolute(PathBuf),
    #[error("directory path has no volume prefix: {0}")]
    #[allow(dead_code)]
    MissingVolumePrefix(PathBuf),
    #[error("directory path is not rooted: {0}")]
    #[allow(dead_code)]
    NotRooted(PathBuf),
    #[error("failed to open root anchor {}: {source}", anchor.display())]
    OpenAnchorFailed { anchor: PathBuf, source: io::Error },
    #[error("directory path contains an unsafe component: {0}")]
    UnsafeComponent(PathBuf),
    #[error("failed to open directory component {}: {source}", Path::new(component).display())]
    OpenComponentFailed {
        component: OsString,
        source: io::Error,
    },
    #[error("no-follow directory opening is unsupported on this platform: {0}")]
    #[allow(dead_code)]
    UnsupportedPlatform(PathBuf),
    #[error("relative path is empty: {0}")]
    EmptyPath(PathBuf),
    #[error("path is outside root: {0}")]
    OutsideRoot(PathBuf),
    #[error("path escaped root boundary: {0}")]
    EscapedRoot(PathBuf),
    #[error("symlink encountered at {0}")]
    SymlinkEncountered(PathBuf),
    #[error("expected directory at {0}")]
    NotADirectory(PathBuf),
    #[error("expected regular file at {0}")]
    NotARegularFile(PathBuf),
    #[error("failed to inspect metadata for {}: {source}", path.display())]
    MetadataFailed { path: PathBuf, source: io::Error },
    #[error("failed to canonicalize {}: {source}", path.display())]
    CanonicalizeFailed { path: PathBuf, source: io::Error },
    #[error("failed to create directory {}: {source}", path.display())]
    CreateDirFailed { path: PathBuf, source: io::Error },
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Policy governing [`open_absolute_directory_nofollow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AbsoluteOpenPolicy {
    /// Normalize `CurDir`/`ParentDir`, allow Windows prefixes without explicit
    /// `RootDir`, and fall back to `open_ambient_dir` on non-Unix/Windows platforms.
    NormalizedFallback,
    /// Require canonical normal-only components, require Windows `Component::RootDir`
    /// after `Prefix`, and fail closed on non-Unix/Windows platforms.
    StrictCanonical,
}

/// Policy governing relative path component validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RelativePathPolicy {
    StrictNormalOnly,
    AllowCurDir,
}

/// How [`resolve_confined_file`] handles non-directory intermediate components or
/// non-file leaf entries (symlinks always return an error).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NonFileBehavior {
    ReturnNone,
    Error,
}

/// Open a single entry inside `directory` for reading without following symlinks.
pub(crate) fn open_entry_nofollow(
    directory: &CapabilityDir,
    name: &OsStr,
) -> io::Result<cap_std::fs::File> {
    let mut options = CapabilityOpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    directory.open_with(name, &options)
}

/// Open `root` as a capability directory, resolving relative paths and macOS
/// system directory aliases, then walking every component without following symlinks.
pub(crate) fn open_root_directory(root: &Path) -> io::Result<CapabilityDir> {
    let absolute = if root.is_absolute() {
        root.to_path_buf()
    } else {
        std::env::current_dir()?.join(root)
    };
    let absolute = resolve_system_directory_aliases(&absolute);
    open_absolute_directory_nofollow(&absolute, AbsoluteOpenPolicy::NormalizedFallback).map_err(
        |err| match err {
            ConfinementError::NotAbsolute(_) => io::Error::new(
                io::ErrorKind::InvalidInput,
                "directory path is not absolute",
            ),
            ConfinementError::MissingVolumePrefix(_) => io::Error::new(
                io::ErrorKind::InvalidInput,
                "directory path has no volume prefix",
            ),
            ConfinementError::NotRooted(_) => {
                io::Error::new(io::ErrorKind::InvalidInput, "directory path is not rooted")
            }
            ConfinementError::UnsafeComponent(_) => io::Error::new(
                io::ErrorKind::InvalidInput,
                "directory path contains an unsafe component",
            ),
            ConfinementError::OpenAnchorFailed { source, .. }
            | ConfinementError::OpenComponentFailed { source, .. }
            | ConfinementError::Io(source) => source,
            other => io::Error::other(other.to_string()),
        },
    )
}

fn resolve_system_directory_aliases(path: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    for (alias, physical) in [
        ("/var", "/private/var"),
        ("/tmp", "/private/tmp"),
        ("/etc", "/private/etc"),
    ] {
        if let Ok(relative) = path.strip_prefix(alias) {
            return Path::new(physical).join(relative);
        }
    }
    path.to_path_buf()
}

#[cfg(any(unix, windows))]
fn walk_absolute_components(
    anchor_dir: CapabilityDir,
    path: &Path,
    components: Components<'_>,
    policy: AbsoluteOpenPolicy,
) -> Result<CapabilityDir, ConfinementError> {
    let mut directories = vec![anchor_dir];
    for component in components {
        match (policy, component) {
            (_, Component::Normal(name)) => {
                let child = directories
                    .last()
                    .expect("root directory handle is present")
                    .open_dir_nofollow(name)
                    .map_err(|source| ConfinementError::OpenComponentFailed {
                        component: name.to_os_string(),
                        source,
                    })?;
                if policy == AbsoluteOpenPolicy::StrictCanonical {
                    directories[0] = child;
                } else {
                    directories.push(child);
                }
            }
            (AbsoluteOpenPolicy::NormalizedFallback, Component::RootDir | Component::CurDir) => {}
            (AbsoluteOpenPolicy::NormalizedFallback, Component::ParentDir) => {
                if directories.len() > 1 {
                    directories.pop();
                }
            }
            _ => return Err(ConfinementError::UnsafeComponent(path.to_path_buf())),
        }
    }
    Ok(directories.pop().expect("root directory handle is present"))
}

/// Open an absolute directory component-by-component without following symlinks.
#[cfg(unix)]
pub(crate) fn open_absolute_directory_nofollow(
    path: &Path,
    policy: AbsoluteOpenPolicy,
) -> Result<CapabilityDir, ConfinementError> {
    let mut components = path.components();
    if !matches!(components.next(), Some(Component::RootDir)) {
        return Err(ConfinementError::NotAbsolute(path.to_path_buf()));
    }
    let anchor = Path::new("/");
    let root_dir =
        CapabilityDir::open_ambient_dir(anchor, ambient_authority()).map_err(|source| {
            ConfinementError::OpenAnchorFailed {
                anchor: anchor.to_path_buf(),
                source,
            }
        })?;
    walk_absolute_components(root_dir, path, components, policy)
}

/// Open an absolute directory component-by-component without following symlinks.
#[cfg(windows)]
pub(crate) fn open_absolute_directory_nofollow(
    path: &Path,
    policy: AbsoluteOpenPolicy,
) -> Result<CapabilityDir, ConfinementError> {
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return Err(ConfinementError::MissingVolumePrefix(path.to_path_buf()));
    };
    if policy == AbsoluteOpenPolicy::StrictCanonical
        && !matches!(components.next(), Some(Component::RootDir))
    {
        return Err(ConfinementError::NotRooted(path.to_path_buf()));
    }
    let mut anchor = PathBuf::from(prefix.as_os_str());
    anchor.push(std::path::MAIN_SEPARATOR_STR);
    let root_dir =
        CapabilityDir::open_ambient_dir(&anchor, ambient_authority()).map_err(|source| {
            ConfinementError::OpenAnchorFailed {
                anchor: anchor.clone(),
                source,
            }
        })?;
    walk_absolute_components(root_dir, path, components, policy)
}

/// Open an absolute directory component-by-component without following symlinks.
#[cfg(not(any(unix, windows)))]
pub(crate) fn open_absolute_directory_nofollow(
    path: &Path,
    policy: AbsoluteOpenPolicy,
) -> Result<CapabilityDir, ConfinementError> {
    match policy {
        AbsoluteOpenPolicy::NormalizedFallback => {
            CapabilityDir::open_ambient_dir(path, ambient_authority()).map_err(|source| {
                ConfinementError::OpenAnchorFailed {
                    anchor: path.to_path_buf(),
                    source,
                }
            })
        }
        AbsoluteOpenPolicy::StrictCanonical => {
            Err(ConfinementError::UnsupportedPlatform(path.to_path_buf()))
        }
    }
}

/// Validate `rel_path` according to `policy` and return its normal path components.
pub(crate) fn relative_normal_components(
    rel_path: &Path,
    policy: RelativePathPolicy,
) -> Result<Vec<&OsStr>, ConfinementError> {
    let mut parts = Vec::new();
    for component in rel_path.components() {
        match component {
            Component::Normal(part) => parts.push(part),
            Component::CurDir if policy == RelativePathPolicy::AllowCurDir => {}
            _ => return Err(ConfinementError::UnsafeComponent(rel_path.to_path_buf())),
        }
    }
    Ok(parts)
}

/// Validate `rel_path` and split it into its parent normal components and final entry name.
pub(crate) fn split_relative_parent_and_name(
    rel_path: &Path,
    policy: RelativePathPolicy,
) -> Result<(Vec<&OsStr>, &OsStr), ConfinementError> {
    let mut parts = relative_normal_components(rel_path, policy)?;
    let name = parts
        .pop()
        .ok_or_else(|| ConfinementError::EmptyPath(rel_path.to_path_buf()))?;
    Ok((parts, name))
}

/// Ensure `name` consists of a single `Component::Normal(_)` component.
pub(crate) fn validate_single_component(name: &OsStr) -> Result<(), ConfinementError> {
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err(ConfinementError::UnsafeComponent(PathBuf::from(name))),
    }
}

/// Traverse `components` from `root` using `open_dir_nofollow` on each segment.
pub(crate) fn open_relative_dir_nofollow<'a, I>(
    root: &CapabilityDir,
    components: I,
) -> Result<CapabilityDir, ConfinementError>
where
    I: IntoIterator<Item = &'a OsStr>,
{
    let mut current = root.try_clone()?;
    for name in components {
        current = current.open_dir_nofollow(name).map_err(|source| {
            ConfinementError::OpenComponentFailed {
                component: name.to_os_string(),
                source,
            }
        })?;
    }
    Ok(current)
}

/// Validate `rel_path`, traverse parent directories via `open_dir_nofollow`, and open
/// the final file entry via [`open_entry_nofollow`].
pub(crate) fn open_relative_file_nofollow(
    root: &CapabilityDir,
    rel_path: &Path,
    policy: RelativePathPolicy,
) -> Result<cap_std::fs::File, ConfinementError> {
    let (parent_parts, file_name) = split_relative_parent_and_name(rel_path, policy)?;
    let directory = open_relative_dir_nofollow(root, parent_parts)?;
    Ok(open_entry_nofollow(&directory, file_name)?)
}

fn symlink_metadata_nofollow(path: &Path) -> Result<Option<fs::Metadata>, ConfinementError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            Err(ConfinementError::SymlinkEncountered(path.to_path_buf()))
        }
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(ConfinementError::MetadataFailed {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// Canonicalize `path` and verify the resolved path remains inside `canonical_root`.
pub(crate) fn canonicalize_within_root(
    canonical_root: &Path,
    path: &Path,
) -> Result<PathBuf, ConfinementError> {
    let canonical = path
        .canonicalize()
        .map_err(|source| ConfinementError::CanonicalizeFailed {
            path: path.to_path_buf(),
            source,
        })?;
    if !canonical.starts_with(canonical_root) {
        return Err(ConfinementError::EscapedRoot(path.to_path_buf()));
    }
    Ok(canonical)
}

/// Extract a strictly relative normal-only path under `root` (or `canonical_root`).
pub(crate) fn relative_path_within_root<'a>(
    root: &Path,
    canonical_root: &Path,
    path: &'a Path,
) -> Result<&'a Path, ConfinementError> {
    let rel = if !path.is_absolute() {
        path
    } else if let Ok(stripped) = path.strip_prefix(root) {
        stripped
    } else if let Ok(stripped) = path.strip_prefix(canonical_root) {
        stripped
    } else {
        return Err(ConfinementError::OutsideRoot(path.to_path_buf()));
    };

    if rel.as_os_str().is_empty()
        || !rel
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err(ConfinementError::UnsafeComponent(path.to_path_buf()));
    }
    Ok(rel)
}

/// Walk `components` under `canonical_root` with `fs::symlink_metadata`, rejecting any
/// symlink, verifying intermediate directories and final regular file, then confirming
/// canonical containment within `canonical_root`.
pub(crate) fn resolve_confined_file<'a, I>(
    canonical_root: &Path,
    components: I,
    on_non_file: NonFileBehavior,
) -> Result<Option<PathBuf>, ConfinementError>
where
    I: IntoIterator<Item = &'a OsStr>,
{
    let parts: Vec<&OsStr> = components.into_iter().collect();
    let mut current = canonical_root.to_path_buf();
    for (idx, component) in parts.iter().enumerate() {
        current.push(component);
        let Some(metadata) = symlink_metadata_nofollow(&current)? else {
            return Ok(None);
        };
        let is_last = idx + 1 == parts.len();
        if !is_last && !metadata.is_dir() {
            return match on_non_file {
                NonFileBehavior::ReturnNone => Ok(None),
                NonFileBehavior::Error => Err(ConfinementError::NotADirectory(current)),
            };
        }
        if is_last && !metadata.is_file() {
            return match on_non_file {
                NonFileBehavior::ReturnNone => Ok(None),
                NonFileBehavior::Error => Err(ConfinementError::NotARegularFile(current)),
            };
        }
    }
    canonicalize_within_root(canonical_root, &current).map(Some)
}

/// Create missing directories along `rel_dir` under `canonical_root` one normal
/// component at a time without following symlinks, then verify canonical containment.
pub(crate) fn ensure_confined_dir_chain(
    canonical_root: &Path,
    rel_dir: &Path,
) -> Result<PathBuf, ConfinementError> {
    let mut current = canonical_root.to_path_buf();
    for part in relative_normal_components(rel_dir, RelativePathPolicy::StrictNormalOnly)? {
        current.push(part);
        match symlink_metadata_nofollow(&current)? {
            Some(metadata) if metadata.is_dir() => {}
            Some(_) => return Err(ConfinementError::NotADirectory(current)),
            None => {
                fs::create_dir(&current).map_err(|source| ConfinementError::CreateDirFailed {
                    path: current.clone(),
                    source,
                })?
            }
        }
    }
    canonicalize_within_root(canonical_root, &current)
}

/// Walk upward from `path` to `boundary` (inclusive) rejecting any existing symlink.
pub(crate) fn ensure_ancestors_not_symlinked_within(
    path: &Path,
    boundary: &Path,
) -> Result<(), ConfinementError> {
    let mut current = path.to_path_buf();
    loop {
        if let Ok(metadata) = fs::symlink_metadata(&current)
            && metadata.file_type().is_symlink()
        {
            return Err(ConfinementError::SymlinkEncountered(current));
        }
        if current == boundary {
            break;
        }
        let Some(parent) = current.parent() else {
            return Err(ConfinementError::EscapedRoot(path.to_path_buf()));
        };
        if parent == current.as_path() {
            break;
        }
        current = parent.to_path_buf();
    }
    Ok(())
}

/// Verify via `fs::symlink_metadata` that `path` exists, is not a symlink, and is a directory.
pub(crate) fn ensure_existing_dir_nofollow(path: &Path) -> Result<(), ConfinementError> {
    let metadata =
        fs::symlink_metadata(path).map_err(|source| ConfinementError::MetadataFailed {
            path: path.to_path_buf(),
            source,
        })?;
    if metadata.file_type().is_symlink() {
        return Err(ConfinementError::SymlinkEncountered(path.to_path_buf()));
    }
    if !metadata.is_dir() {
        return Err(ConfinementError::NotADirectory(path.to_path_buf()));
    }
    Ok(())
}

/// Verify via `fs::symlink_metadata` that `path` is missing (`Ok(false)`) or an
/// existing regular non-symlink file (`Ok(true)`).
pub(crate) fn ensure_regular_file_nofollow(path: &Path) -> Result<bool, ConfinementError> {
    match symlink_metadata_nofollow(path)? {
        Some(metadata) if metadata.is_file() => Ok(true),
        Some(_) => Err(ConfinementError::NotARegularFile(path.to_path_buf())),
        None => Ok(false),
    }
}

/// Walk `relative_path` from `canonical_start` within `canonical_root`, allowing
/// `CurDir` and bounded `ParentDir` segments while rejecting symlinks on existing components.
pub(crate) fn walk_relative_without_symlinks_within(
    canonical_root: &Path,
    canonical_start: &Path,
    relative_path: &Path,
) -> Result<PathBuf, ConfinementError> {
    let mut current = canonical_start.to_path_buf();
    for component in relative_path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if current == canonical_root {
                    return Err(ConfinementError::EscapedRoot(relative_path.to_path_buf()));
                }
                current.pop();
            }
            Component::Normal(name) => {
                current.push(name);
                let _ = symlink_metadata_nofollow(&current)?;
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(ConfinementError::UnsafeComponent(
                    relative_path.to_path_buf(),
                ));
            }
        }
    }
    Ok(current)
}

/// Observed state of a single directory entry inspected without following symlinks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryState {
    Missing,
    RegularFile,
    Directory,
    Symlink,
    Other,
}

/// Capability-backed directory handle scoped to a project root for no-follow
/// inspection, creation, reading, and writing.
pub(crate) struct ScopedDir {
    pub(crate) dir: CapabilityDir,
    rel_path: PathBuf,
    pub(crate) display_path: PathBuf,
}

fn scoped_relative_normal_components(rel_path: &Path) -> Result<Vec<&OsStr>> {
    relative_normal_components(rel_path, RelativePathPolicy::AllowCurDir).map_err(|_| {
        anyhow::anyhow!(
            "Refusing out-of-root path '{}': path must stay within project root",
            rel_path.display()
        )
    })
}

pub(crate) fn split_rel_parent_and_name(rel_path: &Path) -> Result<(PathBuf, &OsStr)> {
    let (parent_parts, name) = split_relative_parent_and_name(
        rel_path,
        RelativePathPolicy::AllowCurDir,
    )
    .map_err(|err| match err {
        ConfinementError::EmptyPath(_) => anyhow::anyhow!(
            "Refusing empty destination path '{}': expected a relative file or directory name",
            rel_path.display()
        ),
        _ => anyhow::anyhow!(
            "Refusing out-of-root path '{}': path must stay within project root",
            rel_path.display()
        ),
    })?;
    Ok((parent_parts.into_iter().collect(), name))
}

pub(crate) fn validate_single_name(name: &OsStr) -> Result<()> {
    validate_single_component(name).map_err(|_| {
        anyhow::anyhow!(
            "Refusing unsafe entry name '{}': expected a single relative path component",
            Path::new(name).display()
        )
    })
}

impl ScopedDir {
    pub(crate) fn open_project_root(project_root: &Path) -> Result<Self> {
        let dir = CapabilityDir::open_ambient_dir(project_root, ambient_authority()).with_context(
            || {
                format!(
                    "Failed to open project root directory: {}",
                    project_root.display()
                )
            },
        )?;
        Ok(Self {
            dir,
            rel_path: PathBuf::new(),
            display_path: project_root.to_path_buf(),
        })
    }

    pub(crate) fn try_clone(&self) -> Result<Self> {
        Ok(Self {
            dir: self.dir.try_clone().with_context(|| {
                format!(
                    "Failed to clone directory handle for '{}'",
                    self.display_path.display()
                )
            })?,
            rel_path: self.rel_path.clone(),
            display_path: self.display_path.clone(),
        })
    }

    pub(crate) fn child_rel_path(&self, name: &OsStr) -> PathBuf {
        self.rel_path.join(name)
    }

    pub(crate) fn child_display_path(&self, name: &OsStr) -> PathBuf {
        self.display_path.join(name)
    }

    pub(crate) fn inspect_entry(&self, name: &OsStr) -> Result<EntryState> {
        validate_single_name(name)?;
        match self.dir.symlink_metadata(name) {
            Ok(meta) if meta.file_type().is_symlink() => Ok(EntryState::Symlink),
            Ok(meta) if meta.is_file() => Ok(EntryState::RegularFile),
            Ok(meta) if meta.is_dir() => Ok(EntryState::Directory),
            Ok(_) => Ok(EntryState::Other),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(EntryState::Missing),
            Err(err) => Err(err).with_context(|| {
                format!(
                    "Failed to inspect '{}'",
                    self.child_rel_path(name).display()
                )
            }),
        }
    }

    pub(crate) fn ensure_subdir(&self, rel_path: &Path) -> Result<(Self, bool)> {
        let parts = scoped_relative_normal_components(rel_path)?;
        let target_display = self.display_path.join(rel_path);
        let mut current = self.try_clone()?;
        let mut created_leaf = false;

        for name in parts {
            let next_rel = current.child_rel_path(name);
            let next_display = current.child_display_path(name);
            match current.inspect_entry(name)? {
                EntryState::Symlink => anyhow::bail!(
                    "Refusing to follow symlink at '{}' while ensuring '{}': init directory operations must stay within project root",
                    next_rel.display(),
                    target_display.display()
                ),
                EntryState::Directory => created_leaf = false,
                EntryState::RegularFile | EntryState::Other => anyhow::bail!(
                    "Refusing to use non-directory '{}' while creating directory '{}'",
                    next_rel.display(),
                    target_display.display()
                ),
                EntryState::Missing => match current.dir.create_dir(name) {
                    Ok(()) => created_leaf = true,
                    Err(err) if err.kind() == io::ErrorKind::AlreadyExists => created_leaf = false,
                    Err(err) => {
                        return Err(err).with_context(|| {
                            format!(
                                "Failed to create directory '{}' ({})",
                                next_rel.display(),
                                target_display.display()
                            )
                        });
                    }
                },
            }

            let opened = current.dir.open_dir_nofollow(name).with_context(|| {
                format!(
                    "Refusing unsafe directory '{}' while ensuring '{}': symlinks and out-of-root targets are not allowed",
                    next_rel.display(),
                    target_display.display()
                )
            })?;
            current = Self {
                dir: opened,
                rel_path: next_rel,
                display_path: next_display,
            };
        }

        Ok((current, created_leaf))
    }

    pub(crate) fn open_subdir_nofollow(&self, rel_path: &Path) -> Result<Self> {
        let parts = scoped_relative_normal_components(rel_path)?;
        let mut current = self.try_clone()?;
        for name in parts {
            let next_rel = current.child_rel_path(name);
            let next_display = current.child_display_path(name);
            match current.inspect_entry(name)? {
                EntryState::Symlink => anyhow::bail!(
                    "Refusing to follow symlink at '{}': init directory operations must stay within project root",
                    next_rel.display()
                ),
                EntryState::Directory => {}
                EntryState::Missing => {
                    anyhow::bail!("Directory '{}' does not exist", next_rel.display());
                }
                EntryState::RegularFile | EntryState::Other => anyhow::bail!(
                    "Refusing to open non-directory '{}' as a directory",
                    next_rel.display()
                ),
            }
            let opened = current.dir.open_dir_nofollow(name).with_context(|| {
                format!(
                    "Refusing unsafe directory '{}': symlinks and out-of-root targets are not allowed",
                    next_rel.display()
                )
            })?;
            current = Self {
                dir: opened,
                rel_path: next_rel,
                display_path: next_display,
            };
        }
        Ok(current)
    }

    pub(crate) fn read_file_to_string_nofollow(&self, name: &OsStr) -> Result<String> {
        validate_single_name(name)?;
        let rel = self.child_rel_path(name);
        let mut file = open_entry_nofollow(&self.dir, name).with_context(|| {
            format!(
                "Refusing or failed to read '{}' without following symlinks",
                rel.display()
            )
        })?;
        let mut content = String::new();
        file.read_to_string(&mut content)
            .with_context(|| format!("Failed to read '{}'", rel.display()))?;
        Ok(content)
    }

    pub(crate) fn write_file_nofollow(
        &self,
        name: &OsStr,
        bytes: &[u8],
        force: bool,
    ) -> Result<()> {
        validate_single_name(name)?;
        let rel = self.child_rel_path(name);
        match self.inspect_entry(name)? {
            EntryState::Symlink => anyhow::bail!(
                "Refusing to write to symlink '{}': destination must be a regular file inside project root",
                rel.display()
            ),
            EntryState::Directory => {
                anyhow::bail!(
                    "Refusing to overwrite directory '{}' with a file",
                    rel.display()
                );
            }
            EntryState::Other => anyhow::bail!(
                "Refusing to overwrite non-regular entry '{}' with a file",
                rel.display()
            ),
            EntryState::RegularFile if !force => anyhow::bail!(
                "Refusing to overwrite existing file '{}' without --force",
                rel.display()
            ),
            EntryState::Missing | EntryState::RegularFile => {}
        }

        let mut options = CapabilityOpenOptions::new();
        options.write(true).follow(FollowSymlinks::No);
        if force {
            options.create(true).truncate(true);
        } else {
            options.create_new(true);
        }

        let mut file = self.dir.open_with(name, &options).with_context(|| {
            format!(
                "Refusing or failed to write '{}' without following symlinks",
                rel.display()
            )
        })?;
        file.write_all(bytes)
            .with_context(|| format!("Failed to write '{}'", rel.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn relative_validation_and_split_enforce_policies() {
        let with_cur = Path::new("./a/./b");
        assert_eq!(
            relative_normal_components(with_cur, RelativePathPolicy::AllowCurDir).unwrap(),
            vec![OsStr::new("a"), OsStr::new("b")]
        );
        assert!(matches!(
            relative_normal_components(with_cur, RelativePathPolicy::StrictNormalOnly),
            Err(ConfinementError::UnsafeComponent(_))
        ));
        assert!(matches!(
            relative_normal_components(Path::new("../escape"), RelativePathPolicy::AllowCurDir),
            Err(ConfinementError::UnsafeComponent(_))
        ));
        assert!(matches!(
            split_relative_parent_and_name(Path::new("."), RelativePathPolicy::AllowCurDir),
            Err(ConfinementError::EmptyPath(_))
        ));
        let (parent, name) = split_relative_parent_and_name(
            Path::new("a/b/file.txt"),
            RelativePathPolicy::AllowCurDir,
        )
        .unwrap();
        assert_eq!(parent, vec![OsStr::new("a"), OsStr::new("b")]);
        assert_eq!(name, OsStr::new("file.txt"));
        assert!(validate_single_component(OsStr::new("agentsync.toml")).is_ok());
        assert!(validate_single_component(OsStr::new("a/b")).is_err());
        assert!(validate_single_component(OsStr::new("..")).is_err());
    }

    #[test]
    fn open_absolute_directory_nofollow_policies_differ_on_non_canonical_segments() {
        let temp = TempDir::new().unwrap();
        let canonical = temp.path().canonicalize().unwrap();
        let child = canonical.join("sub");
        fs::create_dir(&child).unwrap();

        let non_canonical = child.join("..").join("sub");
        assert!(
            open_absolute_directory_nofollow(
                &non_canonical,
                AbsoluteOpenPolicy::NormalizedFallback,
            )
            .is_ok()
        );
        assert!(matches!(
            open_absolute_directory_nofollow(&non_canonical, AbsoluteOpenPolicy::StrictCanonical),
            Err(ConfinementError::UnsafeComponent(_))
        ));
        assert!(
            open_absolute_directory_nofollow(&child, AbsoluteOpenPolicy::StrictCanonical).is_ok()
        );
    }

    #[test]
    fn confined_file_and_scoped_dir_roundtrip() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().canonicalize().unwrap();

        let parent = ensure_confined_dir_chain(&root, Path::new(".agents/nested")).unwrap();
        let file_path = parent.join("config.toml");
        fs::write(&file_path, "ok = true\n").unwrap();

        assert_eq!(
            resolve_confined_file(
                &root,
                [
                    OsStr::new(".agents"),
                    OsStr::new("nested"),
                    OsStr::new("config.toml"),
                ],
                NonFileBehavior::Error,
            )
            .unwrap(),
            Some(file_path.canonicalize().unwrap())
        );
        assert_eq!(
            resolve_confined_file(&root, [OsStr::new(".agents")], NonFileBehavior::ReturnNone)
                .unwrap(),
            None
        );
        assert!(matches!(
            resolve_confined_file(&root, [OsStr::new(".agents")], NonFileBehavior::Error),
            Err(ConfinementError::NotARegularFile(_))
        ));

        let scoped = ScopedDir::open_project_root(&root).unwrap();
        let (agents, created) = scoped.ensure_subdir(Path::new(".agents")).unwrap();
        assert!(!created);
        agents
            .write_file_nofollow(OsStr::new("agentsync.toml"), b"version = 1\n", false)
            .unwrap();
        assert_eq!(
            agents
                .read_file_to_string_nofollow(OsStr::new("agentsync.toml"))
                .unwrap(),
            "version = 1\n"
        );
        assert_eq!(
            agents.inspect_entry(OsStr::new("agentsync.toml")).unwrap(),
            EntryState::RegularFile
        );
    }

    #[cfg(unix)]
    #[test]
    fn confinement_helpers_reject_symlinks_and_boundary_escapes() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        let outside_file = outside.path().join("secret.txt");
        fs::write(&outside_file, "secret").unwrap();

        let root = temp.path().canonicalize().unwrap();
        let link_file = root.join("link.txt");
        symlink(&outside_file, &link_file).unwrap();
        let link_dir = root.join("link_dir");
        symlink(outside.path(), &link_dir).unwrap();

        let cap_root = open_root_directory(&root).unwrap();
        assert!(open_entry_nofollow(&cap_root, OsStr::new("link.txt")).is_err());
        assert!(matches!(
            open_relative_file_nofollow(
                &cap_root,
                Path::new("link_dir/secret.txt"),
                RelativePathPolicy::AllowCurDir,
            ),
            Err(ConfinementError::OpenComponentFailed { .. })
        ));
        assert!(matches!(
            ensure_regular_file_nofollow(&link_file),
            Err(ConfinementError::SymlinkEncountered(_))
        ));
        assert!(matches!(
            ensure_existing_dir_nofollow(&link_dir),
            Err(ConfinementError::SymlinkEncountered(_))
        ));
        assert!(matches!(
            ensure_ancestors_not_symlinked_within(&link_dir.join("child"), &root),
            Err(ConfinementError::SymlinkEncountered(_))
        ));
        assert!(matches!(
            walk_relative_without_symlinks_within(&root, &root, Path::new("../outside")),
            Err(ConfinementError::EscapedRoot(_))
        ));
        assert!(matches!(
            walk_relative_without_symlinks_within(&root, &root, Path::new("link_dir/secret.txt")),
            Err(ConfinementError::SymlinkEncountered(_))
        ));
        let scoped = ScopedDir::open_project_root(&root).unwrap();
        assert_eq!(
            scoped.inspect_entry(OsStr::new("link.txt")).unwrap(),
            EntryState::Symlink
        );
        assert!(
            scoped
                .read_file_to_string_nofollow(OsStr::new("link.txt"))
                .is_err()
        );
    }
}
