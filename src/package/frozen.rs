//! Clean native restore. No in-place updates, remote acquisition or APM ownership.
use anyhow::Result;
use std::path::Path;

/// Restore native plugins only when the complete staged inventory matches the lock.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn install_frozen(_root: &Path) -> Result<usize> {
    anyhow::bail!("Frozen installation requires Linux or macOS")
}

/// Restore native plugins only when the complete staged inventory matches the lock.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn install_frozen(root: &Path) -> Result<usize> {
    use crate::apm::read_input;
    use crate::fs_confinement::open_root_directory;
    use crate::lock::{EnvLock, LockCategory, generate_lock, generate_with_skills};
    use crate::plugins::PluginManager;
    use anyhow::{anyhow, ensure};
    use rustix::fs::{RenameFlags, renameat_with};

    // Never print lock contents, private paths or parser diagnostics.
    let invalid = || {
        anyhow!("Frozen preflight failed. Check native locks, configuration and offline snapshots")
    };
    let agents = open_root_directory(&root.join(".agents")).map_err(|_| invalid())?;
    ensure!(
        matches!(agents.symlink_metadata("skills"),Err(e) if e.kind()==std::io::ErrorKind::NotFound),
        "Frozen install requires an absent .agents/skills directory"
    );
    let root = root.canonicalize().map_err(|_| invalid())?;
    let config_path = root.join(".agents/agentsync.toml");
    ensure!(
        agents
            .symlink_metadata("agentsync.toml")
            .is_ok_and(|m| m.is_file()),
        "Expected a regular .agents/agentsync.toml"
    );
    let config = crate::profile::resolve_project_config(&config_path)
        .map_err(|_| invalid())?
        .config;
    ensure!(
        config.plugins.enabled
            && config.plugins.lockfile == "plugins.lock.toml"
            && !config.plugins.selections.is_empty(),
        "Frozen install requires selected native plugins and default locks"
    );
    let before = read_input(&agents, "agentsync.lock.json")?;
    let plugins = read_input(&agents, "plugins.lock.toml")?;
    let expected =
        EnvLock::parse(&before, &EnvLock::lockfile_path(&root)).map_err(|_| invalid())?;
    let locked: crate::plugins::PluginLock = toml::from_str(&plugins).map_err(|_| invalid())?;
    let graph = super::native_graph(&expected, locked.clone()).map_err(|_| invalid())?;
    let plan = super::resolver::resolve(&graph)?;
    ensure!(
        !plan.order.is_empty() && plan.order.len() == config.plugins.selections.len(),
        "Incomplete frozen package plan"
    );

    // Only the two output categories may be missing from a clean checkout.
    let mut inputs = expected.clone();
    for category in [LockCategory::Skill, LockCategory::SkillOrigin] {
        if let Some(entries) = inputs.entries.remove(&category) {
            inputs.total -= entries.len();
        }
    }
    ensure!(
        generate_lock(&root, &config).map_err(|_| invalid())? == inputs,
        "Frozen project inputs have drifted"
    );
    let manager = PluginManager::new(root.clone(), config_path, config.plugins.clone());
    let (_, pins) = manager
        .inspect_with_lock_read_only()
        .map_err(|_| invalid())?;
    ensure!(pins == locked, "Plugin lock changed during verification");

    // Stage outside the project. Drop cleans up all partial output on any failure.
    let temp =
        tempfile::tempdir().map_err(|_| anyhow!("Cannot create private staging directory"))?;
    manager
        .stage_frozen(&pins, temp.path())
        .map_err(|_| anyhow!("Frozen skill staging failed"))?;
    let staged = generate_with_skills(&root, &config, temp.path())
        .map_err(|_| anyhow!("Cannot validate staged skills"))?;
    ensure!(
        staged == expected,
        "The staged skill inventory differs from the environment lock"
    );
    ensure!(
        read_input(&agents, "agentsync.lock.json")? == before
            && read_input(&agents, "plugins.lock.toml")? == plugins,
        "Lock changed during staging"
    );
    let source = open_root_directory(&temp.path().join(".agents"))
        .map_err(|_| anyhow!("No staged skills"))?;
    renameat_with(&source, "skills", &agents, "skills", RenameFlags::NOREPLACE).map_err(|_| {
        anyhow!(
            "Cannot publish frozen skills without replacement. Check destination and filesystem"
        )
    })?;
    Ok(plan.order.len())
}
