//! Gitignore management
//!
//! Handles automatic updates to .gitignore to exclude
//! generated symlinks from version control.

use anyhow::{Context, Result};
use colored::Colorize;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Build the start/end marker pair used to delimit the managed section in `.gitignore`.
pub fn managed_markers(marker: &str) -> (String, String) {
    (format!("# START {}", marker), format!("# END {}", marker))
}

/// Resolve the Git exclude file path for a project, handling worktrees and submodules.
///
/// For regular repositories, returns `project_root/.git/info/exclude`.
/// For worktrees, reads the `commondir` file from the worktree's gitdir to find
/// the main repository's `.git` directory, then returns `commondir/info/exclude`.
/// For submodules, returns `<gitdir>/info/exclude`.
///
/// Rejects symlinked `.git`, `gitdir`, `commondir`, and `info` paths, and verifies
/// Git directory structure before returning a target path.
///
/// Returns `None` if no Git repository is found.
fn resolve_git_exclude_path(project_root: &Path) -> Result<Option<PathBuf>> {
    let git_entry = project_root.join(".git");
    let metadata = match fs::symlink_metadata(&git_entry) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error)
                .with_context(|| format!("Failed to inspect .git entry: {}", git_entry.display()));
        }
    };

    if metadata.file_type().is_symlink() {
        anyhow::bail!(
            "Refusing to use symlinked .git entry: {}",
            git_entry.display()
        );
    }

    let resolved_git_dir = if metadata.file_type().is_dir() {
        git_entry
    } else if metadata.file_type().is_file() {
        resolve_gitdir_from_file(project_root, &git_entry)?
    } else {
        anyhow::bail!(
            "Refusing to use unsupported .git entry: {}",
            git_entry.display()
        );
    };

    Ok(Some(validate_info_dir(&resolved_git_dir)?))
}

fn parse_git_path_value<'a>(raw: &'a str, label: &str) -> Result<&'a str> {
    if raw.trim().is_empty() {
        anyhow::bail!("{label} path must not be empty");
    }
    if raw.contains(['\0', '\n', '\r']) {
        anyhow::bail!("{label} path contains invalid control characters");
    }

    let trimmed = raw.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return Ok(&raw[..1]);
    }
    #[cfg(windows)]
    if trimmed.ends_with(':') && raw.len() > trimmed.len() {
        return Ok(&raw[..trimmed.len() + 1]);
    }
    Ok(trimmed)
}

fn ensure_real_directory(path: &Path, label: &str) -> Result<()> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("Failed to inspect {label}: {}", path.display()))?;
    if metadata.file_type().is_symlink() {
        anyhow::bail!("Refusing to follow symlinked {label}: {}", path.display());
    }
    if !metadata.file_type().is_dir() {
        anyhow::bail!("Expected {label} to be a directory: {}", path.display());
    }
    Ok(())
}

fn ensure_real_file(path: &Path, label: &str) -> Result<()> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("Failed to inspect {label}: {}", path.display()))?;
    if metadata.file_type().is_symlink() {
        anyhow::bail!("Refusing to follow symlinked {label}: {}", path.display());
    }
    if !metadata.file_type().is_file() {
        anyhow::bail!("Expected {label} to be a regular file: {}", path.display());
    }
    Ok(())
}

fn validate_info_dir(git_dir: &Path) -> Result<PathBuf> {
    let info_dir = git_dir.join("info");
    match fs::symlink_metadata(&info_dir) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            anyhow::bail!(
                "Refusing to use symlinked Git info directory: {}",
                info_dir.display()
            );
        }
        Ok(metadata) if !metadata.file_type().is_dir() => {
            anyhow::bail!(
                "Expected Git info path to be a directory: {}",
                info_dir.display()
            );
        }
        Ok(_) => Ok(info_dir.join("exclude")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(info_dir.join("exclude")),
        Err(error) => Err(error).with_context(|| {
            format!(
                "Failed to inspect Git info directory: {}",
                info_dir.display()
            )
        }),
    }
}

fn resolve_gitdir_from_file(project_root: &Path, git_file: &Path) -> Result<PathBuf> {
    let content = fs::read_to_string(git_file)
        .with_context(|| format!("Failed to read .git file: {}", git_file.display()))?;

    let raw_gitdir = content
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("gitdir: "))
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Invalid .git file (missing 'gitdir: ' entry): {}",
                git_file.display()
            )
        })?;
    let gitdir_str = parse_git_path_value(raw_gitdir, "gitdir")?;

    let gitdir_path = if Path::new(gitdir_str).is_absolute() {
        PathBuf::from(gitdir_str)
    } else {
        project_root.join(gitdir_str)
    };

    ensure_real_directory(&gitdir_path, "Git directory")?;
    ensure_real_file(&gitdir_path.join("HEAD"), "Git HEAD file")?;

    let commondir_path = gitdir_path.join("commondir");
    match fs::symlink_metadata(&commondir_path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            anyhow::bail!(
                "Refusing to read symlinked commondir file: {}",
                commondir_path.display()
            );
        }
        Ok(metadata) if !metadata.file_type().is_file() => {
            anyhow::bail!(
                "Expected commondir to be a regular file: {}",
                commondir_path.display()
            );
        }
        Ok(_) => resolve_commondir(&gitdir_path, &commondir_path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            ensure_real_directory(&gitdir_path.join("objects"), "Git objects directory")?;
            ensure_real_directory(&gitdir_path.join("refs"), "Git refs directory")?;
            Ok(gitdir_path)
        }
        Err(error) => Err(error)
            .with_context(|| format!("Failed to inspect commondir: {}", commondir_path.display())),
    }
}

fn resolve_commondir(gitdir_path: &Path, commondir_path: &Path) -> Result<PathBuf> {
    let commondir_content = fs::read_to_string(commondir_path)
        .with_context(|| format!("Failed to read commondir: {}", commondir_path.display()))?;
    let common_path = parse_git_path_value(commondir_content.trim(), "commondir")?;

    let common_dir = if Path::new(common_path).is_absolute() {
        PathBuf::from(common_path)
    } else {
        // Git resolves relative commondir paths against the worktree's gitdir.
        gitdir_path.join(common_path)
    };

    ensure_real_directory(&common_dir, "Git common directory")?;
    ensure_real_file(&common_dir.join("HEAD"), "Git common HEAD file")?;
    ensure_real_directory(&common_dir.join("objects"), "Git common objects directory")?;

    Ok(common_dir)
}

fn resolve_direct_git_exclude_path(project_root: &Path) -> Result<Option<PathBuf>> {
    let git_dir = project_root.join(".git");
    match fs::symlink_metadata(&git_dir) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            anyhow::bail!(
                "Refusing to access symlinked .git entry: {}",
                git_dir.display()
            );
        }
        Ok(metadata) if metadata.file_type().is_dir() => {}
        Ok(_) => return Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error)
                .with_context(|| format!("Failed to inspect .git entry: {}", git_dir.display()));
        }
    }

    let info_dir = git_dir.join("info");
    match fs::symlink_metadata(&info_dir) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            anyhow::bail!(
                "Refusing to access symlinked Git info directory: {}",
                info_dir.display()
            );
        }
        Ok(metadata) if metadata.file_type().is_dir() => Ok(Some(info_dir.join("exclude"))),
        Ok(_) => Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| {
            format!(
                "Failed to inspect Git info directory: {}",
                info_dir.display()
            )
        }),
    }
}

/// Update .gitignore or .git/info/exclude with managed entries
pub fn update_gitignore(
    project_root: &Path,
    marker: &str,
    entries: &[String],
    dry_run: bool,
    local: bool,
) -> Result<()> {
    // SECURITY: Reject control characters that would break the line-oriented
    // managed section. A `destination` like "a\nEVIL" comes from operator
    // config but is written verbatim; without this guard it injects extra
    // gitignore rules. Enforced here at the last trusted decision point.
    if marker.contains(['\n', '\r']) {
        anyhow::bail!("gitignore marker must not contain newline: {:?}", marker);
    }
    if let Some(evil) = entries.iter().find(|e| e.contains(['\n', '\r'])) {
        anyhow::bail!("gitignore entry must not contain newline: {:?}", evil);
    }

    // Determine target path based on local mode
    let (target_path, display_name, opposite_path) = if local {
        // Verify Git repository exists and resolve exclude path
        let exclude_path = resolve_git_exclude_path(project_root)
            .with_context(|| "Failed to resolve Git exclude path")?;

        match exclude_path {
            Some(path) => (
                path,
                ".git/info/exclude",
                Some(project_root.join(".gitignore")),
            ),
            None => {
                anyhow::bail!(
                    "Cannot use local gitignore mode: no Git repository found at {}",
                    project_root.display()
                );
            }
        }
    } else {
        (
            project_root.join(".gitignore"),
            ".gitignore",
            resolve_direct_git_exclude_path(project_root)?,
        )
    };

    let existing_permissions = reject_gitignore_symlink(&target_path)?;
    let (start_marker, end_marker) = managed_markers(marker);

    // Read existing content or start fresh
    let existing_content = if target_path.exists() {
        fs::read_to_string(&target_path).with_context(|| {
            format!("Failed to read {}: {}", display_name, target_path.display())
        })?
    } else {
        String::new()
    };

    // Remove existing managed section if present
    let content_without_managed =
        remove_managed_section(&existing_content, &start_marker, &end_marker);

    // Build new managed section
    let mut managed_section = String::new();
    managed_section.push('\n');
    managed_section.push_str(&start_marker);
    managed_section.push('\n');
    for entry in entries {
        managed_section.push_str(entry);
        managed_section.push('\n');
    }
    managed_section.push_str(&end_marker);
    managed_section.push('\n');

    // Combine content
    let new_content = format!("{}{}", content_without_managed.trim_end(), managed_section);

    // Clean up the opposite file if it has managed entries (mode switch)
    // This runs in all modes including dry_run to show the planned cleanup
    let opposite_needs_cleanup = if let Some(ref opposite) = opposite_path {
        let opposite_permissions = reject_gitignore_symlink(opposite)?;
        if opposite_permissions.is_some() {
            let opposite_content = fs::read_to_string(opposite)
                .with_context(|| format!("Failed to read opposite file: {}", opposite.display()))?;
            let cleaned = remove_managed_section(&opposite_content, &start_marker, &end_marker);
            opposite_content != cleaned
        } else {
            false
        }
    } else {
        false
    };

    if dry_run {
        let mode_suffix = if local { " (local mode)" } else { "" };
        println!(
            "  {} Would update {} with {} entries{}",
            "→".cyan(),
            display_name,
            entries.len(),
            mode_suffix
        );
        if opposite_needs_cleanup {
            let opposite_name = if local {
                ".gitignore"
            } else {
                ".git/info/exclude"
            };
            println!(
                "  {} Would remove orphaned managed entries from {}",
                "→".cyan(),
                opposite_name
            );
        }
        return Ok(());
    }

    // Optimization: skip write if content is unchanged to avoid unnecessary I/O
    if existing_content == new_content && !opposite_needs_cleanup {
        let mode_suffix = if local { " (local mode)" } else { "" };
        println!(
            "  {} {} is already up to date ({} entries){}",
            "✔".green(),
            display_name,
            entries.len(),
            mode_suffix
        );
        return Ok(());
    }

    if local && let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create directory: {}", parent.display()))?;
    }

    write_gitignore_atomically(&target_path, &new_content, existing_permissions)?;

    let mode_suffix = if local { " (local mode)" } else { "" };
    println!(
        "  {} Updated {} with {} managed entries{}",
        "✔".green(),
        display_name,
        entries.len(),
        mode_suffix
    );

    // Clean up the opposite file if it has managed entries (mode switch)
    if opposite_needs_cleanup && let Some(opposite) = opposite_path {
        let opposite_permissions = reject_gitignore_symlink(&opposite)?;
        let opposite_content = fs::read_to_string(&opposite)
            .with_context(|| format!("Failed to read opposite file: {}", opposite.display()))?;
        let cleaned = remove_managed_section(&opposite_content, &start_marker, &end_marker);
        write_gitignore_atomically(&opposite, &cleaned, opposite_permissions)?;
        let opposite_name = if local {
            ".gitignore"
        } else {
            ".git/info/exclude"
        };
        println!(
            "  {} Cleaned managed entries from {}",
            "✔".green(),
            opposite_name
        );
    }

    Ok(())
}

/// Remove the managed section from .gitignore or .git/info/exclude when management is disabled.
/// Also cleans the opposite file if it contains managed entries (handles mode switches).
pub fn cleanup_gitignore(
    project_root: &Path,
    marker: &str,
    dry_run: bool,
    local: bool,
) -> Result<()> {
    // SECURITY: Same newline guard as update_gitignore so a malicious marker
    // cannot split the marker line and orphan managed content.
    if marker.contains(['\n', '\r']) {
        anyhow::bail!("gitignore marker must not contain newline: {:?}", marker);
    }

    // Determine target path based on local mode
    let (target_path, display_name) = if local {
        let exclude_path = resolve_git_exclude_path(project_root)
            .with_context(|| "Failed to resolve Git exclude path")?;

        match exclude_path {
            Some(path) => (path, ".git/info/exclude"),
            None => {
                anyhow::bail!(
                    "Cannot use local gitignore mode: no Git repository found at {}",
                    project_root.display()
                );
            }
        }
    } else {
        (project_root.join(".gitignore"), ".gitignore")
    };

    let opposite_path = if local {
        Some(project_root.join(".gitignore"))
    } else {
        resolve_direct_git_exclude_path(project_root)?
    };

    let (start_marker, end_marker) = managed_markers(marker);

    // Clean the primary target file
    let existing_permissions = reject_gitignore_symlink(&target_path)?;
    if existing_permissions.is_some() {
        let existing_content = fs::read_to_string(&target_path).with_context(|| {
            format!("Failed to read {}: {}", display_name, target_path.display())
        })?;
        let cleaned_content = remove_managed_section(&existing_content, &start_marker, &end_marker);

        if existing_content != cleaned_content {
            if dry_run {
                let mode_suffix = if local { " (local mode)" } else { "" };
                println!(
                    "  {} Would remove managed {} section{}",
                    "→".cyan(),
                    display_name,
                    mode_suffix
                );
            } else {
                write_gitignore_atomically(&target_path, &cleaned_content, existing_permissions)?;
                let mode_suffix = if local { " (local mode)" } else { "" };
                println!(
                    "  {} Removed managed {} section{}",
                    "✔".green(),
                    display_name,
                    mode_suffix
                );
            }
        }
    }

    // Also clean the opposite file if it contains managed entries (handles mode switches)
    if let Some(opposite_path) = opposite_path {
        let opposite_permissions = reject_gitignore_symlink(&opposite_path)?;
        if opposite_permissions.is_some() {
            let opposite_content = fs::read_to_string(&opposite_path).with_context(|| {
                format!("Failed to read opposite file: {}", opposite_path.display())
            })?;
            let cleaned_opposite =
                remove_managed_section(&opposite_content, &start_marker, &end_marker);

            if opposite_content != cleaned_opposite {
                let opposite_name = if local {
                    ".gitignore"
                } else {
                    ".git/info/exclude"
                };
                if dry_run {
                    println!(
                        "  {} Would remove orphaned managed entries from {}",
                        "→".cyan(),
                        opposite_name
                    );
                } else {
                    write_gitignore_atomically(
                        &opposite_path,
                        &cleaned_opposite,
                        opposite_permissions,
                    )?;
                    println!(
                        "  {} Removed orphaned managed entries from {}",
                        "✔".green(),
                        opposite_name
                    );
                }
            }
        }
    }

    Ok(())
}

fn reject_gitignore_symlink(gitignore_path: &Path) -> Result<Option<fs::Permissions>> {
    match fs::symlink_metadata(gitignore_path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            anyhow::bail!(
                "Refusing to read or write symlinked .gitignore: {}",
                gitignore_path.display()
            );
        }
        Ok(metadata) if metadata.file_type().is_file() => Ok(Some(metadata.permissions())),
        Ok(_) => Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error)
            .with_context(|| format!("Failed to inspect .gitignore: {}", gitignore_path.display())),
    }
}

fn write_gitignore_atomically(
    gitignore_path: &Path,
    content: &str,
    existing_permissions: Option<fs::Permissions>,
) -> Result<()> {
    write_gitignore_atomically_with_hook(gitignore_path, content, existing_permissions, || Ok(()))
}

fn write_gitignore_atomically_with_hook<F>(
    gitignore_path: &Path,
    content: &str,
    existing_permissions: Option<fs::Permissions>,
    before_persist: F,
) -> Result<()>
where
    F: FnOnce() -> Result<()>,
{
    let parent = gitignore_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut builder = tempfile::Builder::new();

    #[cfg(unix)]
    if existing_permissions.is_none() {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o600));
    }

    let mut temporary_file = builder.tempfile_in(parent).with_context(|| {
        format!(
            "Failed to create temporary .gitignore in {}",
            parent.display()
        )
    })?;
    #[cfg(unix)]
    if existing_permissions.is_none() {
        use std::os::unix::fs::PermissionsExt;
        temporary_file
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))
            .context(format!(
                "Failed to restrict new .gitignore permissions for {}",
                gitignore_path.display()
            ))?;
    }
    temporary_file
        .write_all(content.as_bytes())
        .with_context(|| {
            format!(
                "Failed to write temporary .gitignore for {}",
                gitignore_path.display()
            )
        })?;
    if let Some(permissions) = existing_permissions {
        preserve_native_owner_group(gitignore_path, temporary_file.path())?;
        temporary_file
            .as_file()
            .set_permissions(permissions)
            .with_context(|| {
                format!(
                    "Failed to preserve .gitignore permissions for {}",
                    gitignore_path.display()
                )
            })?;
        preserve_native_acl(gitignore_path, temporary_file.path())?;
    }
    temporary_file.as_file().sync_all().with_context(|| {
        format!(
            "Failed to sync temporary .gitignore for {}",
            gitignore_path.display()
        )
    })?;

    before_persist()?;

    temporary_file.persist(gitignore_path).with_context(|| {
        format!(
            "Failed to atomically replace .gitignore: {}",
            gitignore_path.display()
        )
    })?;
    Ok(())
}

#[cfg(unix)]
pub(crate) fn preserve_native_owner_group(source: &Path, destination: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;

    let metadata = fs::symlink_metadata(source).with_context(|| {
        format!(
            "Failed to inspect .gitignore ownership: {}",
            source.display()
        )
    })?;
    if !metadata.file_type().is_file() {
        anyhow::bail!(
            "Refusing to preserve metadata from non-regular .gitignore: {}",
            source.display()
        );
    }
    let staged = fs::symlink_metadata(destination).with_context(|| {
        format!(
            "Failed to inspect staged .gitignore ownership: {}",
            destination.display()
        )
    })?;
    if !staged.file_type().is_file() {
        anyhow::bail!(
            "Refusing to preserve ownership onto non-regular staged .gitignore: {}",
            destination.display()
        );
    }
    if !owner_group_change_needed(metadata.uid(), metadata.gid(), staged.uid(), staged.gid()) {
        return Ok(());
    }

    // If ownership differs and the process cannot preserve it, fail closed.
    // An in-place fallback would give up atomic replacement and mutate every
    // hard link to the original file.
    std::os::unix::fs::chown(destination, Some(metadata.uid()), Some(metadata.gid()))
        .with_context(|| {
            format!(
                "Failed to preserve .gitignore owner/group on staged file: {}",
                destination.display()
            )
        })?;
    let staged = fs::metadata(destination).with_context(|| {
        format!(
            "Failed to verify staged .gitignore ownership: {}",
            destination.display()
        )
    })?;
    anyhow::ensure!(
        staged.uid() == metadata.uid() && staged.gid() == metadata.gid(),
        "Staged .gitignore owner/group does not match the original: {}",
        destination.display()
    );
    Ok(())
}

#[cfg(unix)]
fn owner_group_change_needed(
    source_uid: u32,
    source_gid: u32,
    destination_uid: u32,
    destination_gid: u32,
) -> bool {
    source_uid != destination_uid || source_gid != destination_gid
}

#[cfg(windows)]
pub(crate) fn preserve_native_owner_group(source: &Path, destination: &Path) -> Result<()> {
    crate::mcp::preserve_windows_file_owner_sid(source, destination).with_context(|| {
        format!(
            "Failed to preserve .gitignore owner SID from {} onto {}",
            source.display(),
            destination.display()
        )
    })
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn preserve_native_owner_group(_source: &Path, _destination: &Path) -> Result<()> {
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn preserve_native_acl(source: &Path, destination: &Path) -> Result<()> {
    const POSIX_ACCESS_ACL: &str = "system.posix_acl_access";

    let expected_acl = match xattr::get(source, POSIX_ACCESS_ACL) {
        Ok(acl) => acl,
        Err(error) if is_posix_acl_capability_error(&error) => return Ok(()),
        Err(error) => {
            return Err(error).with_context(|| {
                format!("Failed to read .gitignore POSIX ACL: {}", source.display())
            });
        }
    };
    match &expected_acl {
        Some(acl) => xattr::set(destination, POSIX_ACCESS_ACL, acl).with_context(|| {
            format!(
                "Failed to preserve .gitignore POSIX ACL on staged file: {}",
                destination.display()
            )
        })?,
        None => match xattr::remove(destination, POSIX_ACCESS_ACL) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) if is_posix_acl_capability_error(&error) => return Ok(()),
            Err(error) => {
                return Err(error).with_context(|| {
                    format!(
                        "Failed to remove inherited POSIX ACL from staged .gitignore: {}",
                        destination.display()
                    )
                });
            }
        },
    }
    let actual_acl = match xattr::get(destination, POSIX_ACCESS_ACL) {
        Ok(acl) => acl,
        Err(error) if expected_acl.is_none() && is_posix_acl_capability_error(&error) => {
            return Ok(());
        }
        Err(error) => {
            return Err(error).with_context(|| {
                format!(
                    "Failed to verify staged .gitignore POSIX ACL: {}",
                    destination.display()
                )
            });
        }
    };
    anyhow::ensure!(
        actual_acl == expected_acl,
        "Staged .gitignore POSIX ACL does not match the original: {}",
        destination.display()
    );
    Ok(())
}

#[cfg(target_os = "linux")]
fn is_posix_acl_capability_error(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::Unsupported
        || error.raw_os_error().is_some_and(|code| {
            code == rustix::io::Errno::NOTSUP.raw_os_error()
                || code == rustix::io::Errno::OPNOTSUPP.raw_os_error()
        })
}

#[cfg(any(target_os = "macos", target_os = "freebsd"))]
pub(crate) fn preserve_native_acl(source: &Path, destination: &Path) -> Result<()> {
    let expected_acl = exacl::getfacl(source, None)
        .with_context(|| format!("Failed to read .gitignore ACL: {}", source.display()))?;
    exacl::setfacl(&[destination], &expected_acl, None).with_context(|| {
        format!(
            "Failed to preserve .gitignore ACL on staged file: {}",
            destination.display()
        )
    })?;
    let actual_acl = exacl::getfacl(destination, None).with_context(|| {
        format!(
            "Failed to verify staged .gitignore ACL: {}",
            destination.display()
        )
    })?;
    anyhow::ensure!(
        actual_acl == expected_acl,
        "Staged .gitignore ACL does not match the original: {}",
        destination.display()
    );
    Ok(())
}

#[cfg(windows)]
pub(crate) fn preserve_native_acl(source: &Path, destination: &Path) -> Result<()> {
    crate::mcp::preserve_windows_file_dacl(source, destination)
        .with_context(|| format!("Failed to preserve .gitignore DACL: {}", source.display()))
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "freebsd",
    windows
)))]
pub(crate) fn preserve_native_acl(source: &Path, _destination: &Path) -> Result<()> {
    anyhow::bail!(
        "Native ACL preservation is unsupported for this target; refusing to replace .gitignore: {}",
        source.display()
    )
}

/// Remove the managed section from gitignore content
fn remove_managed_section(content: &str, start_marker: &str, end_marker: &str) -> String {
    let mut result = String::new();
    let mut in_managed_section = false;

    for line in content.lines() {
        if line.trim() == start_marker {
            in_managed_section = true;
            continue;
        }
        if line.trim() == end_marker {
            in_managed_section = false;
            continue;
        }
        if !in_managed_section {
            result.push_str(line);
            result.push('\n');
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    #[cfg(unix)]
    fn owner_group_change_is_skipped_when_staged_metadata_matches() {
        assert!(!owner_group_change_needed(1000, 100, 1000, 100));
        assert!(owner_group_change_needed(1000, 100, 1001, 100));
        assert!(owner_group_change_needed(1000, 100, 1000, 101));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn posix_acl_capability_errors_are_distinguished_from_other_errors() {
        let unsupported =
            std::io::Error::from_raw_os_error(rustix::io::Errno::NOTSUP.raw_os_error());
        let invalid = std::io::Error::from_raw_os_error(22);

        assert!(is_posix_acl_capability_error(&unsupported));
        assert!(!is_posix_acl_capability_error(&invalid));
    }

    // ==========================================================================
    // REMOVE MANAGED SECTION TESTS
    // ==========================================================================

    #[test]
    fn test_remove_managed_section() {
        let content = r#"node_modules/
*.log

# START Test Marker
AGENTS.md
CLAUDE.md
# END Test Marker

dist/
"#;

        let result = remove_managed_section(content, "# START Test Marker", "# END Test Marker");

        assert!(result.contains("node_modules/"));
        assert!(result.contains("dist/"));
        assert!(!result.contains("AGENTS.md"));
        assert!(!result.contains("CLAUDE.md"));
        assert!(!result.contains("Test Marker"));
    }

    #[test]
    fn test_remove_managed_section_not_present() {
        let content = "node_modules/\n*.log\n";
        let result = remove_managed_section(content, "# START Marker", "# END Marker");
        assert_eq!(result, content);
    }

    #[test]
    fn test_remove_managed_section_at_start() {
        let content = r#"# START Marker
managed1
managed2
# END Marker
other_content
"#;

        let result = remove_managed_section(content, "# START Marker", "# END Marker");

        assert!(!result.contains("managed1"));
        assert!(!result.contains("managed2"));
        assert!(result.contains("other_content"));
    }

    #[test]
    fn test_remove_managed_section_at_end() {
        let content = r#"other_content
# START Marker
managed1
managed2
# END Marker
"#;

        let result = remove_managed_section(content, "# START Marker", "# END Marker");

        assert!(result.contains("other_content"));
        assert!(!result.contains("managed1"));
        assert!(!result.contains("managed2"));
    }

    #[test]
    fn test_remove_managed_section_empty_managed() {
        let content = r#"before
# START Marker
# END Marker
after
"#;

        let result = remove_managed_section(content, "# START Marker", "# END Marker");

        assert!(result.contains("before"));
        assert!(result.contains("after"));
        assert!(!result.contains("START Marker"));
        assert!(!result.contains("END Marker"));
    }

    #[test]
    fn test_remove_managed_section_preserves_whitespace() {
        let content = "line1\n\n\nline2\n";
        let result = remove_managed_section(content, "# START", "# END");

        // Should preserve the original content including blank lines
        assert!(result.contains("line1"));
        assert!(result.contains("line2"));
    }

    // ==========================================================================
    // UPDATE GITIGNORE TESTS
    // ==========================================================================

    #[test]
    fn test_update_gitignore_creates_new_file() {
        let temp_dir = TempDir::new().unwrap();

        let entries = vec!["CLAUDE.md".to_string(), "AGENTS.md".to_string()];
        update_gitignore(temp_dir.path(), "AI Agent Symlinks", &entries, false, false).unwrap();

        let gitignore_path = temp_dir.path().join(".gitignore");
        assert!(gitignore_path.exists());

        let content = fs::read_to_string(&gitignore_path).unwrap();
        assert!(content.contains("# START AI Agent Symlinks"));
        assert!(content.contains("# END AI Agent Symlinks"));
        assert!(content.contains("CLAUDE.md"));
        assert!(content.contains("AGENTS.md"));
    }

    #[test]
    fn test_update_gitignore_appends_to_existing() {
        let temp_dir = TempDir::new().unwrap();
        let gitignore_path = temp_dir.path().join(".gitignore");

        // Create existing gitignore
        fs::write(&gitignore_path, "node_modules/\n*.log\n").unwrap();

        let entries = vec!["CLAUDE.md".to_string()];
        update_gitignore(temp_dir.path(), "AI Agent Symlinks", &entries, false, false).unwrap();

        let content = fs::read_to_string(&gitignore_path).unwrap();

        // Original content preserved
        assert!(content.contains("node_modules/"));
        assert!(content.contains("*.log"));

        // New content added
        assert!(content.contains("# START AI Agent Symlinks"));
        assert!(content.contains("CLAUDE.md"));
        assert!(content.contains("# END AI Agent Symlinks"));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn update_gitignore_preserves_existing_posix_acl() {
        use std::os::unix::fs::PermissionsExt;

        let temp_dir = TempDir::new_in(".").unwrap();
        let gitignore_path = temp_dir.path().join(".gitignore");
        fs::write(&gitignore_path, "existing-rule\n").unwrap();
        fs::set_permissions(&gitignore_path, fs::Permissions::from_mode(0o640)).unwrap();
        let mut posix_acl = 2_u32.to_le_bytes().to_vec();
        for (tag, permissions, id) in [
            (0x01_u16, 0x06_u16, u32::MAX), // ACL_USER_OBJ
            (0x02, 0x04, 123_456),          // ACL_USER
            (0x04, 0x04, u32::MAX),         // ACL_GROUP_OBJ
            (0x10, 0x04, u32::MAX),         // ACL_MASK
            (0x20, 0x00, u32::MAX),         // ACL_OTHER
        ] {
            posix_acl.extend_from_slice(&tag.to_le_bytes());
            posix_acl.extend_from_slice(&permissions.to_le_bytes());
            posix_acl.extend_from_slice(&id.to_le_bytes());
        }
        if let Err(error) = xattr::set(&gitignore_path, "system.posix_acl_access", &posix_acl) {
            if matches!(
                error.kind(),
                std::io::ErrorKind::Unsupported | std::io::ErrorKind::InvalidInput
            ) || is_posix_acl_capability_error(&error)
            {
                eprintln!("Skipping POSIX ACL test: filesystem does not support ACLs");
                return;
            }
            panic!("failed to establish test ACL: {error}");
        }
        let original_acl = xattr::get(&gitignore_path, "system.posix_acl_access")
            .unwrap()
            .expect("test ACL must be present");

        update_gitignore(
            temp_dir.path(),
            "AgentSync",
            &["generated.md".to_string()],
            false,
            false,
        )
        .unwrap();

        assert_eq!(
            xattr::get(&gitignore_path, "system.posix_acl_access")
                .unwrap()
                .expect("the ACL must remain present"),
            original_acl,
            "atomic replacement must preserve the original extended ACL"
        );
    }

    #[test]
    fn test_update_gitignore_replaces_existing_section() {
        let temp_dir = TempDir::new().unwrap();
        let gitignore_path = temp_dir.path().join(".gitignore");

        // Create gitignore with existing managed section
        let initial_content = r#"node_modules/

# START Test Marker
OLD_ENTRY.md
# END Test Marker

dist/
"#;
        fs::write(&gitignore_path, initial_content).unwrap();

        let entries = vec!["NEW_ENTRY.md".to_string()];
        update_gitignore(temp_dir.path(), "Test Marker", &entries, false, false).unwrap();

        let content = fs::read_to_string(&gitignore_path).unwrap();

        // Original unmanaged content preserved
        assert!(content.contains("node_modules/"));
        assert!(content.contains("dist/"));

        // Old managed content removed
        assert!(!content.contains("OLD_ENTRY.md"));

        // New managed content added
        assert!(content.contains("NEW_ENTRY.md"));
    }

    #[test]
    fn test_update_gitignore_dry_run() {
        let temp_dir = TempDir::new().unwrap();

        let entries = vec!["CLAUDE.md".to_string()];
        update_gitignore(temp_dir.path(), "AI Agent Symlinks", &entries, true, false).unwrap();

        // File should NOT be created in dry-run mode
        let gitignore_path = temp_dir.path().join(".gitignore");
        assert!(!gitignore_path.exists());
    }

    #[test]
    fn test_update_gitignore_dry_run_does_not_modify_existing() {
        let temp_dir = TempDir::new().unwrap();
        let gitignore_path = temp_dir.path().join(".gitignore");

        let original_content = "node_modules/\n";
        fs::write(&gitignore_path, original_content).unwrap();

        let entries = vec!["CLAUDE.md".to_string()];
        update_gitignore(temp_dir.path(), "AI Agent Symlinks", &entries, true, false).unwrap();

        // Content should NOT be modified
        let content = fs::read_to_string(&gitignore_path).unwrap();
        assert_eq!(content, original_content);
    }

    #[test]
    fn test_update_gitignore_empty_entries() {
        let temp_dir = TempDir::new().unwrap();

        let entries: Vec<String> = vec![];
        update_gitignore(temp_dir.path(), "AI Agent Symlinks", &entries, false, false).unwrap();

        let gitignore_path = temp_dir.path().join(".gitignore");
        let content = fs::read_to_string(&gitignore_path).unwrap();

        // Section should still be created, just empty
        assert!(content.contains("# START AI Agent Symlinks"));
        assert!(content.contains("# END AI Agent Symlinks"));
    }

    #[test]
    fn test_update_gitignore_preserves_trailing_content() {
        let temp_dir = TempDir::new().unwrap();
        let gitignore_path = temp_dir.path().join(".gitignore");

        let initial_content = r#"# START Marker
old_entry
# END Marker
trailing_content
"#;
        fs::write(&gitignore_path, initial_content).unwrap();

        let entries = vec!["new_entry".to_string()];
        update_gitignore(temp_dir.path(), "Marker", &entries, false, false).unwrap();

        let content = fs::read_to_string(&gitignore_path).unwrap();

        assert!(content.contains("trailing_content"));
        assert!(content.contains("new_entry"));
        assert!(!content.contains("old_entry"));
    }

    #[test]
    fn test_update_gitignore_multiple_entries() {
        let temp_dir = TempDir::new().unwrap();

        let entries = vec![
            "entry1.md".to_string(),
            "entry2.md".to_string(),
            "entry3.md".to_string(),
            ".github/copilot-instructions.md".to_string(),
        ];
        update_gitignore(temp_dir.path(), "AI Agent Symlinks", &entries, false, false).unwrap();

        let gitignore_path = temp_dir.path().join(".gitignore");
        let content = fs::read_to_string(&gitignore_path).unwrap();

        for entry in &entries {
            assert!(content.contains(entry), "Should contain entry: {}", entry);
        }
    }

    #[test]
    fn test_update_gitignore_custom_marker() {
        let temp_dir = TempDir::new().unwrap();

        let entries = vec!["test.md".to_string()];
        update_gitignore(temp_dir.path(), "My Custom Marker", &entries, false, false).unwrap();

        let gitignore_path = temp_dir.path().join(".gitignore");
        let content = fs::read_to_string(&gitignore_path).unwrap();

        assert!(content.contains("# START My Custom Marker"));
        assert!(content.contains("# END My Custom Marker"));
    }

    #[test]
    fn test_cleanup_gitignore_removes_matching_managed_block() {
        let temp_dir = TempDir::new().unwrap();
        let gitignore_path = temp_dir.path().join(".gitignore");
        fs::write(
            &gitignore_path,
            "node_modules/\n# START Marker\nmanaged\n# END Marker\ndist/\n",
        )
        .unwrap();

        cleanup_gitignore(temp_dir.path(), "Marker", false, false).unwrap();

        let content = fs::read_to_string(&gitignore_path).unwrap();
        assert_eq!(content, "node_modules/\ndist/\n");
    }

    #[test]
    fn test_cleanup_gitignore_respects_custom_marker() {
        let temp_dir = TempDir::new().unwrap();
        let gitignore_path = temp_dir.path().join(".gitignore");
        fs::write(
            &gitignore_path,
            "# START Default Marker\nkeep\n# END Default Marker\n# START Custom Marker\nremove\n# END Custom Marker\n",
        )
        .unwrap();

        cleanup_gitignore(temp_dir.path(), "Custom Marker", false, false).unwrap();

        let content = fs::read_to_string(&gitignore_path).unwrap();
        assert!(content.contains("# START Default Marker"));
        assert!(content.contains("keep"));
        assert!(!content.contains("Custom Marker"));
        assert!(!content.contains("remove"));
    }

    #[test]
    fn test_cleanup_gitignore_dry_run_does_not_modify_existing() {
        let temp_dir = TempDir::new().unwrap();
        let gitignore_path = temp_dir.path().join(".gitignore");
        let original = "node_modules/\n# START Marker\nmanaged\n# END Marker\n";
        fs::write(&gitignore_path, original).unwrap();

        cleanup_gitignore(temp_dir.path(), "Marker", true, false).unwrap();

        let content = fs::read_to_string(&gitignore_path).unwrap();
        assert_eq!(content, original);
    }

    #[test]
    fn test_cleanup_gitignore_is_noop_when_matching_block_missing() {
        let temp_dir = TempDir::new().unwrap();
        let gitignore_path = temp_dir.path().join(".gitignore");
        let original = "node_modules/\n# START Other\nmanaged\n# END Other\n";
        fs::write(&gitignore_path, original).unwrap();

        cleanup_gitignore(temp_dir.path(), "Marker", false, false).unwrap();

        let content = fs::read_to_string(&gitignore_path).unwrap();
        assert_eq!(content, original);
    }

    // ==========================================================================
    // EDGE CASE TESTS
    // ==========================================================================

    #[test]
    fn test_update_gitignore_with_special_characters_in_entries() {
        let temp_dir = TempDir::new().unwrap();

        let entries = vec![
            ".github/copilot-instructions.md".to_string(),
            "path/with spaces/file.md".to_string(),
            "*.md".to_string(),
        ];
        update_gitignore(temp_dir.path(), "Marker", &entries, false, false).unwrap();

        let gitignore_path = temp_dir.path().join(".gitignore");
        let content = fs::read_to_string(&gitignore_path).unwrap();

        for entry in &entries {
            assert!(content.contains(entry));
        }
    }

    #[test]
    fn test_update_gitignore_idempotent() {
        let temp_dir = TempDir::new().unwrap();

        let entries = vec!["test.md".to_string()];

        // Apply twice
        update_gitignore(temp_dir.path(), "Marker", &entries, false, false).unwrap();
        update_gitignore(temp_dir.path(), "Marker", &entries, false, false).unwrap();

        let gitignore_path = temp_dir.path().join(".gitignore");
        let content = fs::read_to_string(&gitignore_path).unwrap();

        // Should only have one managed section
        let start_count = content.matches("# START Marker").count();
        let end_count = content.matches("# END Marker").count();

        assert_eq!(start_count, 1, "Should have exactly one START marker");
        assert_eq!(end_count, 1, "Should have exactly one END marker");
    }

    #[test]
    fn test_update_gitignore_preserves_mtime_if_unchanged() {
        let temp_dir = TempDir::new().unwrap();
        let gitignore_path = temp_dir.path().join(".gitignore");
        let entries = vec!["test.md".to_string()];

        // Initial update
        update_gitignore(temp_dir.path(), "Marker", &entries, false, false).unwrap();
        let mtime1 = fs::metadata(&gitignore_path).unwrap().modified().unwrap();

        // Small sleep to ensure mtime would change if written
        std::thread::sleep(std::time::Duration::from_millis(20));

        // Second update with same content
        update_gitignore(temp_dir.path(), "Marker", &entries, false, false).unwrap();
        let mtime2 = fs::metadata(&gitignore_path).unwrap().modified().unwrap();

        assert_eq!(
            mtime1, mtime2,
            "Modification time should not change if content is identical"
        );
    }

    #[test]
    fn test_update_gitignore_rejects_newline_in_entries() {
        let temp_dir = TempDir::new().unwrap();
        let entries = vec!["good.md".to_string(), "evil\nINJECTED".to_string()];
        let result = update_gitignore(temp_dir.path(), "Marker", &entries, false, false);
        assert!(
            result.is_err(),
            "newline in gitignore entry must be rejected, got Ok"
        );
    }

    #[test]
    fn test_update_gitignore_rejects_newline_in_marker() {
        let temp_dir = TempDir::new().unwrap();
        let entries = vec!["good.md".to_string()];
        let result = update_gitignore(temp_dir.path(), "Bad\nMarker", &entries, false, false);
        assert!(
            result.is_err(),
            "newline in marker must be rejected, got Ok"
        );
    }

    // =============================================================================
    // Local mode tests (.git/info/exclude)
    // =============================================================================

    /// Helper to create a Git repository for local mode tests
    fn create_git_repo(project_root: &Path) {
        let git_dir = project_root.join(".git");
        fs::create_dir_all(&git_dir).unwrap();
        // Create a minimal .git directory structure
        fs::create_dir_all(git_dir.join("info")).unwrap();
        fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    }

    #[test]
    fn test_update_gitignore_local_creates_exclude_file() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();

        // Create Git repository first
        create_git_repo(project_root);

        let entries = vec!["CLAUDE.md".to_string(), "AGENTS.md".to_string()];

        // Call with local = true
        update_gitignore(project_root, "AI Agent Symlinks", &entries, false, true).unwrap();

        // Should create .git/info/exclude
        let exclude_path = project_root.join(".git").join("info").join("exclude");
        assert!(
            exclude_path.exists(),
            ".git/info/exclude should be created in local mode"
        );

        let content = fs::read_to_string(&exclude_path).unwrap();
        assert!(content.contains("# START AI Agent Symlinks"));
        assert!(content.contains("# END AI Agent Symlinks"));
        assert!(content.contains("CLAUDE.md"));
        assert!(content.contains("AGENTS.md"));

        // Should NOT create .gitignore (separate file in project root)
        let gitignore_path = project_root.join(".gitignore");
        assert!(
            !gitignore_path.exists(),
            ".gitignore should not be created in local mode"
        );
    }

    #[test]
    fn test_update_gitignore_local_appends_to_existing_exclude() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();

        // Create Git repository first
        create_git_repo(project_root);

        // Create existing .git/info/exclude with content
        let exclude_path = project_root.join(".git").join("info").join("exclude");
        fs::write(&exclude_path, "node_modules/\n*.log\n").unwrap();

        let entries = vec!["CLAUDE.md".to_string()];
        update_gitignore(project_root, "AI Agent Symlinks", &entries, false, true).unwrap();

        let content = fs::read_to_string(&exclude_path).unwrap();

        // Original content preserved
        assert!(content.contains("node_modules/"));
        assert!(content.contains("*.log"));

        // New content added
        assert!(content.contains("# START AI Agent Symlinks"));
        assert!(content.contains("CLAUDE.md"));
        assert!(content.contains("# END AI Agent Symlinks"));
    }

    #[test]
    fn test_update_gitignore_local_does_not_modify_gitignore() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();

        // Create Git repository first
        create_git_repo(project_root);

        // Create existing .gitignore
        let gitignore_path = project_root.join(".gitignore");
        fs::write(&gitignore_path, "node_modules/\n").unwrap();

        let entries = vec!["CLAUDE.md".to_string()];
        update_gitignore(project_root, "AI Agent Symlinks", &entries, false, true).unwrap();

        // .gitignore should remain unchanged
        let gitignore_content = fs::read_to_string(&gitignore_path).unwrap();
        assert!(gitignore_content.contains("node_modules/"));
        // Note: update now cleans opposite file, so these assertions change
        assert!(!gitignore_content.contains("CLAUDE.md"));
        assert!(!gitignore_content.contains("AI Agent Symlinks"));
    }

    #[test]
    fn test_cleanup_gitignore_local_cleans_exclude_file() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();

        // Create Git repository first
        create_git_repo(project_root);

        // Create managed content in .git/info/exclude
        let exclude_path = project_root.join(".git").join("info").join("exclude");
        let original =
            "# Existing entry\n# START AI Agent Symlinks\nCLAUDE.md\n# END AI Agent Symlinks\n";
        fs::write(&exclude_path, original).unwrap();

        cleanup_gitignore(project_root, "AI Agent Symlinks", false, true).unwrap();

        let content = fs::read_to_string(&exclude_path).unwrap();

        // Should remove managed section
        assert!(!content.contains("CLAUDE.md"));
        assert!(!content.contains("# START AI Agent Symlinks"));

        // Should preserve original entry
        assert!(content.contains("# Existing entry"));
    }

    #[test]
    fn test_update_gitignore_local_idempotent() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();

        // Create Git repository first
        create_git_repo(project_root);

        let entries = vec!["CLAUDE.md".to_string()];

        // First call
        update_gitignore(project_root, "AI Agent Symlinks", &entries, false, true).unwrap();

        // Second call should be idempotent
        update_gitignore(project_root, "AI Agent Symlinks", &entries, false, true).unwrap();

        let exclude_path = project_root.join(".git").join("info").join("exclude");
        let content = fs::read_to_string(&exclude_path).unwrap();

        // Should have exactly one managed block
        let start_count = content.matches("# START AI Agent Symlinks").count();
        let end_count = content.matches("# END AI Agent Symlinks").count();
        assert_eq!(start_count, 1);
        assert_eq!(end_count, 1);
    }

    #[test]
    fn test_cleanup_gitignore_local_does_not_modify_gitignore() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();

        // Create Git repository first
        create_git_repo(project_root);

        // Create .gitignore with managed content (opposite file)
        let gitignore_path = project_root.join(".gitignore");
        let gitignore_content = "# START AI Agent Symlinks\nCLAUDE.md\n# END AI Agent Symlinks\n";
        fs::write(&gitignore_path, gitignore_content).unwrap();

        // Cleanup in local mode should clean .git/info/exclude AND the opposite .gitignore
        cleanup_gitignore(project_root, "AI Agent Symlinks", false, true).unwrap();

        // .gitignore should have the managed section removed (cleanup now cleans opposite file)
        let content = fs::read_to_string(&gitignore_path).unwrap();
        assert!(
            !content.contains("# START AI Agent Symlinks"),
            "Opposite file should have managed section removed"
        );
    }

    #[test]
    #[cfg(unix)]
    fn update_gitignore_rejects_symlink_without_modifying_target() {
        use std::os::unix::fs::symlink;

        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path().join("project");
        fs::create_dir_all(&project_root).unwrap();
        let external = temp_dir.path().join("external.gitignore");
        let original = "# START AgentSync\nmanaged-entry\n# END AgentSync\n";
        fs::write(&external, original).unwrap();
        symlink(&external, project_root.join(".gitignore")).unwrap();

        let error = update_gitignore(
            &project_root,
            "AgentSync",
            &["new-entry".to_string()],
            false,
            false,
        )
        .expect_err("symlinked .gitignore must be rejected");
        assert!(format!("{error:#}").contains(".gitignore"));
        assert_eq!(fs::read_to_string(&external).unwrap(), original);
    }

    #[test]
    #[cfg(unix)]
    fn cleanup_gitignore_rejects_symlink_without_modifying_target() {
        use std::os::unix::fs::symlink;

        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path().join("project");
        fs::create_dir_all(&project_root).unwrap();
        let external = temp_dir.path().join("external.gitignore");
        let original = "# START AgentSync\nmanaged-entry\n# END AgentSync\n";
        fs::write(&external, original).unwrap();
        symlink(&external, project_root.join(".gitignore")).unwrap();

        let error = cleanup_gitignore(&project_root, "AgentSync", false, false)
            .expect_err("symlinked .gitignore must be rejected");
        assert!(format!("{error:#}").contains(".gitignore"));
        assert_eq!(fs::read_to_string(&external).unwrap(), original);
    }

    #[test]
    #[cfg(unix)]
    fn atomic_gitignore_write_replaces_symlink_at_persist_boundary() {
        use std::os::unix::fs::symlink;

        let temp_dir = TempDir::new().unwrap();
        let gitignore_path = temp_dir.path().join(".gitignore");
        let external = temp_dir.path().join("external.gitignore");
        let external_original = "external content must remain unchanged\n";
        let intended_content = "new managed gitignore content\n";
        fs::write(&gitignore_path, "old .gitignore content\n").unwrap();
        fs::write(&external, external_original).unwrap();
        let existing_permissions = fs::symlink_metadata(&gitignore_path).unwrap().permissions();

        write_gitignore_atomically_with_hook(
            &gitignore_path,
            intended_content,
            Some(existing_permissions),
            || {
                fs::remove_file(&gitignore_path)
                    .unwrap_or_else(|error| panic!("failed to remove old .gitignore: {error}"));
                symlink(&external, &gitignore_path).unwrap_or_else(|error| {
                    panic!("failed to arrange final-boundary symlink: {error}")
                });
                Ok(())
            },
        )
        .unwrap();

        assert_eq!(fs::read_to_string(&external).unwrap(), external_original);
        assert_eq!(
            fs::read_to_string(&gitignore_path).unwrap(),
            intended_content
        );
        assert!(
            !fs::symlink_metadata(&gitignore_path)
                .unwrap()
                .file_type()
                .is_symlink(),
            "atomic replacement should replace the swapped-in symlink path"
        );
    }

    #[test]
    #[cfg(unix)]
    fn update_and_cleanup_gitignore_preserve_regular_file_permissions() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let temp_dir = TempDir::new().unwrap();
        let gitignore_path = temp_dir.path().join(".gitignore");
        fs::write(&gitignore_path, "# START Marker\nold-entry\n# END Marker\n").unwrap();
        fs::set_permissions(&gitignore_path, fs::Permissions::from_mode(0o640)).unwrap();
        let original_metadata = fs::metadata(&gitignore_path).unwrap();
        let original_uid = original_metadata.uid();
        let original_gid = original_metadata.gid();

        update_gitignore(
            temp_dir.path(),
            "Marker",
            &["new-entry".to_string()],
            false,
            false,
        )
        .unwrap();
        let metadata = fs::metadata(&gitignore_path).unwrap();
        assert_eq!(metadata.permissions().mode() & 0o777, 0o640);
        assert_eq!(metadata.uid(), original_uid);
        assert_eq!(metadata.gid(), original_gid);

        cleanup_gitignore(temp_dir.path(), "Marker", false, false).unwrap();
        let metadata = fs::metadata(&gitignore_path).unwrap();
        assert_eq!(metadata.permissions().mode() & 0o777, 0o640);
        assert_eq!(metadata.uid(), original_uid);
        assert_eq!(metadata.gid(), original_gid);
    }

    #[test]
    #[cfg(windows)]
    fn update_gitignore_preserves_restricted_windows_dacl() {
        let temp_dir = TempDir::new().unwrap();
        let gitignore_path = temp_dir.path().join(".gitignore");
        fs::write(&gitignore_path, "old-entry\n").unwrap();
        crate::mcp::set_restricted_permissions(&gitignore_path).unwrap();

        update_gitignore(
            temp_dir.path(),
            "AgentSync",
            &["new-entry".to_string()],
            false,
            false,
        )
        .unwrap();

        crate::mcp::verify_restricted_permissions(&gitignore_path).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn update_gitignore_preserves_existing_mode_and_restricts_new_file() {
        use std::os::unix::fs::PermissionsExt;
        use std::process::Command;

        const CHILD_PATH_ENV: &str = "AGENTSYNC_GITIGNORE_UMASK_TEST_PATH";

        if let Some(path) = std::env::var_os(CHILD_PATH_ENV) {
            // SAFETY: This subprocess runs only this test, so changing its process umask
            // cannot affect other test threads or processes.
            let previous_umask = unsafe { umask(0o777) };

            let project_root = Path::new(&path);
            update_gitignore(
                project_root,
                "Marker",
                &["new-entry".to_string()],
                false,
                false,
            )
            .unwrap();
            let gitignore_path = project_root.join(".gitignore");
            assert_eq!(
                fs::metadata(&gitignore_path).unwrap().permissions().mode() & 0o777,
                0o644,
                ".gitignore mode should be restored exactly despite umask 0777"
            );

            let new_project_root = project_root.join("new-file-project");
            fs::create_dir(&new_project_root).unwrap();
            fs::set_permissions(&new_project_root, fs::Permissions::from_mode(0o700)).unwrap();
            update_gitignore(
                &new_project_root,
                "Marker",
                &["new-entry".to_string()],
                false,
                false,
            )
            .unwrap();
            assert_eq!(
                fs::metadata(new_project_root.join(".gitignore"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600,
                "new .gitignore should be exactly owner-only even with umask 0777"
            );
            // SAFETY: Restore this subprocess's original umask before the coverage runtime
            // writes its profile file on process exit.
            unsafe {
                umask(previous_umask);
            }
            return;
        }

        let temp_dir = TempDir::new().unwrap();
        let gitignore_path = temp_dir.path().join(".gitignore");
        fs::write(&gitignore_path, "# START Marker\nold-entry\n# END Marker\n").unwrap();
        fs::set_permissions(&gitignore_path, fs::Permissions::from_mode(0o644)).unwrap();

        let test_name = std::thread::current().name().unwrap().to_owned();
        let output = Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg(test_name)
            .arg("--nocapture")
            .env(CHILD_PATH_ENV, temp_dir.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "isolated umask test subprocess failed\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[cfg(unix)]
    unsafe extern "C" {
        fn umask(mask: u32) -> u32;
    }

    // =============================================================================
    // Local mode path validation & security regression tests
    // =============================================================================

    #[test]
    fn local_mode_rejects_relative_gitdir_traversal() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path().join("project");
        let outside_probe = temp_dir.path().join("outside-probe");
        fs::create_dir_all(&project_root).unwrap();
        fs::write(project_root.join(".git"), "gitdir: ../outside-probe\n").unwrap();

        let err = update_gitignore(
            &project_root,
            "AgentSync",
            &["CLAUDE.md".to_string()],
            false,
            true,
        )
        .expect_err("relative gitdir traversal to non-Git directory must fail");
        assert!(format!("{err:#}").contains("Git directory"));
        assert!(!outside_probe.exists());

        // Even if the target directory and info/exclude already exist without Git metadata,
        // cleanup must also fail closed without touching the file.
        let outside_exclude = outside_probe.join("info").join("exclude");
        fs::create_dir_all(outside_exclude.parent().unwrap()).unwrap();
        let original = "# START AgentSync\nCLAUDE.md\n# END AgentSync\n";
        fs::write(&outside_exclude, original).unwrap();

        cleanup_gitignore(&project_root, "AgentSync", false, true)
            .expect_err("cleanup must reject non-Git gitdir target");
        assert_eq!(fs::read_to_string(&outside_exclude).unwrap(), original);
    }

    #[test]
    fn local_mode_rejects_absolute_commondir_redirect_to_non_git_dir() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path().join("project");
        let fake_gitdir = project_root.join("fake-gitdir");
        let outside_commondir = temp_dir.path().join("outside-commondir");
        fs::create_dir_all(&fake_gitdir).unwrap();
        fs::create_dir_all(&outside_commondir).unwrap();
        fs::write(project_root.join(".git"), "gitdir: fake-gitdir\n").unwrap();
        fs::write(
            fake_gitdir.join("commondir"),
            format!("{}\n", outside_commondir.display()),
        )
        .unwrap();

        // Fails first because fake-gitdir lacks HEAD
        update_gitignore(
            &project_root,
            "AgentSync",
            &["CLAUDE.md".to_string()],
            false,
            true,
        )
        .expect_err("fake-gitdir without HEAD must fail");
        assert!(!outside_commondir.join("info").exists());

        // Even with a fake HEAD in fake-gitdir, outside_commondir lacks Git metadata
        fs::write(fake_gitdir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        update_gitignore(
            &project_root,
            "AgentSync",
            &["CLAUDE.md".to_string()],
            false,
            true,
        )
        .expect_err("commondir pointing to non-Git directory must fail");
        assert!(!outside_commondir.join("info").exists());
    }

    #[test]
    fn local_mode_rejects_empty_and_nul_commondir_and_gitdir() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path().join("project");
        let gitdir = project_root.join("wt-gitdir");
        fs::create_dir_all(&gitdir).unwrap();
        fs::write(gitdir.join("HEAD"), "ref: refs/heads/main\n").unwrap();

        // Empty gitdir
        fs::write(project_root.join(".git"), "gitdir:   \n").unwrap();
        assert!(resolve_git_exclude_path(&project_root).is_err());

        // NUL in gitdir
        fs::write(project_root.join(".git"), "gitdir: wt-gitdir\0extra\n").unwrap();
        assert!(resolve_git_exclude_path(&project_root).is_err());

        // Valid gitdir pointing to empty commondir
        fs::write(project_root.join(".git"), "gitdir: wt-gitdir\n").unwrap();
        fs::write(gitdir.join("commondir"), "   \n").unwrap();
        assert!(resolve_git_exclude_path(&project_root).is_err());

        // NUL in commondir
        fs::write(gitdir.join("commondir"), "..\0/bad\n").unwrap();
        assert!(resolve_git_exclude_path(&project_root).is_err());
    }

    #[test]
    fn local_mode_dry_run_does_not_create_info_directory() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();
        let git_dir = project_root.join(".git");
        fs::create_dir_all(&git_dir).unwrap();
        fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();

        assert!(!git_dir.join("info").exists());
        update_gitignore(
            project_root,
            "AgentSync",
            &["CLAUDE.md".to_string()],
            true,
            true,
        )
        .unwrap();
        assert!(
            !git_dir.join("info").exists(),
            "dry_run must not create .git/info directory on disk"
        );
    }

    #[test]
    fn local_mode_supports_valid_git_worktree_layout() {
        let temp_dir = TempDir::new().unwrap();
        let main_git = temp_dir.path().join("main-repo").join(".git");
        let worktree_gitdir = main_git.join("worktrees").join("feature");
        let worktree_root = temp_dir.path().join("feature-worktree");

        fs::create_dir_all(main_git.join("objects")).unwrap();
        fs::create_dir_all(main_git.join("refs")).unwrap();
        fs::write(main_git.join("HEAD"), "ref: refs/heads/main\n").unwrap();

        fs::create_dir_all(&worktree_gitdir).unwrap();
        fs::write(worktree_gitdir.join("HEAD"), "ref: refs/heads/feature\n").unwrap();
        fs::write(worktree_gitdir.join("commondir"), "../..\n").unwrap();

        fs::create_dir_all(&worktree_root).unwrap();
        fs::write(
            worktree_root.join(".git"),
            format!("gitdir: {}\n", worktree_gitdir.display()),
        )
        .unwrap();

        update_gitignore(
            &worktree_root,
            "AgentSync",
            &["CLAUDE.md".to_string()],
            false,
            true,
        )
        .unwrap();

        let exclude_path = main_git.join("info").join("exclude");
        assert!(exclude_path.exists());
        let content = fs::read_to_string(&exclude_path).unwrap();
        assert!(content.contains("CLAUDE.md"));

        cleanup_gitignore(&worktree_root, "AgentSync", false, true).unwrap();
        let cleaned = fs::read_to_string(&exclude_path).unwrap();
        assert!(!cleaned.contains("CLAUDE.md"));
    }

    #[test]
    fn local_mode_supports_valid_git_submodule_layout() {
        let temp_dir = TempDir::new().unwrap();
        let repo_root = temp_dir.path().join("superproject");
        let module_gitdir = repo_root.join(".git").join("modules").join("sub");
        let submodule_root = repo_root.join("sub");

        fs::create_dir_all(module_gitdir.join("objects")).unwrap();
        fs::create_dir_all(module_gitdir.join("refs")).unwrap();
        fs::write(module_gitdir.join("HEAD"), "ref: refs/heads/main\n").unwrap();

        fs::create_dir_all(&submodule_root).unwrap();
        fs::write(submodule_root.join(".git"), "gitdir: ../.git/modules/sub\n").unwrap();

        update_gitignore(
            &submodule_root,
            "AgentSync",
            &["CLAUDE.md".to_string()],
            false,
            true,
        )
        .unwrap();

        let exclude_path = module_gitdir.join("info").join("exclude");
        assert!(exclude_path.exists());
        let content = fs::read_to_string(&exclude_path).unwrap();
        assert!(content.contains("CLAUDE.md"));
    }

    #[test]
    #[cfg(unix)]
    fn local_mode_rejects_symlinked_git_and_info_directories() {
        use std::os::unix::fs::symlink;

        let temp_dir = TempDir::new().unwrap();
        let real_git = temp_dir.path().join("real-git");
        fs::create_dir_all(real_git.join("objects")).unwrap();
        fs::create_dir_all(real_git.join("refs")).unwrap();
        fs::write(real_git.join("HEAD"), "ref: refs/heads/main\n").unwrap();

        // Case 1: symlinked .git entry
        let project1 = temp_dir.path().join("project1");
        fs::create_dir_all(&project1).unwrap();
        symlink(&real_git, project1.join(".git")).unwrap();
        let err = update_gitignore(
            &project1,
            "AgentSync",
            &["CLAUDE.md".to_string()],
            false,
            true,
        )
        .expect_err("symlinked .git must be rejected");
        assert!(format!("{err:#}").contains("symlinked .git"));
        assert!(!real_git.join("info").exists());

        // Case 2: symlinked info directory inside real .git
        let project2 = temp_dir.path().join("project2");
        let outside_info = temp_dir.path().join("outside-info");
        fs::create_dir_all(&outside_info).unwrap();
        fs::create_dir_all(project2.join(".git")).unwrap();
        fs::write(project2.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
        symlink(&outside_info, project2.join(".git").join("info")).unwrap();
        let err = update_gitignore(
            &project2,
            "AgentSync",
            &["CLAUDE.md".to_string()],
            false,
            true,
        )
        .expect_err("symlinked .git/info must be rejected");
        assert!(format!("{err:#}").contains("symlinked Git info"));
        assert!(!outside_info.join("exclude").exists());

        // Case 3: .git file pointing to a symlinked gitdir (with trailing slash)
        let project3 = temp_dir.path().join("project3");
        fs::create_dir_all(&project3).unwrap();
        let symlinked_gitdir = temp_dir.path().join("symlink-gitdir");
        symlink(&real_git, &symlinked_gitdir).unwrap();
        fs::write(
            project3.join(".git"),
            format!("gitdir: {}/\n", symlinked_gitdir.display()),
        )
        .unwrap();
        update_gitignore(
            &project3,
            "AgentSync",
            &["CLAUDE.md".to_string()],
            false,
            true,
        )
        .expect_err("symlinked gitdir target with trailing slash must be rejected");
        assert!(!real_git.join("info").exists());

        // Case 4: symlinked commondir file
        let project4 = temp_dir.path().join("project4");
        let wt_gitdir = project4.join("wt-gitdir");
        let external_commondir = temp_dir.path().join("external-commondir");
        fs::create_dir_all(&wt_gitdir).unwrap();
        fs::write(wt_gitdir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(&external_commondir, format!("{}\n", real_git.display())).unwrap();
        symlink(&external_commondir, wt_gitdir.join("commondir")).unwrap();
        fs::write(project4.join(".git"), "gitdir: wt-gitdir\n").unwrap();
        update_gitignore(
            &project4,
            "AgentSync",
            &["CLAUDE.md".to_string()],
            false,
            true,
        )
        .expect_err("symlinked commondir file must be rejected");
        assert!(!real_git.join("info").exists());
    }

    #[test]
    #[cfg(unix)]
    fn non_local_mode_rejects_symlinked_git_and_info_for_opposite_cleanup() {
        use std::os::unix::fs::symlink;

        let temp_dir = TempDir::new().unwrap();
        let outside_git = temp_dir.path().join("outside-git");
        let outside_exclude = outside_git.join("info").join("exclude");
        fs::create_dir_all(outside_exclude.parent().unwrap()).unwrap();
        let original = "# START AgentSync\nCLAUDE.md\n# END AgentSync\n";
        fs::write(&outside_exclude, original).unwrap();

        // Case 1: symlinked .git when local = false
        let project1 = temp_dir.path().join("project1");
        fs::create_dir_all(&project1).unwrap();
        symlink(&outside_git, project1.join(".git")).unwrap();

        update_gitignore(
            &project1,
            "AgentSync",
            &["CLAUDE.md".to_string()],
            false,
            false,
        )
        .expect_err("update_gitignore must reject symlinked .git during opposite-file check");
        assert_eq!(fs::read_to_string(&outside_exclude).unwrap(), original);

        cleanup_gitignore(&project1, "AgentSync", false, false)
            .expect_err("cleanup_gitignore must reject symlinked .git during opposite-file check");
        assert_eq!(fs::read_to_string(&outside_exclude).unwrap(), original);

        // Case 2: symlinked .git/info when local = false
        let project2 = temp_dir.path().join("project2");
        fs::create_dir_all(project2.join(".git")).unwrap();
        symlink(outside_git.join("info"), project2.join(".git").join("info")).unwrap();

        update_gitignore(
            &project2,
            "AgentSync",
            &["CLAUDE.md".to_string()],
            false,
            false,
        )
        .expect_err("update_gitignore must reject symlinked .git/info during opposite-file check");
        assert_eq!(fs::read_to_string(&outside_exclude).unwrap(), original);

        cleanup_gitignore(&project2, "AgentSync", false, false).expect_err(
            "cleanup_gitignore must reject symlinked .git/info during opposite-file check",
        );
        assert_eq!(fs::read_to_string(&outside_exclude).unwrap(), original);
    }
}
