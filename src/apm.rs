//! Offline, deliberately partial OpenAPM manifest projection.
//! Manifest values are redacted. Lock reports additionally expose validated Git revisions.
pub mod export;
pub mod lock;
pub mod marketplace;
use crate::agent_ids::canonical_any_agent_id;
use crate::diagnostics::open_root_directory;
use anyhow::{Result, anyhow, ensure};
use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt, OpenOptionsSyncExt};
use cap_std::fs::OpenOptions;
use serde::Serialize;
use serde_json::Value;
use std::io::Read;
use std::path::Path;

const LIMIT: u64 = 256 * 1024;

/// A mapping describes portability, never permission to install or execute.
#[derive(Debug, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    Equivalent,
    Lossy,
    Unsupported,
    ApprovalRequired,
}

impl std::fmt::Display for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Equivalent => "equivalent",
            Self::Lossy => "lossy",
            Self::Unsupported => "unsupported",
            Self::ApprovalRequired => "approval-required",
        })
    }
}

/// Stable field location without user-controlled keys or credential values.
#[derive(Debug, Serialize)]
pub struct Mapping {
    pub field: String,
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<&'static str>,
}

/// Versioned inspection result, independent of the upstream package version.
#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: u8,
    pub mappings: Vec<Mapping>,
}

fn invalid() -> anyhow::Error {
    anyhow!("Invalid or unsupported apm.yml structure")
}

fn text(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(invalid)
}

fn check_path(path: &str) -> Result<()> {
    ensure!(
        !path.starts_with(['/', '~'])
            && path.trim() == path
            && !path.chars().any(char::is_control)
            && !path.contains(['\\', ':', '\0'])
            && !path.split('/').any(|p| p.trim() == ".."),
        "Unsafe path in apm.yml"
    );
    Ok(())
}

fn check_source(source: &str) -> Result<()> {
    let relative = source
        .strip_prefix("https://")
        .or_else(|| {
            source
                .strip_prefix("git@")
                .and_then(|s| s.split_once(':').map(|(_, p)| p))
        })
        .unwrap_or(source);
    check_path(relative)
}

fn target_mapping(id: &str) -> (State, Option<&'static str>) {
    let target = canonical_any_agent_id(id).filter(|canonical| *canonical == id);
    let state = match (id, target) {
        ("all", _) => State::Lossy,
        (_, Some(_)) => State::Equivalent,
        _ => State::Unsupported,
    };
    (state, target)
}

impl Report {
    fn add(&mut self, field: impl Into<String>, state: State) {
        self.mappings.push(Mapping {
            field: field.into(),
            state,
            target: None,
        });
    }

    fn target(&mut self, index: usize, value: &Value) -> Result<()> {
        let id = text(value)?;
        let (state, target) = target_mapping(id);
        self.mappings.push(Mapping {
            field: format!("targets[{index}]"),
            state,
            target,
        });
        Ok(())
    }

    fn package(&mut self, field: &str, value: &Value) -> Result<()> {
        if value.is_string() {
            check_source(text(value)?)?;
            self.add(field, State::ApprovalRequired);
            return Ok(());
        }
        let entry = value.as_object().ok_or_else(invalid)?;
        ensure!(
            match (entry.contains_key("git"), entry.contains_key("id")) {
                (true, false) => !entry.contains_key("registry"),
                (false, true) => entry.contains_key("version"),
                (false, false) => entry.contains_key("path") && !entry.contains_key("registry"),
                (true, true) => false,
            },
            "Missing or ambiguous package source in apm.yml"
        );
        for (key, value) in entry {
            let path = format!("{field}.{key}");
            match key.as_str() {
                "git" | "id" => {
                    check_source(text(value)?)?;
                    self.add(path, State::ApprovalRequired);
                }
                "path" => {
                    check_path(text(value)?)?;
                    self.add(path, State::Lossy);
                }
                "ref" | "version" => {
                    text(value)?;
                    self.add(path, State::Lossy);
                }
                "skills" => {
                    for (i, skill) in value.as_array().ok_or_else(invalid)?.iter().enumerate() {
                        check_path(text(skill)?)?;
                        self.add(format!("{path}[{i}]"), State::Lossy);
                    }
                }
                _ => self.add(format!("{field}.unknown"), State::Unsupported),
            }
        }
        Ok(())
    }

    fn dependencies(&mut self, group: &str, block: &Value) -> Result<()> {
        for (kind, entries) in block.as_object().ok_or_else(invalid)? {
            if !matches!(kind.as_str(), "apm" | "mcp") {
                self.add(format!("{group}.unknown"), State::Unsupported);
                continue;
            }
            for (index, entry) in entries.as_array().ok_or_else(invalid)?.iter().enumerate() {
                let field = format!("{group}.{kind}[{index}]");
                if kind == "apm" {
                    self.package(&field, entry)?;
                } else {
                    text(entry.get("name").unwrap_or(entry))?;
                    if let Some(cwd) = entry.get("cwd") {
                        check_path(text(cwd)?)?;
                    }
                    self.add(field, State::ApprovalRequired);
                }
            }
        }
        Ok(())
    }
}

/// Read only the project manifest. Never expand references or follow dependency paths.
pub fn inspect(root: &Path) -> Result<Report> {
    let dir = open_root_directory(root).map_err(|_| anyhow!("Cannot open project directory"))?;
    let raw = read_input(&dir, "apm.yml")?;
    manifest_report(&parse_input(&raw, "apm.yml")?)
}

pub(crate) fn read_input(dir: &cap_std::fs::Dir, name: &'static str) -> Result<String> {
    let unavailable = |_| anyhow!("Cannot read {name}");
    // A FIFO can block on open before we can check the handle's type.
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No).nonblock(true);
    let file = dir.open_with(name, &options).map_err(unavailable)?;
    let meta = file.metadata().map_err(unavailable)?;
    ensure!(
        meta.is_file() && meta.len() <= LIMIT,
        "Expected a regular {name} of at most 256 KiB"
    );
    let mut raw = String::new();
    file.take(LIMIT + 1)
        .read_to_string(&mut raw)
        .map_err(unavailable)?;
    ensure!(raw.len() as u64 <= LIMIT, "{name} exceeds 256 KiB");
    Ok(raw)
}

fn parse_input(raw: &str, name: &'static str) -> Result<Value> {
    serde_saphyr::from_str_with_options(
        raw,
        serde_saphyr::options! {
            strict_booleans: true,
            duplicate_keys: serde_saphyr::DuplicateKeyPolicy::Error,
            budget: serde_saphyr::budget! {
                max_depth: 32, max_aliases: 0, max_anchors: 0, max_documents: 1,
                max_nodes: 10000, max_events: 30000,
            },
        },
    )
    .map_err(|_| anyhow!("Invalid or unsupported {name} structure"))
}

fn manifest_report(value: &Value) -> Result<Report> {
    let root = value.as_object().ok_or_else(invalid)?;
    text(&value["name"])?;
    text(&value["version"])?;
    ensure!(
        !(root.contains_key("target") && root.contains_key("targets")),
        "Choose target or targets in apm.yml"
    );
    let mut report = Report {
        schema_version: 1,
        mappings: Vec::new(),
    };
    for (field, entry) in root {
        match field.as_str() {
            "name" | "version" => (),
            "target" | "targets" => {
                if let Some(ids) = entry.as_array() {
                    ensure!(!ids.is_empty(), "Expected at least one target");
                    for (i, id) in ids.iter().enumerate() {
                        report.target(i, id)?;
                    }
                } else {
                    report.target(0, entry)?;
                }
            }
            "dependencies" | "devDependencies" => report.dependencies(field, entry)?,
            "hooks" | "scripts" => report.add(field, State::Unsupported),
            _ => report.add("unknown", State::Unsupported),
        }
    }
    Ok(report)
}
