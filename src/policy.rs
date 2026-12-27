//! Versioned policy packs for deterministic validation.
//!
//! Policy packs define validation rules that can be evaluated against the
//! current AgentSync configuration. They are stored in `.agents/policies/*.toml`
//! and use the shared diagnostic schema from `src/diagnostics.rs`.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::diagnostics::{DIAGNOSTICS_SCHEMA_VERSION, Diagnostic, Severity};

/// Default directory for policy files relative to `.agents/`.
pub const POLICIES_DIR: &str = "policies";

/// Default schema for unversioned policy packs.
pub const POLICY_SCHEMA_VERSION: u32 = 1;
const STRICT_SCHEMA: u32 = 2;

/// A policy pack containing validation rules.
#[derive(Debug, Deserialize, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct PolicyPack {
    /// Disabled packs are reported explicitly and cannot satisfy an enforced check.
    pub enabled: bool,
    /// Skill IDs that must be installed.
    pub required_skills: Vec<String>,
    /// Project-relative instruction files that must exist.
    pub required_instructions: Vec<String>,
    /// Logical targets required on each enabled agent.
    pub required_targets: Vec<String>,
    /// Required project-relative destinations indexed by agent and logical target.
    pub expected_destinations: BTreeMap<String, BTreeMap<String, String>>,
    /// Exact permitted DNS hosts for MCP endpoints and remote marketplaces.
    pub allowed_source_hosts: Vec<String>,
    /// Optional team style reference. Never fetched or interpreted.
    pub guidance: Option<String>,
    /// Human-readable description.
    pub description: String,

    /// Schema version.
    pub schema_version: u32,

    /// Agents that are allowed. If empty, all agents are allowed.
    pub allowed_agents: Vec<String>,

    /// Agents that are explicitly denied.
    pub denied_agents: Vec<String>,

    /// Skills that are allowed. If empty, all skills are allowed.
    pub allowed_skills: Vec<String>,

    /// Skills that are explicitly denied.
    pub denied_skills: Vec<String>,

    /// MCP servers that are allowed. If empty, all MCP servers are allowed.
    pub allowed_mcp_servers: Vec<String>,

    /// MCP servers that are explicitly denied.
    pub denied_mcp_servers: Vec<String>,

    /// Maximum number of agents allowed.
    pub max_agents: Option<usize>,

    /// Maximum number of MCP servers allowed.
    pub max_mcp_servers: Option<usize>,

    /// Require all agents to have a description.
    pub require_agent_descriptions: bool,

    /// Require all agents to have at least one target.
    pub require_agent_targets: bool,
}

impl Default for PolicyPack {
    fn default() -> Self {
        Self {
            enabled: true,
            required_skills: Vec::new(),
            required_instructions: Vec::new(),
            required_targets: Vec::new(),
            expected_destinations: BTreeMap::new(),
            allowed_source_hosts: Vec::new(),
            guidance: None,
            description: String::new(),
            schema_version: POLICY_SCHEMA_VERSION,
            allowed_agents: Vec::new(),
            denied_agents: Vec::new(),
            allowed_skills: Vec::new(),
            denied_skills: Vec::new(),
            allowed_mcp_servers: Vec::new(),
            denied_mcp_servers: Vec::new(),
            max_agents: None,
            max_mcp_servers: None,
            require_agent_descriptions: false,
            require_agent_targets: false,
        }
    }
}

/// Result of evaluating a policy pack.
#[derive(Debug, Clone, Serialize)]
pub struct PolicyReport {
    /// Schema version.
    pub schema_version: u32,
    /// Policy pack name.
    pub policy_name: String,
    /// Total number of diagnostics.
    pub total: usize,
    /// Count by severity.
    pub counts: std::collections::BTreeMap<Severity, usize>,
    /// Individual diagnostics.
    pub diagnostics: Vec<Diagnostic>,
}

impl PolicyReport {
    pub fn from_diagnostics(name: String, diagnostics: Vec<Diagnostic>) -> Self {
        let mut counts = std::collections::BTreeMap::new();
        counts.insert(Severity::Info, 0);
        counts.insert(Severity::Warning, 0);
        counts.insert(Severity::Error, 0);
        for d in &diagnostics {
            *counts.entry(d.severity).or_default() += 1;
        }
        Self {
            schema_version: DIAGNOSTICS_SCHEMA_VERSION,
            policy_name: name,
            total: diagnostics.len(),
            counts,
            diagnostics,
        }
    }

    /// Check if the policy passed (no errors).
    pub fn passed(&self) -> bool {
        *self.counts.get(&Severity::Error).unwrap_or(&0) == 0
    }
}

fn safe_name(value: &str) -> bool {
    !value.is_empty()
        && !matches!(value, "." | "..")
        && !value.contains(['/', '\\', ':'])
        && !value.chars().any(char::is_control)
}

fn safe_path_component(value: &str) -> bool {
    safe_name(value) && !value.ends_with(' ') && !value.ends_with('.')
}

fn check_directory(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            ensure!(
                meta.is_dir(),
                "Expected a regular directory without symlinks"
            );
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn policy_directory_present(dir: &Path) -> Result<bool> {
    if let Some(parent) = dir.parent().filter(|p| p.ends_with(".agents")) {
        check_directory(parent)?;
    }
    check_directory(dir)
}

/// Load one versioned pack. Never include TOML source lines in errors.
pub fn load_policy(dir: &Path, name: &str) -> Result<PolicyPack> {
    ensure!(
        safe_name(name) && policy_directory_present(dir)?,
        "Invalid policy location"
    );
    let path = dir.join(format!("{name}.toml"));
    ensure!(
        fs::symlink_metadata(&path)?.is_file(),
        "Policy must be a regular file"
    );
    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- The name is one safe component under the fixed policy directory, and symlink files are rejected.
    let content = fs::read_to_string(path).context("Cannot read policy")?;
    let pack: PolicyPack = toml::from_str(&content).map_err(|e| {
        let line = e.span().map(|span| {
            content.as_bytes()[..span.start]
                .iter()
                .filter(|&&b| b == b'\n')
                .count()
                + 1
        });
        anyhow::anyhow!(
            "Invalid policy syntax, unknown rule or invalid type at line {}",
            line.unwrap_or(1)
        )
    })?;
    ensure!(
        matches!(pack.schema_version, POLICY_SCHEMA_VERSION | STRICT_SCHEMA),
        "Unsupported policy schema version"
    );
    ensure!(
        pack.allowed_source_hosts.is_empty() || pack.schema_version == STRICT_SCHEMA,
        "allowed_source_hosts requires policy schema version 2"
    );
    for path in pack.required_instructions.iter().chain(
        pack.expected_destinations
            .values()
            .flat_map(|targets| targets.values()),
    ) {
        ensure!(
            path.split('/').all(safe_path_component),
            "Invalid project-relative policy path"
        );
    }
    ensure!(
        pack.required_skills
            .iter()
            .all(|id| safe_path_component(id)),
        "Invalid required skill name"
    );
    ensure!(
        pack.guidance
            .as_ref()
            .is_none_or(|g| !g.trim().is_empty() && !g.chars().any(char::is_control)),
        "Invalid guidance label"
    );
    Ok(pack)
}

/// List policy packs in stable filename order.
pub fn list_policies(dir: &Path) -> Result<Vec<String>> {
    if !policy_directory_present(dir)? {
        return Ok(Vec::new());
    }
    let mut names = Vec::new();
    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- The CLI supplies the policy directory below the canonical selected project root; this only enumerates names.
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "toml") {
            let name = path
                .file_stem()
                .and_then(|v| v.to_str())
                .filter(|v| safe_name(v))
                .context("Invalid policy filename")?;
            ensure!(
                entry.file_type()?.is_file(),
                "Policy must be a regular file"
            );
            names.push(name.to_owned());
        }
    }
    names.sort();
    Ok(names)
}

fn finding(
    rule: &str,
    severity: Severity,
    source: &str,
    target: &str,
    message: impl Into<String>,
) -> Diagnostic {
    Diagnostic {
        rule_id: rule.into(),
        severity,
        source_path: source.into(),
        target: Some(target.into()),
        span: None,
        message: message.into(),
        evidence: None,
        fingerprint: format!("{rule}:{target}"),
    }
}

fn regular_input(root: &Path, relative: &str) -> bool {
    let Ok(canonical_root) = root.canonicalize() else {
        return false;
    };
    let mut current = canonical_root.clone();
    for part in relative.split('/') {
        if !safe_path_component(part) {
            return false;
        }
        current.push(part);
        let Ok(meta) = fs::symlink_metadata(&current) else {
            return false;
        };
        if meta.is_symlink() {
            return false;
        }
    }
    let Ok(canonical_path) = current.canonicalize() else {
        return false;
    };
    canonical_path.starts_with(canonical_root) && canonical_path.is_file()
}

fn installed_skills(root: &Path) -> Result<BTreeMap<String, String>> {
    let mut skills = BTreeMap::new();
    let dir = root.join(".agents/skills");
    if !check_directory(&root.join(".agents"))? || !check_directory(&dir)? {
        return Ok(skills);
    }
    // nosemgrep: rust.actix.path-traversal.tainted-path.tainted-path -- The directory is fixed under the project root and checked without following symlinks; entries are names and file types only.
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| anyhow::anyhow!("Invalid skill name"))?;
        if name == "registry.json" {
            continue;
        }
        ensure!(safe_path_component(&name), "Invalid skill name");
        let kind = entry.file_type()?;
        ensure!(kind.is_file() || kind.is_dir(), "Unexpected skill entry");
        let id = if kind.is_file() {
            name.strip_suffix(".md").unwrap_or(&name)
        } else {
            &name
        };
        ensure!(
            skills
                .insert(id.to_owned(), format!(".agents/skills/{name}"))
                .is_none(),
            "Ambiguous skill ID"
        );
    }
    Ok(skills)
}

struct Evaluation<'a> {
    root: &'a Path,
    config: &'a Config,
    origins: &'a BTreeMap<String, String>,
    source: &'a str,
    plugins: OnceCell<
        Result<(
            crate::plugins::PluginStatusReport,
            crate::plugins::PluginLock,
        )>,
    >,
    skills: OnceCell<Result<BTreeMap<String, String>>>,
}

fn normalize_destination(value: &str) -> Option<String> {
    let value = value.replace('\\', "/");
    let mut chars = value.chars();
    if value.starts_with('/')
        || matches!((chars.next(), chars.next()), (Some(drive), Some(':')) if drive.is_ascii_alphabetic())
    {
        return None;
    }

    let mut components = Vec::new();
    for component in value.split('/') {
        match component {
            "" | ".." => return None,
            "." => {}
            component if safe_path_component(component) => components.push(component),
            _ => return None,
        }
    }
    Some(components.join("/"))
}

impl Evaluation<'_> {
    fn origin(&self, key: &str) -> String {
        self.origins
            .get(key)
            .map(|p| format!(".agents/profiles/{p}.toml"))
            .unwrap_or_else(|| self.source.to_string())
    }

    fn origin_with_fallback(&self, key: &str, fallback: &str) -> String {
        self.origins
            .get(key)
            .or_else(|| self.origins.get(fallback))
            .map(|p| format!(".agents/profiles/{p}.toml"))
            .unwrap_or_else(|| self.source.to_string())
    }

    fn check_destinations(&self, pack: &PolicyPack, findings: &mut Vec<Diagnostic>) {
        for (agent, targets) in &pack.expected_destinations {
            let enabled = self
                .config
                .agents
                .get(agent)
                .filter(|config| config.enabled);
            for (name, expected) in targets {
                let key = format!("agents.{agent}.targets.{name}");
                let agent_key = format!("agents.{agent}");
                let target = enabled.and_then(|config| config.targets.get(name));
                if !target.is_some_and(|t| {
                    normalize_destination(&t.destination).as_deref() == Some(expected.as_str())
                }) {
                    let source = if enabled.is_none() {
                        self.origin(&agent_key)
                    } else {
                        self.origin_with_fallback(&key, &agent_key)
                    };
                    findings.push(finding(
                        "expected-destinations",
                        Severity::Error,
                        &source,
                        &key,
                        format!("Missing or mismatched destination for '{key}'"),
                    ));
                }
            }
        }
    }

    fn evaluate(&self, name: &str, pack: &PolicyPack) -> PolicyReport {
        let mut findings = Vec::new();
        let path = format!(".agents/policies/{name}.toml");
        if !pack.enabled {
            return PolicyReport::from_diagnostics(
                name.into(),
                vec![finding(
                    "policy-disabled",
                    Severity::Error,
                    &path,
                    name,
                    "Policy disabled. Review this pack before proceeding.",
                )],
            );
        }
        if !pack.allowed_source_hosts.is_empty() && pack.schema_version != STRICT_SCHEMA {
            return PolicyReport::from_diagnostics(
                name.into(),
                vec![finding(
                    "policy-parse",
                    Severity::Error,
                    &path,
                    "allowed_source_hosts",
                    "allowed_source_hosts requires policy schema version 2",
                )],
            );
        }
        let strict = pack.schema_version == STRICT_SCHEMA;
        let limit = if strict {
            Severity::Error
        } else {
            Severity::Warning
        };
        self.check_agents(pack, limit, &mut findings);
        self.check_destinations(pack, &mut findings);
        self.check_servers(pack, limit, &mut findings);
        for file in &pack.required_instructions {
            if !regular_input(self.root, file) {
                findings.push(finding(
                    "required-instructions",
                    Severity::Error,
                    file,
                    file,
                    format!("Missing or unsafe instruction file '{file}'"),
                ));
            }
        }
        if !pack.required_skills.is_empty()
            || !pack.allowed_skills.is_empty()
            || !pack.denied_skills.is_empty()
        {
            check_skills(self, pack, limit, &mut findings);
        }
        if let Some(guidance) = &pack.guidance {
            findings.push(finding(
                "advisory-guidance",
                Severity::Warning,
                &path,
                name,
                format!("Advisory guidance only: {guidance}. Model behavior is not verified."),
            ));
        }
        findings.sort_by(|a, b| {
            (&a.rule_id, &a.target, &a.source_path).cmp(&(&b.rule_id, &b.target, &b.source_path))
        });
        findings.dedup();
        PolicyReport::from_diagnostics(name.into(), findings)
    }

    fn check_agents(&self, pack: &PolicyPack, limit: Severity, findings: &mut Vec<Diagnostic>) {
        for (id, agent) in &self.config.agents {
            let key = format!("agents.{id}");
            let source = self.origin(&key);
            if excluded(&pack.allowed_agents, id) {
                findings.push(finding(
                    "allowed-agents",
                    Severity::Error,
                    &source,
                    &key,
                    format!("Agent '{id}' is outside the allowlist"),
                ));
            }
            if pack.denied_agents.contains(id) {
                findings.push(finding(
                    "denied-agents",
                    Severity::Error,
                    &source,
                    &key,
                    format!("Agent '{id}' is denied"),
                ));
            }
            if pack.require_agent_descriptions && agent.description.is_empty() {
                findings.push(finding(
                    "require-agent-descriptions",
                    if pack.schema_version == STRICT_SCHEMA {
                        Severity::Error
                    } else {
                        Severity::Info
                    },
                    &source,
                    &key,
                    format!("Agent '{id}' lacks a description"),
                ));
            }
            if pack.require_agent_targets && agent.targets.is_empty() {
                findings.push(finding(
                    "require-agent-targets",
                    limit,
                    &source,
                    &key,
                    format!("Agent '{id}' lacks targets"),
                ));
            }
            if agent.enabled {
                for target in &pack.required_targets {
                    if !agent.targets.contains_key(target) {
                        let target_key = format!("{key}.targets.{target}");
                        findings.push(finding(
                            "required-targets",
                            Severity::Error,
                            &self.origin_with_fallback(&target_key, &key),
                            &target_key,
                            format!("Agent '{id}' lacks target '{target}'"),
                        ));
                    }
                }
            }
        }
        let agents = self.config.agents.len();
        if pack.max_agents.is_some_and(|max| agents > max) {
            findings.push(finding(
                "max-agents",
                limit,
                self.source,
                "agents",
                format!("{agents} configured agents exceed the limit"),
            ));
        }
    }

    fn check_servers(&self, pack: &PolicyPack, limit: Severity, findings: &mut Vec<Diagnostic>) {
        let mut servers = BTreeSet::new();
        for (id, server) in &self.config.mcp_servers {
            let key = format!("mcp_servers.{id}");
            let source = self.origin(&key);
            check_server(pack, id, server, &source, limit, findings);
            servers.insert(id.clone());
        }
        let plugins = &self.config.plugins;
        for (id, market) in &plugins.marketplaces {
            if market.source.contains("://") {
                check_host(
                    pack,
                    &market.source,
                    self.source,
                    &format!("plugins.marketplaces.{id}"),
                    findings,
                );
            }
        }
        if plugins.enabled && !plugins.selections.is_empty() && pack.schema_version == STRICT_SCHEMA
        {
            let inventory = self.plugins.get_or_init(|| {
                crate::plugins::PluginManager::new(
                    self.root.to_owned(),
                    self.root.join(self.source),
                    plugins.clone(),
                )
                .inspect_with_lock_read_only()
            });
            match inventory {
                Err(_) => findings.push(finding(
                    "plugin-inventory",
                    Severity::Error,
                    self.source,
                    "plugins",
                    "Cannot verify selected plugins offline",
                )),
                Ok((report, lock)) => {
                    // Restore follows the recorded source even when the marketplace has changed.
                    for selection in &plugins.selections {
                        let key = selection.key();
                        if let Some(pin) = lock.plugins.get(&key)
                            && pin.source.kind == crate::plugins::LockedSourceKind::Git
                        {
                            let config_dir =
                                Path::new(self.source).parent().unwrap_or(Path::new(""));
                            let path = config_dir.join(&plugins.lockfile);
                            check_host(
                                pack,
                                &pin.source.location,
                                &path.to_string_lossy().replace('\\', "/"),
                                &format!("plugins.{key}"),
                                findings,
                            );
                        }
                    }
                    for plugin in &report.servers {
                        if matches!(plugin.approval, crate::plugins::PluginMcpApproval::Allowed) {
                            check_server(
                                pack,
                                &plugin.name,
                                &plugin.server,
                                self.source,
                                limit,
                                findings,
                            );
                            servers.insert(plugin.name.clone());
                        }
                    }
                }
            }
        }
        if pack.max_mcp_servers.is_some_and(|max| servers.len() > max) {
            findings.push(finding(
                "max-mcp-servers",
                limit,
                self.source,
                "mcp_servers",
                format!("{} configured MCP servers exceed the limit", servers.len()),
            ));
        }
    }
}

fn excluded(allowed: &[String], id: &str) -> bool {
    !allowed.is_empty() && !allowed.iter().any(|a| a == id)
}

fn check_host(
    pack: &PolicyPack,
    value: &str,
    source: &str,
    key: &str,
    findings: &mut Vec<Diagnostic>,
) {
    if pack.schema_version != STRICT_SCHEMA || pack.allowed_source_hosts.is_empty() {
        return;
    }
    let allowed = url::Url::parse(value).ok().is_some_and(|url| {
        url.host_str().is_some_and(|host| {
            pack.allowed_source_hosts
                .iter()
                .any(|h| h.eq_ignore_ascii_case(host))
        })
    });
    if !allowed {
        findings.push(finding(
            "allowed-source-hosts",
            Severity::Error,
            source,
            key,
            format!("Source host for '{key}' is unknown or outside the allowlist"),
        ));
    }
}

fn check_server(
    pack: &PolicyPack,
    id: &str,
    server: &crate::config::McpServerConfig,
    source: &str,
    limit: Severity,
    findings: &mut Vec<Diagnostic>,
) {
    let key = format!("mcp_servers.{id}");
    if excluded(&pack.allowed_mcp_servers, id) {
        findings.push(finding(
            "allowed-mcp-servers",
            limit,
            source,
            &key,
            format!("MCP server '{id}' is outside the allowlist"),
        ));
    }
    if pack.denied_mcp_servers.iter().any(|s| s == id) {
        findings.push(finding(
            "denied-mcp-servers",
            Severity::Error,
            source,
            &key,
            format!("MCP server '{id}' is denied"),
        ));
    }
    if let Some(url) = &server.url {
        check_host(pack, url, source, &key, findings);
    }
}

fn check_skills(
    context: &Evaluation<'_>,
    pack: &PolicyPack,
    limit: Severity,
    findings: &mut Vec<Diagnostic>,
) {
    let root = context.root;
    let Ok(skills) = context.skills.get_or_init(|| installed_skills(root)) else {
        findings.push(finding(
            "skill-inventory",
            Severity::Error,
            ".agents/skills",
            "skills",
            "Cannot safely inventory skills",
        ));
        return;
    };
    for (id, path) in skills {
        if excluded(&pack.allowed_skills, id) {
            findings.push(finding(
                "allowed-skills",
                limit,
                path,
                id,
                format!("Skill '{id}' is outside the allowlist"),
            ));
        }
        if pack.denied_skills.contains(id) {
            findings.push(finding(
                "denied-skills",
                Severity::Error,
                path,
                id,
                format!("Skill '{id}' is denied"),
            ));
        }
    }
    for id in &pack.required_skills {
        let path = format!(".agents/skills/{id}/SKILL.md");
        if !regular_input(root, &path) && !regular_input(root, &format!(".agents/skills/{id}.md")) {
            findings.push(finding(
                "required-skills",
                Severity::Error,
                &path,
                id,
                format!("Missing required skill '{id}'"),
            ));
        }
    }
}

/// Evaluate an in-memory pack against a config.
pub fn evaluate_policy(policy: &PolicyPack, config: &Config, project_root: &Path) -> PolicyReport {
    Evaluation {
        root: project_root,
        config,
        origins: &BTreeMap::new(),
        source: ".agents/agentsync.toml",
        plugins: OnceCell::new(),
        skills: OnceCell::new(),
    }
    .evaluate("policy", policy)
}

/// Get the policies directory for a project.
pub fn policies_dir_for_project(project_root: &Path) -> PathBuf {
    project_root.join(".agents").join(POLICIES_DIR)
}

/// Evaluate all policy packs against a config.
pub fn evaluate_all_policies(project_root: &Path, config: &Config) -> Result<Vec<PolicyReport>> {
    let names = list_policies(&policies_dir_for_project(project_root))?;
    evaluate_resolved_policies(project_root, config, &BTreeMap::new(), &names)
}

/// Check every listed pack independently. A later pack cannot cancel another pack's findings.
pub fn evaluate_resolved_policies(
    root: &Path,
    config: &Config,
    origins: &BTreeMap<String, String>,
    names: &[String],
) -> Result<Vec<PolicyReport>> {
    let dir = policies_dir_for_project(root);
    let source = if root.join(".agents/agentsync.toml").try_exists()? {
        ".agents/agentsync.toml"
    } else {
        "agentsync.toml"
    };
    let context = Evaluation {
        root,
        config,
        origins,
        source,
        plugins: OnceCell::new(),
        skills: OnceCell::new(),
    };
    let mut reports = Vec::new();
    for name in names {
        reports.push(match load_policy(&dir, name) {
            Ok(pack) => context.evaluate(name, &pack),
            Err(e) => PolicyReport::from_diagnostics(
                name.clone(),
                vec![finding(
                    "policy-parse",
                    Severity::Error,
                    &format!(".agents/policies/{name}.toml"),
                    name,
                    e.to_string(),
                )],
            ),
        });
    }
    Ok(reports)
}
#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn create_test_policies(temp_dir: &TempDir, policies: &[(&str, &str)]) {
        let policies_dir = temp_dir.path().join(POLICIES_DIR);
        fs::create_dir_all(&policies_dir).unwrap();
        for (name, content) in policies {
            let path = policies_dir.join(format!("{name}.toml"));
            fs::write(&path, *content).unwrap();
        }
    }

    fn config_with_agents(agent_names: &[&str]) -> Config {
        let mut config = Config::default();
        for name in agent_names {
            let agent = crate::config::AgentConfig::default();
            config.agents.insert(name.to_string(), agent);
        }
        config
    }

    #[test]
    fn test_allowed_agents_pass() {
        let policy = PolicyPack {
            allowed_agents: vec!["claude".to_string(), "copilot".to_string()],
            ..Default::default()
        };
        let config = config_with_agents(&["claude", "copilot"]);
        let report = evaluate_policy(&policy, &config, Path::new("/tmp"));
        assert!(report.passed());
    }

    #[test]
    fn test_allowed_agents_fail() {
        let policy = PolicyPack {
            allowed_agents: vec!["claude".to_string()],
            ..Default::default()
        };
        let config = config_with_agents(&["claude", "codex"]);
        let report = evaluate_policy(&policy, &config, Path::new("/tmp"));
        assert!(!report.passed());
        assert_eq!(report.total, 1);
    }

    #[test]
    fn test_denied_agents() {
        let policy = PolicyPack {
            denied_agents: vec!["codex".to_string()],
            ..Default::default()
        };
        let config = config_with_agents(&["claude", "codex"]);
        let report = evaluate_policy(&policy, &config, Path::new("/tmp"));
        assert!(!report.passed());
    }

    #[test]
    fn test_max_agents() {
        let policy = PolicyPack {
            max_agents: Some(2),
            ..Default::default()
        };
        let config = config_with_agents(&["claude", "copilot", "codex"]);
        let report = evaluate_policy(&policy, &config, Path::new("/tmp"));
        assert!(report.passed()); // Warning, not error
        assert_eq!(report.total, 1);
    }

    #[test]
    fn test_require_agent_descriptions() {
        let policy = PolicyPack {
            require_agent_descriptions: true,
            ..Default::default()
        };
        let config = config_with_agents(&["claude"]);
        let report = evaluate_policy(&policy, &config, Path::new("/tmp"));
        assert!(report.passed()); // Info, not error
        assert_eq!(report.total, 1);
    }

    #[test]
    fn test_list_policies() {
        let temp_dir = TempDir::new().unwrap();
        create_test_policies(
            &temp_dir,
            &[
                ("security", r#"description = "Security policy""#),
                ("compliance", r#"description = "Compliance policy""#),
            ],
        );
        let policies_dir = temp_dir.path().join(POLICIES_DIR);
        let policies = list_policies(&policies_dir).unwrap();
        assert_eq!(policies, vec!["compliance", "security"]);
    }

    #[test]
    fn test_load_policy() {
        let temp_dir = TempDir::new().unwrap();
        create_test_policies(
            &temp_dir,
            &[(
                "test",
                r#"
description = "Test policy"
allowed_agents = ["claude", "copilot"]
max_agents = 5
require_agent_descriptions = true
"#,
            )],
        );
        let policies_dir = temp_dir.path().join(POLICIES_DIR);
        let policy = load_policy(&policies_dir, "test").unwrap();
        assert_eq!(policy.description, "Test policy");
        assert_eq!(policy.allowed_agents, vec!["claude", "copilot"]);
        assert_eq!(policy.max_agents, Some(5));
        assert!(policy.require_agent_descriptions);
    }

    #[test]
    fn test_denied_skills() {
        let temp_dir = TempDir::new().unwrap();
        let skills_dir = temp_dir.path().join(".agents").join("skills");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(skills_dir.join("dangerous"), "").unwrap();
        fs::write(skills_dir.join("safe"), "").unwrap();
        let policy = PolicyPack {
            denied_skills: vec!["dangerous".to_string()],
            ..Default::default()
        };
        let config = Config::default();
        let report = evaluate_policy(&policy, &config, temp_dir.path());
        assert!(!report.passed());
        assert_eq!(report.total, 1);
    }

    #[test]
    fn test_allowed_skills() {
        let temp_dir = TempDir::new().unwrap();
        let skills_dir = temp_dir.path().join(".agents").join("skills");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(skills_dir.join("allowed-skill"), "").unwrap();
        fs::write(skills_dir.join("forbidden-skill"), "").unwrap();
        let policy = PolicyPack {
            allowed_skills: vec!["allowed-skill".to_string()],
            ..Default::default()
        };
        let config = Config::default();
        let report = evaluate_policy(&policy, &config, temp_dir.path());
        assert!(report.passed()); // Warning, not error
        assert_eq!(report.total, 1);
    }

    fn make_mcp_config() -> crate::config::McpServerConfig {
        crate::config::McpServerConfig {
            command: None,
            args: Vec::new(),
            env: std::collections::BTreeMap::new(),
            url: None,
            headers: std::collections::BTreeMap::new(),
            transport_type: None,
            disabled: false,
        }
    }

    #[test]
    fn test_denied_mcp_servers() {
        let mut config = Config::default();
        config
            .mcp_servers
            .insert("bad-server".to_string(), make_mcp_config());
        let policy = PolicyPack {
            denied_mcp_servers: vec!["bad-server".to_string()],
            ..Default::default()
        };
        let report = evaluate_policy(&policy, &config, Path::new("/tmp"));
        assert!(!report.passed());
    }

    #[test]
    fn test_allowed_mcp_servers() {
        let mut config = Config::default();
        config
            .mcp_servers
            .insert("good-server".to_string(), make_mcp_config());
        config
            .mcp_servers
            .insert("unknown-server".to_string(), make_mcp_config());
        let policy = PolicyPack {
            allowed_mcp_servers: vec!["good-server".to_string()],
            ..Default::default()
        };
        let report = evaluate_policy(&policy, &config, Path::new("/tmp"));
        assert!(report.passed()); // Warning, not error
        assert_eq!(report.total, 1);
    }

    #[test]
    fn test_max_mcp_servers() {
        let mut config = Config::default();
        config
            .mcp_servers
            .insert("server1".to_string(), make_mcp_config());
        config
            .mcp_servers
            .insert("server2".to_string(), make_mcp_config());
        config
            .mcp_servers
            .insert("server3".to_string(), make_mcp_config());
        let policy = PolicyPack {
            max_mcp_servers: Some(2),
            ..Default::default()
        };
        let report = evaluate_policy(&policy, &config, Path::new("/tmp"));
        assert!(report.passed()); // Warning, not error
        assert_eq!(report.total, 1);
    }

    #[test]
    fn test_require_agent_targets() {
        let policy = PolicyPack {
            require_agent_targets: true,
            ..Default::default()
        };
        let config = config_with_agents(&["claude"]);
        let report = evaluate_policy(&policy, &config, Path::new("/tmp"));
        assert!(report.passed()); // Warning, not error
        assert_eq!(report.total, 1);
    }

    #[test]
    fn test_policy_report_from_diagnostics() {
        let diags = vec![
            Diagnostic {
                rule_id: "test".to_string(),
                target: None,
                severity: Severity::Error,
                source_path: "test.toml".to_string(),
                span: None,
                message: "error".to_string(),
                evidence: None,
                fingerprint: "test".to_string(),
            },
            Diagnostic {
                rule_id: "test2".to_string(),
                target: None,
                severity: Severity::Warning,
                source_path: "test.toml".to_string(),
                span: None,
                message: "warning".to_string(),
                evidence: None,
                fingerprint: "test2".to_string(),
            },
        ];
        let report = PolicyReport::from_diagnostics("test".to_string(), diags);
        assert_eq!(report.total, 2);
        assert_eq!(*report.counts.get(&Severity::Error).unwrap(), 1);
        assert_eq!(*report.counts.get(&Severity::Warning).unwrap(), 1);
        assert!(!report.passed());
    }

    #[test]
    fn test_policy_report_passed() {
        let report = PolicyReport::from_diagnostics("test".to_string(), vec![]);
        assert!(report.passed());
    }

    #[test]
    fn test_list_policies_empty_dir() {
        let temp_dir = TempDir::new().unwrap();
        let policies_dir = temp_dir.path().join(POLICIES_DIR);
        fs::create_dir_all(&policies_dir).unwrap();
        let policies = list_policies(&policies_dir).unwrap();
        assert!(policies.is_empty());
    }

    #[test]
    fn test_list_policies_nonexistent() {
        let temp_dir = TempDir::new().unwrap();
        let policies_dir = temp_dir.path().join(POLICIES_DIR);
        let policies = list_policies(&policies_dir).unwrap();
        assert!(policies.is_empty());
    }

    #[test]
    fn test_load_policy_not_found() {
        let temp_dir = TempDir::new().unwrap();
        let policies_dir = temp_dir.path().join(POLICIES_DIR);
        fs::create_dir_all(&policies_dir).unwrap();
        let result = load_policy(&policies_dir, "missing");
        assert!(result.is_err());
    }

    #[test]
    fn test_load_policy_invalid_toml() {
        let temp_dir = TempDir::new().unwrap();
        create_test_policies(&temp_dir, &[("bad", "not valid toml [[[")]);
        let policies_dir = temp_dir.path().join(POLICIES_DIR);
        let result = load_policy(&policies_dir, "bad");
        assert!(result.is_err());
    }

    #[test]
    fn test_evaluate_all_policies() {
        let temp_dir = TempDir::new().unwrap();
        // create_test_policies creates at temp_dir/policies, but evaluate_all_policies
        // looks at temp_dir/.agents/policies — so we need to create the right structure
        let policies_dir = temp_dir.path().join(".agents").join(POLICIES_DIR);
        fs::create_dir_all(&policies_dir).unwrap();
        fs::write(
            policies_dir.join("strict.toml"),
            r#"
description = "Strict policy"
allowed_agents = ["claude"]
"#,
        )
        .unwrap();
        let mut config = Config::default();
        config
            .agents
            .insert("claude".to_string(), crate::config::AgentConfig::default());
        let reports = evaluate_all_policies(temp_dir.path(), &config).unwrap();
        assert_eq!(reports.len(), 1);
        assert!(reports[0].passed());
    }

    #[test]
    fn test_evaluate_all_policies_no_dir() {
        let temp_dir = TempDir::new().unwrap();
        let config = Config::default();
        let reports = evaluate_all_policies(temp_dir.path(), &config).unwrap();
        assert!(reports.is_empty());
    }

    #[test]
    fn test_evaluate_all_policies_with_bad_policy() {
        let temp_dir = TempDir::new().unwrap();
        let policies_dir = temp_dir.path().join(".agents").join(POLICIES_DIR);
        fs::create_dir_all(&policies_dir).unwrap();
        fs::write(policies_dir.join("broken.toml"), "invalid [[[ toml").unwrap();
        let config = Config::default();
        let reports = evaluate_all_policies(temp_dir.path(), &config).unwrap();
        assert_eq!(reports.len(), 1);
        assert!(!reports[0].passed());
    }

    #[test]
    fn test_policies_dir_for_project() {
        let root = Path::new("/tmp/test");
        let dir = policies_dir_for_project(root);
        assert_eq!(dir, Path::new("/tmp/test/.agents/policies"));
    }

    #[test]
    fn test_policy_pack_default() {
        let policy = PolicyPack::default();
        assert_eq!(policy.schema_version, POLICY_SCHEMA_VERSION);
        assert!(policy.allowed_agents.is_empty());
        assert!(policy.denied_agents.is_empty());
        assert_eq!(policy.max_agents, None);
        assert!(!policy.require_agent_descriptions);
        assert!(!policy.require_agent_targets);
    }

    #[test]
    fn test_policy_pack_deserialize() {
        let toml_str = r#"
description = "Full policy"
allowed_agents = ["claude", "copilot"]
denied_agents = ["codex"]
allowed_skills = ["skill-a"]
denied_skills = ["skill-b"]
allowed_mcp_servers = ["server-a"]
denied_mcp_servers = ["server-b"]
max_agents = 10
max_mcp_servers = 5
require_agent_descriptions = true
require_agent_targets = true
"#;
        let policy: PolicyPack = toml::from_str(toml_str).unwrap();
        assert_eq!(policy.description, "Full policy");
        assert_eq!(policy.allowed_agents, vec!["claude", "copilot"]);
        assert_eq!(policy.denied_agents, vec!["codex"]);
        assert_eq!(policy.max_agents, Some(10));
        assert_eq!(policy.max_mcp_servers, Some(5));
        assert!(policy.require_agent_descriptions);
        assert!(policy.require_agent_targets);
    }

    #[test]
    fn test_policy_report_serialize() {
        let report = PolicyReport::from_diagnostics("test".to_string(), vec![]);
        let json = serde_json::to_string(&report).unwrap();
        assert!(json.contains("test"));
        assert!(json.contains("0"));
    }

    #[test]
    fn test_evaluate_empty_policy() {
        let policy = PolicyPack::default();
        let config = Config::default();
        let report = evaluate_policy(&policy, &config, Path::new("/tmp"));
        assert!(report.passed());
        assert_eq!(report.total, 0);
    }

    #[test]
    fn test_evaluate_multiple_violations() {
        let policy = PolicyPack {
            allowed_agents: vec!["claude".to_string()],
            denied_agents: vec!["codex".to_string()],
            max_agents: Some(1),
            require_agent_descriptions: true,
            require_agent_targets: true,
            ..Default::default()
        };
        let config = config_with_agents(&["claude", "copilot", "codex"]);
        let report = evaluate_policy(&policy, &config, Path::new("/tmp"));
        assert!(!report.passed());
        assert!(report.total > 3); // Multiple violations
    }
}
