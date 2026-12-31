use std::fs;
use std::path::{Component, Path};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SkillUninstallError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Registry error: {0}")]
    Registry(String),
    #[error("Skill not found: {0}")]
    NotFound(String),
    #[error("Validation error: {0}")]
    Validation(String),
}

/// Uninstall a skill by removing its directory and registry entry.
///
/// # Arguments
/// * `skill_id` - The identifier of the skill to uninstall
/// * `target_root` - The root directory where skills are installed (e.g., `.agents/skills`)
///
/// # Returns
/// * `Ok(())` if the skill was successfully uninstalled
/// * `Err(SkillUninstallError)` if the skill was not found or an error occurred
pub fn uninstall_skill(skill_id: &str, target_root: &Path) -> Result<(), SkillUninstallError> {
    // Validate skill_id to prevent path traversal
    // Check for empty string and path separators
    if skill_id.is_empty() {
        return Err(SkillUninstallError::Validation(
            "Invalid skill ID: must not be empty".to_string(),
        ));
    }

    if skill_id.contains('/') || skill_id.contains('\\') {
        return Err(SkillUninstallError::Validation(
            "Invalid skill ID: must not contain path separators".to_string(),
        ));
    }

    // Check for . and .. using Path components
    let path = Path::new(skill_id);
    let mut normal_count = 0;
    for component in path.components() {
        match component {
            Component::Normal(_) => normal_count += 1,
            Component::CurDir | Component::ParentDir => {
                return Err(SkillUninstallError::Validation(
                    "Invalid skill ID: must not be '.' or '..'".to_string(),
                ));
            }
            _ => {
                return Err(SkillUninstallError::Validation(
                    "Invalid skill ID: contains invalid path component".to_string(),
                ));
            }
        }
    }

    if normal_count != 1 {
        return Err(SkillUninstallError::Validation(
            "Invalid skill ID: must be a single path segment".to_string(),
        ));
    }

    let skill_dir = target_root.join(skill_id);
    let registry_path = target_root.join("registry.json");

    crate::skills::paths::validate_skill_target_path(target_root, &skill_dir)
        .map_err(|e| SkillUninstallError::Validation(e.to_string()))?;
    crate::skills::paths::validate_skill_target_path(target_root, &registry_path)
        .map_err(|e| SkillUninstallError::Validation(e.to_string()))?;

    // Check if the skill directory exists
    if !skill_dir.exists() {
        return Err(SkillUninstallError::NotFound(skill_id.to_string()));
    }

    // First, update the registry to remove the entry via a read-modify-write.
    // This is not atomic and has no file locking—use a lock or transactional
    // mechanism if concurrent access must be handled.
    if registry_path.exists() {
        remove_registry_entry(&registry_path, skill_id)?;
    }

    // Re-validate immediately before destructive removal
    crate::skills::paths::validate_skill_target_path(target_root, &skill_dir)
        .map_err(|e| SkillUninstallError::Validation(e.to_string()))?;

    // Then remove the skill directory
    if let Err(e) = fs::remove_dir_all(&skill_dir) {
        tracing::warn!(
            skill_id = %skill_id,
            error = %e,
            "Registry was updated but failed to remove skill directory"
        );
        return Err(SkillUninstallError::Io(e));
    }

    Ok(())
}

/// Remove a skill entry from the registry.
/// Only rewrites the registry file if the skill_id was actually present.
fn remove_registry_entry(registry_path: &Path, skill_id: &str) -> Result<(), SkillUninstallError> {
    use crate::skills::registry::{Registry, read_registry, write_registry_atomic};

    crate::skills::paths::validate_registry_file_path(registry_path)
        .map_err(|e| SkillUninstallError::Validation(e.to_string()))?;

    let mut reg: Registry =
        read_registry(registry_path).map_err(|e| SkillUninstallError::Registry(e.to_string()))?;

    if let Some(ref mut skills) = reg.skills {
        // Only proceed if the skill_id is actually present
        if skills.remove(skill_id).is_some() {
            reg.last_updated = Some(chrono::Utc::now().to_rfc3339());

            let body = serde_json::to_string_pretty(&reg)
                .map_err(|e| SkillUninstallError::Registry(e.to_string()))?;
            write_registry_atomic(registry_path, &body)
                .map_err(|e| SkillUninstallError::Registry(e.to_string()))?;
        }
        // If skill_id wasn't present, return Ok without writing
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_uninstall_skill_success() {
        let temp_dir = TempDir::new().unwrap();
        let target_root = temp_dir.path();

        // Create a mock skill directory
        let skill_dir = target_root.join("test-skill");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(skill_dir.join("SKILL.md"), "# Test Skill").unwrap();

        // Create a mock registry
        let registry_path = target_root.join("registry.json");
        let registry_content = r#"{
            "schemaVersion": 1,
            "skills": {
                "test-skill": {
                    "name": "Test Skill",
                    "version": "1.0.0"
                }
            }
        }"#;
        fs::write(&registry_path, registry_content).unwrap();

        // Uninstall the skill
        let result = uninstall_skill("test-skill", target_root);
        assert!(result.is_ok());

        // Verify the skill directory is removed
        assert!(!skill_dir.exists());

        // Verify the registry entry is removed
        let updated_registry = fs::read_to_string(&registry_path).unwrap();
        assert!(!updated_registry.contains("test-skill"));
    }

    #[test]
    fn test_uninstall_skill_not_found() {
        let temp_dir = TempDir::new().unwrap();
        let target_root = temp_dir.path();

        // Try to uninstall a skill that doesn't exist
        let result = uninstall_skill("non-existent-skill", target_root);
        assert!(matches!(result, Err(SkillUninstallError::NotFound(_))));
    }

    #[test]
    fn test_uninstall_skill_invalid_id() {
        let temp_dir = TempDir::new().unwrap();
        let target_root = temp_dir.path();

        // Try to uninstall with invalid skill ID
        let result = uninstall_skill("skill/with/slashes", target_root);
        assert!(matches!(result, Err(SkillUninstallError::Validation(_))));

        let result = uninstall_skill("", target_root);
        assert!(matches!(result, Err(SkillUninstallError::Validation(_))));
    }

    #[test]
    fn test_uninstall_skill_dot_rejected() {
        let temp_dir = TempDir::new().unwrap();
        let target_root = temp_dir.path();

        // '.' should be rejected
        let result = uninstall_skill(".", target_root);
        assert!(matches!(result, Err(SkillUninstallError::Validation(_))));
    }

    #[test]
    fn test_uninstall_skill_dotdot_rejected() {
        let temp_dir = TempDir::new().unwrap();
        let target_root = temp_dir.path();

        // '..' should be rejected
        let result = uninstall_skill("..", target_root);
        assert!(matches!(result, Err(SkillUninstallError::Validation(_))));
    }

    #[cfg(unix)]
    #[test]
    fn test_uninstall_rejects_symlinks_and_preserves_outside_files() {
        use std::os::unix::fs::symlink;

        let workspace = TempDir::new().unwrap();
        let outside = workspace.path().join("outside");
        let outside_probe = outside.join("delete-probe");
        fs::create_dir_all(&outside_probe).unwrap();
        fs::write(outside_probe.join("keep.txt"), "do not delete").unwrap();

        // 1. Symlink at .agents/skills
        let project1 = workspace.path().join("project1");
        fs::create_dir_all(project1.join(".agents")).unwrap();
        let target1 = project1.join(".agents/skills");
        symlink(&outside, &target1).unwrap();

        let err = uninstall_skill("delete-probe", &target1).unwrap_err();
        assert!(matches!(err, SkillUninstallError::Validation(_)));
        assert!(outside_probe.join("keep.txt").exists());

        // 2. Symlink at <skill_id>
        let project2 = workspace.path().join("project2");
        let target2 = project2.join(".agents/skills");
        fs::create_dir_all(&target2).unwrap();
        symlink(&outside_probe, target2.join("delete-probe")).unwrap();

        let err = uninstall_skill("delete-probe", &target2).unwrap_err();
        assert!(matches!(err, SkillUninstallError::Validation(_)));
        assert!(outside_probe.join("keep.txt").exists());

        // 3. Symlink at registry.json
        let project3 = workspace.path().join("project3");
        let target3 = project3.join(".agents/skills");
        fs::create_dir_all(target3.join("delete-probe")).unwrap();
        let outside_reg = outside.join("outside-registry.json");
        fs::write(
            &outside_reg,
            r#"{"schemaVersion":1,"skills":{"delete-probe":{"name":"Probe"}}}"#,
        )
        .unwrap();
        symlink(&outside_reg, target3.join("registry.json")).unwrap();

        let err = uninstall_skill("delete-probe", &target3).unwrap_err();
        assert!(matches!(err, SkillUninstallError::Validation(_)));
        assert!(
            fs::read_to_string(&outside_reg)
                .unwrap()
                .contains("delete-probe")
        );
        assert!(target3.join("delete-probe").exists());
    }
}
