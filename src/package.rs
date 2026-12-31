//! Read-only package evidence. Raw provenance stays internal and conveys no ownership.
mod frozen;
pub use frozen::install_frozen;
mod resolver;
use crate::fs_confinement::open_root_directory;
use crate::lock::{EnvLock, LockCategory, fingerprint};
use crate::plugins::{LockedPlugin, LockedSourceKind, PluginLock};
use anyhow::{Result, anyhow, ensure};
pub use resolver::{Plan, plan};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Source {
    Git,
    Local,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) enum Provenance {
    Native(Box<LockedPlugin>),
    Apm {
        version: String,
        repository: String,
        host: Option<String>,
        path: Option<String>,
        development: bool,
        constraint: Option<String>,
        package_version: Option<String>,
    },
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Node {
    pub id: String,
    pub source: Source,
    pub request: Option<String>,
    pub pin: Option<String>,
    pub content: Option<String>,
    pub skills: BTreeSet<String>,
    pub direct: bool,
    pub parents: BTreeSet<String>,
    pub provenance: Provenance,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Graph {
    schema_version: u8,
    nodes: Vec<Node>,
}

impl Graph {
    pub(crate) fn new(mut nodes: Vec<Node>) -> Self {
        nodes.sort_by(|a, b| a.id.cmp(&b.id));
        Self {
            schema_version: 1,
            nodes,
        }
    }
}

fn native(root: &Path) -> Result<Graph> {
    let dir = open_root_directory(&root.join(".agents"))?;
    let env = EnvLock::parse(
        &crate::apm::read_input(&dir, crate::lock::ENV_LOCK_FILE)?,
        &EnvLock::lockfile_path(root),
    )?;
    let has_selected_plugins = env
        .entries
        .get(&LockCategory::Plugin)
        .into_iter()
        .flatten()
        .any(|receipt| receipt.path.starts_with("plugins/"));
    let plugins = if has_selected_plugins {
        toml::from_str(&crate::apm::read_input(&dir, "plugins.lock.toml")?)?
    } else {
        PluginLock::default()
    };
    native_graph(&env, plugins)
}

fn native_graph(env: &EnvLock, mut plugins: PluginLock) -> Result<Graph> {
    plugins.validate()?;
    let mut nodes = Vec::new();
    for receipt in env.entries.get(&LockCategory::Plugin).into_iter().flatten() {
        // Directory inventory hashes live under .agents/plugins/. Only synthetic
        // plugins/<market>/<name> entries attest a selected marketplace pin.
        let Some(key) = receipt.path.strip_prefix("plugins/") else {
            continue;
        };
        let plugin = plugins
            .plugins
            .remove(key)
            .ok_or_else(|| anyhow!("Missing selected plugin"))?;
        ensure!(
            fingerprint(&plugin)? == receipt.hash,
            "Plugin receipt mismatch"
        );
        nodes.push(Node {
            id: fingerprint(&("native", key))?,
            source: match plugin.source.kind {
                LockedSourceKind::Git => Source::Git,
                LockedSourceKind::Local => Source::Local,
            },
            request: None,
            pin: Some(plugin.source.revision.clone()),
            content: Some(plugin.content_sha256.clone()),
            skills: plugin.skills.iter().map(|s| s.id.clone()).collect(),
            direct: true,
            parents: BTreeSet::new(),
            provenance: Provenance::Native(Box::new(plugin)),
        });
    }
    Ok(Graph::new(nodes))
}

fn load(root: &Path, apm: bool) -> Result<Graph> {
    if apm {
        crate::apm::lock::packages(root)
    } else {
        native(root).map_err(|_| anyhow!("Cannot match native environment and plugin locks"))
    }
}

#[derive(Serialize)]
struct Package {
    id: String,
    source: Source,
    direct: bool,
    has_request: bool,
    pinned: bool,
    skills: usize,
}

#[derive(Serialize, PartialOrd, Ord, PartialEq, Eq)]
struct Edge {
    parent: String,
    child: String,
}

/// Redacted projection. No paths, source URLs, MCP settings or executable content.
#[derive(Serialize)]
pub struct Report {
    schema_version: u8,
    packages: Vec<Package>,
    edges: BTreeSet<Edge>,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "{} packages, {} edges",
            self.packages.len(),
            self.edges.len()
        )?;
        for p in &self.packages {
            writeln!(
                f,
                "{} {:?} direct={} pinned={} selected-skills={}",
                p.id, p.source, p.direct, p.pinned, p.skills
            )?;
        }
        for e in &self.edges {
            writeln!(f, "{} -> {}", e.parent, e.child)?;
        }
        Ok(())
    }
}

/// Read the selected pair of locks and project package identities without activating them.
pub fn inspect(root: &Path, apm: bool) -> Result<Report> {
    let graph = load(root, apm)?;
    let mut edges = BTreeSet::new();
    let mut packages = Vec::new();
    for node in graph.nodes {
        for parent in node.parents {
            edges.insert(Edge {
                parent,
                child: node.id.clone(),
            });
        }
        packages.push(Package {
            id: node.id,
            source: node.source,
            direct: node.direct,
            has_request: node.request.is_some(),
            pinned: node.pin.is_some(),
            skills: node.skills.len(),
        });
    }
    Ok(Report {
        schema_version: graph.schema_version,
        packages,
        edges,
    })
}

#[cfg(test)]
use crate as agent_lib;
#[cfg(test)]
#[path = "../tests/fixtures/package.rs"]
mod fixtures;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn graph_round_trip_preserves_native_and_apm_evidence() {
        let dir = tempfile::tempdir().unwrap();
        fixtures::native(dir.path());
        fixtures::apm(dir.path());
        for apm in [false, true] {
            let graph = load(dir.path(), apm).unwrap();
            let bytes = serde_json::to_vec(&graph).unwrap();
            let decoded: Graph = serde_json::from_slice(&bytes).unwrap();
            assert!(graph == decoded);
            assert!(
                decoded
                    .nodes
                    .iter()
                    .any(|node| node.skills.contains("review"))
            );
            assert!(decoded.nodes.iter().all(|node| node.pin.is_some()));
            if apm {
                assert!(
                    decoded
                        .nodes
                        .iter()
                        .any(|n| n.request.as_deref() == Some("main"))
                );
                assert!(decoded.nodes.iter().any(|n| !n.parents.is_empty()));
            } else {
                let Provenance::Native(plugin) = &decoded.nodes[0].provenance else {
                    panic!("missing plugin provenance")
                };
                assert_eq!(plugin.mcp_servers, ["CANARY"]);
                assert_eq!(plugin.provenance.plugin_path, "plugins/demo");
            }
        }
    }
}
