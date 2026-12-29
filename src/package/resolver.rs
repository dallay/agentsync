//! Dependency-first ordering over local receipts. No package discovery or downloads.
use super::{Graph, Node, Provenance, load};
use anyhow::{Result, anyhow, ensure};
use semver::{Version, VersionReq};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

const MAX_ROWS: usize = 2048;
const MAX_EDGES: usize = 8192;

/// A stable sequence of opaque identifiers from the package inspection report.
#[derive(Serialize)]
pub struct Plan {
    schema_version: u8,
    pub(super) order: Vec<String>,
}

impl fmt::Display for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{} packages in dependency order", self.order.len())?;
        for (i, id) in self.order.iter().enumerate() {
            writeln!(f, "{}. {id}", i + 1)?;
        }
        Ok(())
    }
}

/// Validate the pinned graph without checking or changing installed content.
pub fn plan(root: &Path, apm: bool) -> Result<Plan> {
    resolve(&load(root, apm)?)
}

fn check_constraint(node: &Node) -> Result<()> {
    let Provenance::Apm {
        constraint: Some(request),
        package_version,
        ..
    } = &node.provenance
    else {
        return Ok(());
    };
    let version = package_version
        .as_deref()
        .and_then(|v| Version::parse(v).ok())
        .ok_or_else(|| anyhow!("Missing or invalid locked package version"))?;
    // Bare full versions are exact in this format, unlike Cargo's implicit caret.
    let matches = if let Ok(exact) = Version::parse(request) {
        version == exact
    } else {
        ensure!(
            request.starts_with(['^', '~', '<', '>', '=']),
            "Unsupported version requirement"
        );
        VersionReq::parse(request)
            .map_err(|_| anyhow!("Unsupported version requirement"))?
            .matches(&version)
    };
    ensure!(matches, "Conflicting locked version and requirement");
    Ok(())
}

fn locked_version(node: &Node) -> Option<&str> {
    match &node.provenance {
        Provenance::Apm {
            package_version, ..
        } => package_version.as_deref(),
        Provenance::Native(plugin) => plugin.version.as_deref(),
    }
}

pub(super) fn resolve(graph: &Graph) -> Result<Plan> {
    ensure!(graph.nodes.len() <= MAX_ROWS, "Package row limit exceeded");
    let mut unique: BTreeMap<&str, &Node> = BTreeMap::new();
    let mut parents: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut remaining: BTreeMap<&str, usize> = BTreeMap::new();
    let mut edges = 0;
    for node in &graph.nodes {
        edges += node.parents.len();
        ensure!(edges <= MAX_EDGES, "Package edge limit exceeded");
        ensure!(node.pin.is_some(), "Missing immutable package pin");
        ensure!(
            node.direct || !node.parents.is_empty(),
            "Missing dependency parent"
        );
        check_constraint(node)?;
        let id = node.id.as_str();
        if let Some(previous) = unique.insert(id, node) {
            ensure!(
                previous.pin == node.pin
                    && previous.content == node.content
                    && previous.source == node.source
                    && locked_version(previous) == locked_version(node)
                    && previous.skills == node.skills,
                "Conflicting package receipts"
            );
        }
        remaining.entry(id).or_default();
        for parent in &node.parents {
            if parents.entry(id).or_default().insert(parent) {
                *remaining.entry(parent).or_default() += 1;
            }
        }
    }
    ensure!(remaining.len() == unique.len(), "Unknown dependency parent");

    // Kahn's algorithm on child -> parent edges. The ordered ready set breaks ties
    // identically across platforms, independent of input row order.
    let mut ready: BTreeSet<_> = remaining
        .iter()
        .filter_map(|(&id, &n)| (n == 0).then_some(id))
        .collect();
    let mut order = Vec::with_capacity(unique.len());
    while let Some(child) = ready.pop_first() {
        order.push(child.to_owned());
        for parent in parents.remove(child).unwrap_or_default() {
            let count = remaining
                .get_mut(parent)
                .ok_or_else(|| anyhow!("Unknown dependency parent"))?;
            *count -= 1;
            if *count == 0 {
                ready.insert(parent);
            }
        }
    }
    ensure!(
        order.len() == unique.len(),
        "Dependency cycle in locked packages"
    );
    Ok(Plan {
        schema_version: 1,
        order,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Graph {
        let dir = tempfile::tempdir().unwrap();
        super::super::fixtures::apm(dir.path());
        load(dir.path(), true).unwrap()
    }
    #[test]
    fn rejects_cycles_and_missing_parents() {
        let mut graph = sample();
        let child = graph.nodes.iter().find(|n| !n.direct).unwrap().id.clone();
        let root = graph.nodes.iter_mut().find(|n| n.direct).unwrap();
        root.parents.insert(child);
        assert!(resolve(&graph).err().unwrap().to_string().contains("cycle"));
        graph.nodes.iter_mut().find(|n| n.direct).unwrap().parents =
            BTreeSet::from(["absent".into()]);
        assert!(
            resolve(&graph)
                .err()
                .unwrap()
                .to_string()
                .contains("Unknown")
        );
    }
    #[test]
    fn rejects_different_versions_even_with_the_same_git_pin() {
        let mut graph = sample();
        let mut other = graph.nodes[0].clone();
        if let Provenance::Apm {
            package_version, ..
        } = &mut other.provenance
        {
            *package_version = Some("2.0.0".into());
        }
        graph.nodes.push(other);
        assert!(
            resolve(&graph)
                .err()
                .unwrap()
                .to_string()
                .contains("Conflicting")
        );
    }
    #[test]
    fn bounds_rows_and_edges() {
        let mut graph = sample();
        graph.nodes.resize(MAX_ROWS + 1, graph.nodes[0].clone());
        assert!(
            resolve(&graph)
                .err()
                .unwrap()
                .to_string()
                .contains("row limit")
        );
        graph.nodes.truncate(1);
        graph.nodes[0].parents = (0..=MAX_EDGES).map(|i| i.to_string()).collect();
        assert!(
            resolve(&graph)
                .err()
                .unwrap()
                .to_string()
                .contains("edge limit")
        );
    }
}
