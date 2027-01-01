//! Offline export of the portable subset of the base AgentSync declaration.
use super::{Mapping, State, manifest_report, parse_input, read_input, target_mapping};
use crate::config::{CONFIG_FILE_NAME, Config};
use crate::diagnostics::open_root_directory;
use crate::linker::{SyncOptions, agent_selected};
use anyhow::{Result, anyhow, ensure};
use cap_fs_ext::DirExt;
use cap_std::fs::{Dir, OpenOptions};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fmt;
use std::io::{ErrorKind, Write};
use std::path::Path;

/// A review covers only the public manifest and redacted portability report.
#[derive(Debug, Serialize)]
pub struct ExportReport {
    pub schema_version: u8,
    pub manifest: Option<String>,
    pub mappings: Vec<Mapping>,
    pub omissions: Vec<Mapping>,
    pub review_sha256: Option<String>,
    pub written: bool,
}

impl fmt::Display for ExportReport {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            out,
            "apm.yml ({})",
            if self.written { "created" } else { "preview" }
        )?;
        if let Some(manifest) = &self.manifest {
            write!(out, "{manifest}")?;
        } else {
            writeln!(out, "No portable targets. Export unavailable.")?;
        }
        writeln!(out, "Omitted or lossy fields: {}", self.omissions.len())?;
        for entry in &self.omissions {
            write!(out, "  {}", entry.field)?;
            if let Some(target) = entry.target {
                write!(out, " ({target})")?;
            }
            writeln!(out, " {}", entry.state)?;
        }
        if !self.written
            && let Some(hash) = &self.review_sha256
        {
            writeln!(
                out,
                "To create apm.yml, repeat this command with --write {hash}"
            )?;
        }
        Ok(())
    }
}

// Use normal config precedence, without searching beyond the explicit root.
fn base_config(root: &Dir) -> Result<String> {
    let unavailable = |_| anyhow!("Cannot access .agents configuration");
    match root.open_dir_nofollow(std::ffi::OsStr::new(".agents")) {
        Ok(dir) => match dir.symlink_metadata(CONFIG_FILE_NAME) {
            Ok(_) => return read_input(&dir, CONFIG_FILE_NAME),
            Err(error) if error.kind() == ErrorKind::NotFound => (),
            Err(error) => return Err(unavailable(error)),
        },
        Err(error) if error.kind() == ErrorKind::NotFound => (),
        Err(error) => return Err(unavailable(error)),
    }
    read_input(root, CONFIG_FILE_NAME)
}

fn omitted(field: impl Into<String>, state: State) -> Mapping {
    Mapping {
        field: field.into(),
        state,
        target: None,
    }
}

// Report whole omitted subtrees. Never interpolate arbitrary TOML keys or values.
fn omission(key: &str, agent: bool) -> (&'static str, State) {
    match key {
        "mcp" => ("mcp", State::ApprovalRequired),
        "mcp_servers" => ("mcp_servers", State::ApprovalRequired),
        "description" if agent => ("description", State::Unsupported),
        "targets" if agent => ("targets", State::Lossy),
        "plugins" if !agent => ("plugins", State::ApprovalRequired),
        "default_agents" if !agent => ("default_agents", State::Lossy),
        "profiles" if !agent => ("profiles", State::Lossy),
        "agent_definitions" if !agent => ("agent_definitions", State::Lossy),
        "source_dir" if !agent => ("source_dir", State::Unsupported),
        "compress_agents_md" if !agent => ("compress_agents_md", State::Unsupported),
        "gitignore" if !agent => ("gitignore", State::Unsupported),
        _ => ("unknown", State::Unsupported),
    }
}

fn preview(raw: &str) -> Result<ExportReport> {
    let invalid = |_| anyhow!("Invalid agentsync.toml for APM export");
    let table: toml::Table = toml::from_str(raw).map_err(invalid)?;
    let config: Config = toml::Value::Table(table.clone())
        .try_into()
        .map_err(invalid)?;
    let mut omissions = Vec::new();
    for key in table.keys().filter(|key| *key != "agents") {
        let (name, state) = omission(key, false);
        omissions.push(omitted(name, state));
    }
    let mut targets = Vec::new();
    let options = SyncOptions::default();
    for (index, (id, agent)) in config.agents.iter().enumerate() {
        let field = format!("agents[{index}]");
        let (state, target) = target_mapping(id);
        let start = omissions.len();
        if !agent_selected(&config, id, agent.enabled, &options) {
            omissions.push(omitted(format!("{field}.excluded"), State::Lossy));
        } else if let Some(target) = target {
            targets.push(target);
        } else {
            omissions.push(omitted(&field, state));
        }
        if let Some(fields) = table["agents"].get(id).and_then(toml::Value::as_table) {
            for key in fields.keys().filter(|key| *key != "enabled") {
                let (name, state) = omission(key, true);
                omissions.push(omitted(format!("{field}.{name}"), state));
            }
        }
        for row in &mut omissions[start..] {
            row.target = target;
        }
    }
    omissions.sort_by(|a, b| a.field.cmp(&b.field));
    let mut report = ExportReport {
        schema_version: 1,
        manifest: None,
        mappings: vec![],
        omissions,
        review_sha256: None,
        written: false,
    };
    if targets.is_empty() {
        return Ok(report);
    }
    // Only static canonical IDs can enter YAML. Never derive metadata from a path.
    let mut yaml = String::from("name: agentsync-export\nversion: \"0.1.0\"\ntargets:\n");
    for id in targets {
        yaml.push_str(&format!("  - {id}\n"));
    }
    report.mappings = manifest_report(&parse_input(&yaml, "apm.yml")?)?.mappings;
    report.manifest = Some(yaml);
    let digest = Sha256::digest(serde_json::to_vec(&report)?);
    report.review_sha256 = Some(digest.iter().map(|b| format!("{b:02x}")).collect());
    Ok(report)
}

/// Preview by default. A reviewed fingerprint authorizes only a new file in this directory.
pub fn run(root: &Path, write: Option<&str>) -> Result<ExportReport> {
    let dir = open_root_directory(root).map_err(|_| anyhow!("Cannot open project directory"))?;
    let mut report = preview(&base_config(&dir)?)?;
    if let Some(expected) = write {
        let manifest = report
            .manifest
            .as_ref()
            .ok_or_else(|| anyhow!("No portable targets to export"))?;
        ensure!(
            report.review_sha256.as_deref() == Some(expected),
            "Review fingerprint mismatch. Preview the export again."
        );
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        let mut file = dir
            .open_with("apm.yml", &options)
            .map_err(|_| anyhow!("Cannot create apm.yml. Existing files are never overwritten."))?;
        file.write_all(manifest.as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|_| anyhow!("Cannot finish apm.yml. Check for a partial file."))?;
        report.written = true;
    }
    Ok(report)
}
