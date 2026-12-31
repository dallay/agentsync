//! Offline comparison of OpenAPM receipts. Never open paths named by a lock.
use super::{Report, manifest_report, parse_input, read_input};
use crate::fs_confinement::open_root_directory;
use anyhow::{Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

#[derive(Deserialize)]
struct Lock {
    lockfile_version: String,
    dependencies: Vec<Entry>,
    #[serde(default)]
    mcp_servers: BTreeSet<String>,
    #[serde(default)]
    local_deployed_file_hashes: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Entry {
    repo_url: String,
    host: Option<String>,
    virtual_path: Option<String>,
    source: Option<String>,
    local_path: Option<String>,
    resolved_commit: Option<String>,
    resolved_ref: Option<String>,
    resolved_by: Option<String>,
    constraint: Option<String>,
    version: Option<String>,
    depth: Option<u32>,
    #[serde(default)]
    is_dev: bool,
    #[serde(default)]
    skill_subset: BTreeSet<String>,
    content_hash: Option<String>,
    resolved_hash: Option<String>,
    tree_sha256: Option<String>,
    #[serde(default)]
    deployed_file_hashes: BTreeMap<String, String>,
}

/// Positions identify the original lock rows without revealing their URLs.
#[derive(Serialize)]
struct Dependency {
    source: &'static str,
    origin: &'static str,
    depth: u32,
    parent: Option<usize>,
    declaration: Option<String>,
    commit: Option<String>,
}

#[derive(Serialize)]
struct Finding {
    field: String,
    code: &'static str,
}

/// Only fixed field labels and validated commits cross the reporting boundary.
#[derive(Serialize)]
pub struct LockReport {
    schema_version: u8,
    manifest: Report,
    lockfile_version: String,
    digest_checked: bool,
    dependencies: Vec<Dependency>,
    findings: Vec<Finding>,
}

impl LockReport {
    fn flag(&mut self, field: &str, code: &'static str) {
        self.findings.push(Finding {
            field: field.into(),
            code,
        });
    }
}

impl fmt::Display for LockReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "apm.lock.yaml v{} — {} dependencies, {} findings",
            self.lockfile_version,
            self.dependencies.len(),
            self.findings.len()
        )?;
        if self.digest_checked {
            writeln!(f, "Lock SHA-256 matched")?;
        }
        for (i, row) in self.dependencies.iter().enumerate() {
            write!(
                f,
                "dependencies[{i}] {} {} depth={}",
                row.origin, row.source, row.depth
            )?;
            if let Some(parent) = row.parent {
                write!(f, " parent=dependencies[{parent}]")?;
            }
            if let Some(field) = &row.declaration {
                write!(f, " {field}")?;
            }
            if let Some(pin) = &row.commit {
                write!(f, " {pin}")?;
            }
            writeln!(f)?;
        }
        for finding in &self.findings {
            writeln!(f, "{} {}", finding.field, finding.code)?;
        }
        Ok(())
    }
}

fn hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn commit_selector(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

fn same_selector(a: &str, b: &str) -> bool {
    if commit_selector(a) && commit_selector(b) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

fn valid_hash(value: &str) -> bool {
    match value.split_once(':') {
        Some(("sha256", s)) => hex(s, 64),
        Some(("sha384", s)) => hex(s, 96),
        Some(("sha512", s)) => hex(s, 128),
        None => hex(value, 64),
        _ => false,
    }
}

// Keep the host separate so a short name cannot match the wrong repository.
// Never consult GITHUB_HOST for an offline comparison.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Repo<'a> {
    host: &'a str,
    path: &'a str,
}

fn repo<'a>(raw: &'a str, default_host: &'a str) -> Repo<'a> {
    let (host, path) = if let Some(source) = raw.strip_prefix("git@") {
        source.split_once(':').unwrap_or((default_host, raw))
    } else if let Some(url) = raw.strip_prefix("https://") {
        url.split_once('/').unwrap_or((url, ""))
    } else if let Some((host, path)) = raw.split_once('/')
        && host.contains('.')
        && path.contains('/')
    {
        (host, path)
    } else {
        (default_host, raw)
    };
    Repo {
        host,
        path: path.strip_suffix(".git").unwrap_or(path),
    }
}

fn package_key(repository: Repo<'_>, virtual_path: Option<&str>) -> (String, String) {
    let path = match virtual_path {
        Some(virtual_path) => format!("{}/{virtual_path}", repository.path),
        None => repository.path.to_owned(),
    };
    (repository.host.to_owned(), path)
}

fn repo_with_virtual_path<'a>(raw: &'a str, default_host: &'a str) -> (Repo<'a>, Option<&'a str>) {
    let repository = repo(raw, default_host);
    if raw.starts_with("git@") || raw.starts_with("https://") {
        return (repository, None);
    }
    let Some(first_slash) = repository.path.find('/') else {
        return (repository, None);
    };
    let remainder = &repository.path[first_slash + 1..];
    let Some(second_slash) = remainder.find('/') else {
        return (repository, None);
    };
    let split = first_slash + 1 + second_slash;
    let repository_path = repository.path[..split]
        .strip_suffix(".git")
        .unwrap_or(&repository.path[..split]);
    let virtual_path = &repository.path[split + 1..];
    if virtual_path.is_empty() {
        return (repository, None);
    }
    (
        Repo {
            host: repository.host,
            path: repository_path,
        },
        Some(virtual_path),
    )
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Key<'a> {
    Git(Repo<'a>, Option<&'a str>, bool),
    Local(&'a str, bool),
}

fn local_key(path: &str, dev: bool) -> Key<'_> {
    Key::Local(path.strip_prefix("./").unwrap_or(path), dev)
}

fn declaration<'a>(
    entry: &'a Value,
    default_host: &'a str,
    dev: bool,
) -> Option<(Key<'a>, Option<&'a str>, bool)> {
    if let Some(path) = entry.as_str().filter(|s| s.starts_with("./")) {
        return Some((local_key(path, dev), None, false));
    }
    let Some(source) = entry.as_str().or_else(|| entry["git"].as_str()) else {
        return entry["path"]
            .as_str()
            .filter(|_| entry.get("id").is_none())
            .map(|path| (local_key(path, dev), None, false));
    };
    let (name, inline_ref) = source
        .split_once('#')
        .map_or((source, None), |(n, r)| (n, Some(r)));
    let explicit_ref = entry["ref"].as_str();
    let conflicting_ref = explicit_ref
        .zip(inline_ref)
        .is_some_and(|(explicit, inline)| !same_selector(explicit, inline));
    let (repository, inline_path) = repo_with_virtual_path(name, default_host);
    Some((
        Key::Git(repository, entry["path"].as_str().or(inline_path), dev),
        explicit_ref.or(inline_ref),
        conflicting_ref,
    ))
}

fn compare_manifest(value: &Value, lock: &Lock, report: &mut LockReport) {
    let mut direct: BTreeMap<Key, Vec<usize>> = BTreeMap::new();
    for (i, row) in lock.dependencies.iter().enumerate() {
        if row.depth.unwrap_or(1) != 1 {
            continue;
        }
        let key = match row.source.as_deref() {
            None => Key::Git(
                repo(&row.repo_url, row.host.as_deref().unwrap_or("github.com")),
                row.virtual_path.as_deref(),
                row.is_dev,
            ),
            Some("local") => {
                let Some(path) = row.local_path.as_deref() else {
                    continue;
                };
                local_key(path, row.is_dev)
            }
            _ => continue,
        };
        direct.entry(key).or_default().push(i);
    }
    let default_host = value["default_host"].as_str().unwrap_or("github.com");
    for group in ["dependencies", "devDependencies"] {
        let block = &value[group];
        for (index, entry) in block["mcp"].as_array().into_iter().flatten().enumerate() {
            let name = entry.as_str().or_else(|| entry["name"].as_str());
            if !name.is_some_and(|s| lock.mcp_servers.contains(s)) {
                report.flag(&format!("{group}.mcp[{index}]"), "missing-mcp");
            }
        }
        for (index, entry) in block["apm"].as_array().into_iter().flatten().enumerate() {
            let field = format!("{group}.apm[{index}]");
            let Some((key, requested, conflicting_ref)) =
                declaration(entry, default_host, group == "devDependencies")
            else {
                report.flag(&field, "unsupported-source");
                continue;
            };
            if entry.get("version").is_some() {
                report.flag(&field, "unsupported-constraint");
            }
            let Some(indices) = direct.get(&key) else {
                report.flag(&field, "missing-dependency");
                continue;
            };
            let [i] = indices.as_slice() else {
                report.flag(&field, "ambiguous-dependency");
                continue;
            };
            if report.dependencies[*i].declaration.is_some() {
                report.flag(&field, "ambiguous-dependency");
                continue;
            }
            report.dependencies[*i].declaration = Some(field.clone());
            let row = &lock.dependencies[*i];
            let mut ref_mismatch = conflicting_ref;
            if let Some(requested) = requested {
                let actual = if commit_selector(requested) {
                    row.resolved_commit.as_deref()
                } else {
                    row.resolved_ref.as_deref()
                };
                ref_mismatch |= !actual.is_some_and(|actual| same_selector(actual, requested));
            }
            if ref_mismatch {
                report.flag(&field, "ref-mismatch");
            }
            // The lock contains the union across all declaring edges. Empty means all.
            let skills = entry["skills"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            if !row.skill_subset.is_empty()
                && (skills.is_empty()
                    || skills.iter().any(|s| {
                        !s.as_str()
                            .is_some_and(|name| row.skill_subset.contains(name))
                    }))
            {
                report.flag(&field, "skill-mismatch");
            }
        }
    }
    for (i, row) in lock.dependencies.iter().enumerate() {
        if matches!(row.source.as_deref(), None | Some("local"))
            && row.depth.unwrap_or(1) == 1
            && report.dependencies[i].declaration.is_none()
        {
            report.flag(&format!("dependencies[{i}]"), "undeclared-dependency");
        }
    }
}

/// Compare two bounded local snapshots. A digest covers only the exact lock bytes.
pub fn inspect(root: &Path, expected: Option<&str>) -> Result<LockReport> {
    Ok(snapshot(root, expected)?.0)
}

fn snapshot(root: &Path, expected: Option<&str>) -> Result<(LockReport, Lock)> {
    let dir = open_root_directory(root).map_err(|_| anyhow!("Cannot open project directory"))?;
    let manifest = parse_input(&read_input(&dir, "apm.yml")?, "apm.yml")?;
    let projection = manifest_report(&manifest)?;
    let raw = read_input(&dir, "apm.lock.yaml")?;
    if let Some(hash) = expected {
        ensure!(
            hex(hash, 64) && crate::mcp_ownership::sha256_bytes(raw.as_bytes()) == hash,
            "Lock SHA-256 mismatch"
        );
    }
    let lock: Lock = serde_json::from_value(parse_input(&raw, "apm.lock.yaml")?)
        .map_err(|_| anyhow!("Invalid apm.lock.yaml structure"))?;
    ensure!(
        matches!(lock.lockfile_version.as_str(), "1" | "2" | "4"),
        "Unsupported APM lockfile version"
    );
    ensure!(
        lock.local_deployed_file_hashes
            .values()
            .all(|s| valid_hash(s)),
        "Invalid local file hash"
    );
    let mut report = LockReport {
        schema_version: 1,
        manifest: projection,
        lockfile_version: lock.lockfile_version.clone(),
        digest_checked: expected.is_some(),
        dependencies: vec![],
        findings: vec![],
    };
    let mut parents = BTreeMap::new();
    for (i, row) in lock.dependencies.iter().enumerate() {
        ensure!(!row.repo_url.trim().is_empty(), "Missing lock repository");
        let key = package_key(
            repo(&row.repo_url, row.host.as_deref().unwrap_or("github.com")),
            row.virtual_path.as_deref(),
        );
        parents
            .entry(key)
            .and_modify(|p| *p = None)
            .or_insert(Some(i));
        if row.virtual_path.is_some() {
            let key = package_key(
                repo(&row.repo_url, row.host.as_deref().unwrap_or("github.com")),
                None,
            );
            parents
                .entry(key)
                .and_modify(|p| *p = None)
                .or_insert(Some(i));
        }
    }
    for (i, row) in lock.dependencies.iter().enumerate() {
        let field = format!("dependencies[{i}]");
        let depth = row.depth.unwrap_or(1);
        let origin = match depth {
            0 => "project",
            1 => "direct",
            _ => "transitive",
        };
        let parent = row
            .resolved_by
            .as_deref()
            .and_then(|name| {
                parents
                    .get(&package_key(repo(name, "github.com"), None))
                    .copied()
                    .flatten()
            })
            .filter(|&p| lock.dependencies[p].depth.unwrap_or(1) < depth);
        if depth > 1 && parent.is_none() {
            report.flag(&field, "unknown-parent");
        }
        let source = match row.source.as_deref() {
            None => {
                if depth > 0 && row.resolved_commit.is_none() {
                    report.flag(&field, "missing-pin");
                }
                "git"
            }
            Some("local") => {
                ensure!(
                    row.local_path
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty()),
                    "Missing local path in apm.lock.yaml"
                );
                if depth > 0 && row.content_hash.is_none() {
                    report.flag(&field, "missing-pin");
                }
                "local"
            }
            Some(_) => {
                report.flag(&field, "unsupported-source");
                "unsupported"
            }
        };
        if let Some(commit) = &row.resolved_commit {
            ensure!(hex(commit, 40), "Invalid Git revision in apm.lock.yaml");
        }
        ensure!(
            row.content_hash
                .iter()
                .chain(&row.resolved_hash)
                .chain(&row.tree_sha256)
                .chain(row.deployed_file_hashes.values())
                .all(|s| valid_hash(s)),
            "Invalid hash in apm.lock.yaml"
        );
        report.dependencies.push(Dependency {
            source,
            origin,
            depth,
            parent,
            declaration: None,
            commit: row.resolved_commit.clone(),
        });
    }
    compare_manifest(&manifest, &lock, &mut report);
    Ok((report, lock))
}

/// Derive the graph from the same snapshot used for drift checks.
pub(crate) fn packages(root: &Path) -> Result<crate::package::Graph> {
    use crate::lock::fingerprint;
    use crate::package::{Graph, Node, Source};

    let (report, lock) = snapshot(root, None)?;
    ensure!(
        report.findings.is_empty(),
        "APM receipts are incomplete or inconsistent. Run apm inspect --lock"
    );
    let ids = lock
        .dependencies
        .iter()
        .map(|row| {
            let name = repo(&row.repo_url, row.host.as_deref().unwrap_or("github.com"));
            fingerprint(&(
                "apm",
                &row.source,
                name.host,
                name.path,
                &row.virtual_path,
                &row.local_path,
                row.is_dev,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let retained = lock
        .dependencies
        .iter()
        .map(|row| row.depth.unwrap_or(1) > 0)
        .collect::<Vec<_>>();
    let mut nodes = Vec::new();
    for (i, (row, receipt)) in lock
        .dependencies
        .into_iter()
        .zip(report.dependencies)
        .enumerate()
    {
        if receipt.depth == 0 {
            continue;
        }
        let local = row.source.as_deref() == Some("local");
        let parent = receipt
            .parent
            .filter(|&p| receipt.depth > 1 && retained[p])
            .map(|p| ids[p].clone());
        nodes.push(Node {
            id: ids[i].clone(),
            source: if local { Source::Local } else { Source::Git },
            request: row.resolved_ref,
            pin: if local {
                row.content_hash.clone()
            } else {
                row.resolved_commit
            },
            content: row.content_hash,
            skills: row.skill_subset,
            direct: receipt.depth == 1,
            parents: parent.into_iter().collect(),
            provenance: crate::package::Provenance::Apm {
                version: lock.lockfile_version.clone(),
                repository: row.repo_url,
                host: row.host,
                path: row.local_path.or(row.virtual_path),
                development: row.is_dev,
                constraint: row.constraint,
                package_version: row.version,
            },
        });
    }
    Ok(Graph::new(nodes))
}
