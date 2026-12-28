//! Offline ownership checks. Never include config values or parser errors in reports.
use super::*;
use crate::mcp_ownership::{OwnershipRecord, sha256_bytes};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum State {
    InSync,
    Untracked,
    FormatOnly,
    Missing,
    MissingChanged,
    Modified,
    Unverified,
    JournalError,
    Repaired,
}

impl State {
    pub(super) fn validate(self, agent: McpAgent, path: &Path, allow_rebase: bool) -> Result<()> {
        if self.blocked() && !allow_rebase {
            anyhow::bail!(
                "MCP config {} no longer matches its ownership journal; refusing to rebase ownership snapshot. {} Run agentsync doctor --mcp --agents {} for details.",
                path.display(),
                self.advice(),
                agent.id()
            );
        }
        Ok(())
    }
    pub(super) fn classify(
        record: Option<&OwnershipRecord>,
        current: Option<&str>,
        generated: &str,
        agent: McpAgent,
        pending: bool,
    ) -> Self {
        let Some(record) = record else {
            return Self::Untracked;
        };
        let hash = current.map(|s| sha256_bytes(s.as_bytes()));
        if hash.as_deref() == Some(&record.applied_sha256)
            || ((pending || hash.is_some()) && hash == record.pre_write_sha256)
        {
            return Self::InSync;
        }
        let exact = sha256_bytes(generated.as_bytes()) == record.applied_sha256;
        match current {
            None if exact => Self::Missing,
            None => Self::MissingChanged,
            Some(text) if exact && equivalent(agent, text, generated) => Self::FormatOnly,
            Some(_) => Self::Modified,
        }
    }

    pub(super) fn repairable(self) -> bool {
        matches!(self, Self::Missing | Self::FormatOnly)
    }
    pub(super) fn blocked(self) -> bool {
        matches!(
            self,
            Self::Modified
                | Self::Missing
                | Self::MissingChanged
                | Self::Unverified
                | Self::JournalError
        )
    }
    pub(super) fn advice(self) -> &'static str {
        match self {
            Self::InSync => "Ownership verified.",
            Self::Untracked => "No ownership record. Review apply --dry-run before initial sync.",
            Self::Missing => {
                "File missing. Use agentsync doctor --mcp --fix with --agents to restore only the selected verified output."
            }
            Self::MissingChanged => {
                "File missing and generated output differs. Review the project configuration and restore a backup."
            }
            Self::FormatOnly => "Only formatting changed. Apply will restore the verified format.",
            Self::Modified => {
                "Content differs. Review and back up local edits before using apply --rebase-mcp-journal. Revert can discard intervening edits."
            }
            Self::JournalError => {
                "Cannot read the ownership journal. Check permissions and restore a valid project journal from backup before retrying."
            }
            Self::Unverified => {
                "Cannot verify the file or journal. Check syntax, path safety and permissions before retrying."
            }
            Self::Repaired => "Restored the verified output.",
        }
    }
}

// Compare whole documents, never just known MCP fields. Reject comments and
// ambiguous JSON objects rather than silently dropping user input.
fn equivalent(agent: McpAgent, current: &str, expected: &str) -> bool {
    if agent == McpAgent::CodexCli {
        return !current.contains('#')
            && matches!((current.parse::<TomlTable>(),expected.parse::<TomlTable>()),(Ok(a),Ok(b)) if a==b);
    }
    matches!((strict_json(current),strict_json(expected)),(Some(a),Some(b)) if a==b)
}

fn strict_json(text: &str) -> Option<Value> {
    let value: Value = serde_json::from_str(text).ok()?;
    // Each object key has exactly one colon outside strings. A duplicate
    // disappears during parsing, so the counts would no longer match.
    fn keys(v: &Value) -> Option<usize> {
        match v {
            Value::Object(map) => map.values().try_fold(map.len(), |n, v| Some(n + keys(v)?)),
            Value::Array(items) => items.iter().try_fold(0, |n, v| Some(n + keys(v)?)),
            Value::Number(n) if n.is_f64() => None,
            _ => Some(0),
        }
    }
    let mut count = 0;
    let mut quoted = false;
    let mut escaped = false;
    for byte in text.bytes() {
        if escaped {
            escaped = false;
            continue;
        }
        match byte {
            b'\\' if quoted => escaped = true,
            b'"' => quoted = !quoted,
            b':' if !quoted => count += 1,
            _ => {}
        }
    }
    (count == keys(&value)?).then_some(value)
}

/// Redacted ownership check for a single destination.
#[derive(Debug, Serialize)]
pub struct McpCheck {
    agent: &'static str,
    path: PathBuf,
    pub(super) status: State,
    differing_fields: BTreeSet<&'static str>,
    advice: &'static str,
}

impl McpCheck {
    pub(super) fn record(
        &mut self,
        state: State,
        current: Option<&str>,
        rendered: &str,
        agent: McpAgent,
    ) {
        self.status = state;
        if state == State::Modified
            && let Some(text) = current
        {
            let formatter = agent.formatter();
            if let (Ok(before), Ok(after)) = (
                formatter.parse_existing(text),
                formatter.parse_existing(rendered),
            ) {
                for (id, server) in &before {
                    if let Some(expected) = after.get(id) {
                        for key in [
                            "command",
                            "args",
                            "url",
                            "env",
                            "headers",
                            "trust",
                            "enabled",
                            "type",
                            "transport",
                            "disabled",
                            "autoApprove",
                        ] {
                            if server.get(key) != expected.get(key) {
                                self.differing_fields.insert(key);
                            }
                        }
                    } else {
                        self.differing_fields.insert("servers");
                    }
                }
                if after.keys().any(|id| !before.contains_key(id)) {
                    self.differing_fields.insert("servers");
                }
            }
        }
    }

    /// Whether this check requires attention before applying.
    pub fn blocked(&self) -> bool {
        self.status.blocked()
    }
    /// Display a human-readable diagnostic without configuration values.
    pub fn message(&self) -> String {
        let mut msg = format!("{} ({}) — {}", self.agent, self.path.display(), self.advice);
        if !self.differing_fields.is_empty() {
            msg.push_str(&format!(
                " Fields differing from generated output: {}.",
                self.differing_fields
                    .iter()
                    .copied()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        msg
    }
}

impl crate::Linker {
    /// Inspect all selected MCP destinations offline. Repair only outputs
    /// reproducible byte-for-byte from their last recorded applied hash.
    pub fn doctor_mcp(&self, agents: &[String], fix: bool) -> Result<Vec<McpCheck>> {
        let config = self.config();
        anyhow::ensure!(config.mcp.enabled, "MCP is disabled");
        let mut selected = McpGenerator::get_enabled_agents_from_config(&config.agents);
        for id in agents {
            anyhow::ensure!(
                selected.iter().any(|a| McpAgent::from_id(id) == Some(*a)),
                "Unknown or disabled MCP agent: {id}"
            );
        }
        selected.retain(|a| {
            agents.is_empty() || agents.iter().any(|id| McpAgent::from_id(id) == Some(*a))
        });
        selected.sort_by_key(McpAgent::id);
        let root = self.project_root();
        let store = McpOwnershipStore::open(root)?;
        let mut servers = config.mcp_servers.clone();
        let inventory = crate::plugins::PluginManager::new(
            root.to_owned(),
            self.config_path().to_owned(),
            config.plugins.clone(),
        )
        .inspect_status_report_read_only()?;
        for entry in inventory.servers {
            if matches!(entry.approval, crate::plugins::PluginMcpApproval::Allowed) {
                anyhow::ensure!(
                    servers.get(&entry.name).is_none_or(|v| v == &entry.server),
                    "Conflicting plugin MCP server"
                );
                servers.insert(entry.name, entry.server);
            }
        }
        let generator = McpGenerator::new(servers, config.mcp.merge_strategy);
        let enabled = generator.get_enabled_servers();
        let mut seen = BTreeSet::new();
        let mut checks = Vec::new();
        for agent in selected {
            let Some(path) = agent.resolved_config_path(root) else {
                continue;
            };
            if !seen.insert(path.clone()) {
                continue;
            }
            let owners = config
                .agents
                .keys()
                .filter_map(|id| McpAgent::from_id(id))
                .filter(|a| a.resolved_config_path(root).as_ref() == Some(&path))
                .map(|a| a.id().to_owned())
                .chain(std::iter::once(agent.id().to_owned()))
                .collect();
            let mut check = McpCheck {
                agent: agent.id(),
                path: path.strip_prefix(root).unwrap_or(&path).to_owned(),
                status: State::Untracked,
                differing_fields: BTreeSet::new(),
                advice: "",
            };
            for dry_run in [true, false] {
                let result = generator.generate_for_agent_with_servers_and_hook(
                    agent,
                    root,
                    &enabled,
                    McpGenerationOptions {
                        dry_run,
                        ownership: Some((&store, &owners)),
                        allow_rebase: false,
                        diagnosis: Some(&mut check),
                        after_staging: Box::new(|| Ok(())),
                    },
                );
                if result.is_err() {
                    check.status = if store.read_existing_read_only().is_err() {
                        State::JournalError
                    } else {
                        State::Unverified
                    };
                    break;
                }
                if !fix || !check.status.repairable() {
                    break;
                }
            }
            check.advice = check.status.advice();
            checks.push(check);
        }
        Ok(checks)
    }
}
