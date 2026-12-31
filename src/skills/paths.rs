//! Path containment and symlink rejection helpers for skill operations.

use anyhow::{Context, Result};
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

/// Reject a path if `symlink_metadata` reports it is a symbolic link (including dangling symlinks).
pub fn reject_symlink(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() {
                anyhow::bail!("Refusing to follow symbolic link: {}", path.display());
            }
            Ok(())
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err).with_context(|| format!("Failed to inspect path: {}", path.display())),
    }
}

/// Validate that `target` stays within `project_root` and that no existing component
/// strictly below `project_root` is a symbolic link (including dangling symlinks).
pub fn validate_path_within_project_root(project_root: &Path, target: &Path) -> Result<PathBuf> {
    let relative = if project_root.as_os_str().is_empty() {
        target
    } else {
        target.strip_prefix(project_root).map_err(|_| {
            anyhow::anyhow!(
                "Path resolves outside project root: {} (root: {})",
                target.display(),
                project_root.display()
            )
        })?
    };

    let mut current = project_root.to_path_buf();
    let mut missing_ancestor = false;
    for component in relative.components() {
        match component {
            Component::Normal(part) => {
                current.push(part);
                if !missing_ancestor {
                    match fs::symlink_metadata(&current) {
                        Ok(metadata) => {
                            if metadata.file_type().is_symlink() {
                                anyhow::bail!(
                                    "Refusing to follow symbolic link: {}",
                                    current.display()
                                );
                            }
                        }
                        Err(err) if err.kind() == ErrorKind::NotFound => {
                            missing_ancestor = true;
                        }
                        Err(err) => {
                            return Err(err).with_context(|| {
                                format!("Failed to inspect path: {}", current.display())
                            });
                        }
                    }
                }
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                anyhow::bail!("Path resolves outside project root: {}", target.display());
            }
        }
    }

    let root_for_canonical = if project_root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        project_root
    };
    let canonical_project_root = fs::canonicalize(root_for_canonical).with_context(|| {
        format!(
            "Failed to canonicalize project root: {}",
            root_for_canonical.display()
        )
    })?;

    let existing_ancestor = find_nearest_existing_ancestor(target).with_context(|| {
        format!(
            "Failed to resolve path within project root: {}",
            target.display()
        )
    })?;
    let ancestor_for_canonical = if existing_ancestor.as_os_str().is_empty() {
        Path::new(".")
    } else {
        existing_ancestor
    };
    let canonical_ancestor = fs::canonicalize(ancestor_for_canonical).with_context(|| {
        format!(
            "Failed to canonicalize path ancestor: {}",
            ancestor_for_canonical.display()
        )
    })?;

    if !canonical_ancestor.starts_with(&canonical_project_root) {
        anyhow::bail!("Path resolves outside project root: {}", target.display());
    }

    Ok(target.to_path_buf())
}

/// Validate `project_root/.agents/skills` before creating or mutating skill files.
pub fn validate_skill_target_root(project_root: &Path) -> Result<PathBuf> {
    let target_root = project_root.join(".agents").join("skills");
    validate_path_within_project_root(project_root, &target_root)
}

/// Validate a skill target path (`target_root` itself or a child like `<skill_id>`,
/// `<skill_id>.backup`, `<skill_id>.bak`, or `registry.json`).
///
/// When `target_root` ends with `.agents/skills`, this also validates `.agents`,
/// `.agents/skills`, and canonical containment within the inferred `project_root`.
pub fn validate_skill_target_path(target_root: &Path, target: &Path) -> Result<()> {
    if let Some(inferred_root) = infer_project_root_from_target_root(target_root) {
        validate_path_within_project_root(&inferred_root, target)?;
    }

    reject_symlink(target_root)?;

    let relative = target.strip_prefix(target_root).map_err(|_| {
        anyhow::anyhow!(
            "Path resolves outside skill target root: {} (root: {})",
            target.display(),
            target_root.display()
        )
    })?;

    let mut current = target_root.to_path_buf();
    let mut missing_ancestor = false;
    for component in relative.components() {
        match component {
            Component::Normal(part) => {
                current.push(part);
                if !missing_ancestor {
                    match fs::symlink_metadata(&current) {
                        Ok(metadata) => {
                            if metadata.file_type().is_symlink() {
                                anyhow::bail!(
                                    "Refusing to follow symbolic link: {}",
                                    current.display()
                                );
                            }
                        }
                        Err(err) if err.kind() == ErrorKind::NotFound => {
                            missing_ancestor = true;
                        }
                        Err(err) => {
                            return Err(err).with_context(|| {
                                format!("Failed to inspect path: {}", current.display())
                            });
                        }
                    }
                }
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                anyhow::bail!(
                    "Path resolves outside skill target root: {}",
                    target.display()
                );
            }
        }
    }

    if fs::symlink_metadata(target_root).is_ok() {
        let canonical_target_root = fs::canonicalize(target_root).with_context(|| {
            format!(
                "Failed to canonicalize skill target root: {}",
                target_root.display()
            )
        })?;
        let existing_ancestor = find_nearest_existing_ancestor(target).with_context(|| {
            format!(
                "Failed to resolve path within skill target root: {}",
                target.display()
            )
        })?;
        let canonical_ancestor = fs::canonicalize(existing_ancestor).with_context(|| {
            format!(
                "Failed to canonicalize path ancestor: {}",
                existing_ancestor.display()
            )
        })?;
        if !canonical_ancestor.starts_with(&canonical_target_root) {
            anyhow::bail!(
                "Path resolves outside skill target root: {}",
                target.display()
            );
        }
    }

    Ok(())
}

/// Validate a `registry.json` path and its parent skill directory hierarchy.
pub fn validate_registry_file_path(registry_path: &Path) -> Result<()> {
    anyhow::ensure!(
        !registry_path.as_os_str().is_empty(),
        "Registry path must not be empty"
    );

    if let Some(parent) = registry_path.parent()
        && !parent.as_os_str().is_empty()
    {
        validate_skill_target_path(parent, registry_path)?;
    } else {
        reject_symlink(registry_path)?;
    }

    Ok(())
}

fn infer_project_root_from_target_root(target_root: &Path) -> Option<PathBuf> {
    if target_root.file_name() != Some(OsStr::new("skills")) {
        return None;
    }
    let agents_dir = target_root.parent()?;
    if agents_dir.file_name() != Some(OsStr::new(".agents")) {
        return None;
    }
    let project_root = agents_dir.parent()?;
    Some(project_root.to_path_buf())
}

fn find_nearest_existing_ancestor(path: &Path) -> Option<&Path> {
    path.ancestors().find(|ancestor| {
        if ancestor.as_os_str().is_empty() {
            Path::new(".").symlink_metadata().is_ok()
        } else {
            fs::symlink_metadata(ancestor).is_ok()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn validate_skill_target_root_accepts_nonexistent_agents_dir() {
        let project = TempDir::new().unwrap();
        let target_root = validate_skill_target_root(project.path()).unwrap();
        assert_eq!(target_root, project.path().join(".agents").join("skills"));
    }

    #[test]
    fn validate_skill_target_root_accepts_real_directories() {
        let project = TempDir::new().unwrap();
        let skills_dir = project.path().join(".agents").join("skills");
        fs::create_dir_all(&skills_dir).unwrap();

        let validated = validate_skill_target_root(project.path()).unwrap();
        assert_eq!(validated, skills_dir);
    }

    #[test]
    fn validate_path_rejects_parent_dir_traversal() {
        let project = TempDir::new().unwrap();
        let bad = project.path().join(".agents/skills/../../outside");
        assert!(validate_path_within_project_root(project.path(), &bad).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn validate_skill_target_root_rejects_symlink_at_agents() {
        use std::os::unix::fs::symlink;

        let project = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        symlink(outside.path(), project.path().join(".agents")).unwrap();

        let err = validate_skill_target_root(project.path()).unwrap_err();
        assert!(err.to_string().contains("symbolic link"));
    }

    #[cfg(unix)]
    #[test]
    fn validate_skill_target_root_rejects_symlink_at_skills() {
        use std::os::unix::fs::symlink;

        let project = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        fs::create_dir_all(project.path().join(".agents")).unwrap();
        symlink(outside.path(), project.path().join(".agents/skills")).unwrap();

        let err = validate_skill_target_root(project.path()).unwrap_err();
        assert!(err.to_string().contains("symbolic link"));
    }

    #[cfg(unix)]
    #[test]
    fn validate_skill_target_root_rejects_dangling_symlink_at_skills() {
        use std::os::unix::fs::symlink;

        let project = TempDir::new().unwrap();
        fs::create_dir_all(project.path().join(".agents")).unwrap();
        symlink(
            project.path().join("../does-not-exist"),
            project.path().join(".agents/skills"),
        )
        .unwrap();

        let err = validate_skill_target_root(project.path()).unwrap_err();
        assert!(err.to_string().contains("symbolic link"));
    }

    #[cfg(unix)]
    #[test]
    fn validate_skill_target_path_rejects_dangling_symlink_leaf() {
        use std::os::unix::fs::symlink;

        let project = TempDir::new().unwrap();
        let target_root = project.path().join(".agents/skills");
        fs::create_dir_all(&target_root).unwrap();
        let registry_path = target_root.join("registry.json");
        symlink(
            project.path().join("../missing-registry.json"),
            &registry_path,
        )
        .unwrap();

        let err = validate_registry_file_path(&registry_path).unwrap_err();
        assert!(err.to_string().contains("symbolic link"));
    }
}
