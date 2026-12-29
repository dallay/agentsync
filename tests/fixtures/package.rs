use super::agent_lib::lock::{EnvLock, LockCategory};
use super::agent_lib::plugins::{
    LockedPlugin, LockedSkill, LockedSource, LockedSourceKind, PluginLock, PluginProvenance,
};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};
pub fn apm(root: &Path) {
    fs::write(root.join("apm.yml"), include_str!("apm/manifest.yml")).unwrap();
    fs::write(
        root.join("apm.lock.yaml"),
        include_str!("apm/apm.lock.yaml"),
    )
    .unwrap();
}

pub fn native(root: &Path) {
    let dir = root.join(".agents");
    fs::create_dir_all(&dir).unwrap();
    let sha = "a".repeat(64);
    let revision = "b".repeat(40);
    let plugin = LockedPlugin {
        marketplace: "market".into(),
        plugin: "demo".into(),
        version: Some("1.2.3".into()),
        source: LockedSource {
            kind: LockedSourceKind::Git,
            location: "https://CANARY.invalid/demo".into(),
            revision: revision.clone(),
        },
        content_sha256: sha.clone(),
        skills: vec![LockedSkill {
            id: "review".into(),
            path: "skills/review".into(),
            content_sha256: sha.clone(),
        }],
        mcp_servers: vec!["CANARY".into()],
        unsupported_components: vec![],
        provenance: PluginProvenance {
            marketplace_manifest: "market.json".into(),
            plugin_path: "plugins/demo".into(),
            resolved_revision: revision,
            content_sha256: sha,
        },
    };
    let mut lock = PluginLock::default();
    let mut env = EnvLock::default();
    let digest = Sha256::digest(serde_json::to_vec(&plugin).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    env.add_entry(
        LockCategory::Plugin,
        format!("plugins/{}", plugin.key()),
        digest,
    );
    env.save(root).unwrap();
    lock.plugins.insert(plugin.key(), plugin);
    lock.save_atomic(&dir.join("plugins.lock.toml")).unwrap();
}
