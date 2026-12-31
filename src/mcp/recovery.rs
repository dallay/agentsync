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
    ) -> Self {
        let Some(record) = record else {
            return Self::Untracked;
        };
        let hash = current.map(|s| sha256_bytes(s.as_bytes()));
        if hash.as_deref() == Some(&record.applied_sha256) {
            return Self::InSync;
        }
        let exact = sha256_bytes(generated.as_bytes()) == record.applied_sha256;
        match current {
            None if exact => Self::Missing,
            None => Self::MissingChanged,
            Some(text) if exact && equivalent(agent, text, generated) => Self::FormatOnly,
            Some(_) if hash.is_some() && hash == record.pre_write_sha256 => Self::InSync,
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
        return !toml_has_comments(current)
            && matches!(
                (
                    current.parse::<TomlTable>(),
                    expected.parse::<TomlTable>()
                ),
                (Ok(before), Ok(after)) if before == after
            );
    }

    let (Some(current_value), Some(expected_value)) = (strict_json(current), strict_json(expected))
    else {
        return false;
    };
    let mut marker = "__agentsync_exact_json_number__".to_owned();
    while json_contains_marker(&current_value, &marker)
        || json_contains_marker(&expected_value, &marker)
    {
        marker.push('_');
    }
    let (Some(current), Some(expected)) = (
        canonical_json_numbers(current, &marker),
        canonical_json_numbers(expected, &marker),
    ) else {
        return false;
    };
    matches!(
        (
            serde_json::from_str::<Value>(&current),
            serde_json::from_str::<Value>(&expected)
        ),
        (Ok(current), Ok(expected)) if current == expected
    )
}

fn strict_json(text: &str) -> Option<Value> {
    let value: Value = serde_json::from_str(text).ok()?;
    // Each object key has exactly one colon outside strings. A duplicate
    // disappears during parsing, so the counts would no longer match.
    fn keys(v: &Value) -> Option<usize> {
        match v {
            Value::Object(map) => map.values().try_fold(map.len(), |n, v| Some(n + keys(v)?)),
            Value::Array(items) => items.iter().try_fold(0, |n, v| Some(n + keys(v)?)),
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

fn toml_has_comments(text: &str) -> bool {
    #[derive(Clone, Copy)]
    enum StringState {
        Normal,
        Basic,
        Literal,
        MultiBasic,
        MultiLiteral,
    }

    let bytes = text.as_bytes();
    let mut state = StringState::Normal;
    let mut escaped = false;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        match state {
            StringState::Normal => match byte {
                b'#' => return true,
                b'"' if bytes[index..].starts_with(b"\"\"\"") => {
                    state = StringState::MultiBasic;
                    index += 3;
                    continue;
                }
                b'\'' if bytes[index..].starts_with(b"'''") => {
                    state = StringState::MultiLiteral;
                    index += 3;
                    continue;
                }
                b'"' => state = StringState::Basic,
                b'\'' => state = StringState::Literal,
                _ => {}
            },
            StringState::Basic => {
                if escaped {
                    escaped = false;
                } else if byte == b'\\' {
                    escaped = true;
                } else if byte == b'"' {
                    state = StringState::Normal;
                }
            }
            StringState::Literal => {
                if byte == b'\'' {
                    state = StringState::Normal;
                }
            }
            StringState::MultiBasic => {
                if escaped {
                    escaped = false;
                } else if byte == b'\\' {
                    escaped = true;
                } else if byte == b'"' {
                    let mut end = index;
                    while bytes.get(end) == Some(&b'"') {
                        end += 1;
                    }
                    if end - index >= 3 {
                        state = StringState::Normal;
                        index = end;
                        continue;
                    }
                }
            }
            StringState::MultiLiteral => {
                if byte == b'\'' {
                    let mut end = index;
                    while bytes.get(end) == Some(&b'\'') {
                        end += 1;
                    }
                    if end - index >= 3 {
                        state = StringState::Normal;
                        index = end;
                        continue;
                    }
                }
            }
        }
        index += 1;
    }
    false
}

fn json_contains_marker(value: &Value, marker: &str) -> bool {
    match value {
        Value::String(text) => text.contains(marker),
        Value::Array(items) => items.iter().any(|item| json_contains_marker(item, marker)),
        Value::Object(map) => map
            .iter()
            .any(|(key, value)| key.contains(marker) || json_contains_marker(value, marker)),
        _ => false,
    }
}

fn canonical_json_numbers(text: &str, marker: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut canonical = String::with_capacity(text.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => {
                let start = index;
                index += 1;
                let mut escaped = false;
                while index < bytes.len() {
                    let byte = bytes[index];
                    index += 1;
                    if escaped {
                        escaped = false;
                    } else if byte == b'\\' {
                        escaped = true;
                    } else if byte == b'"' {
                        break;
                    }
                }
                canonical.push_str(text.get(start..index)?);
            }
            b'-' | b'0'..=b'9' => {
                let start = index;
                index += 1;
                while index < bytes.len()
                    && matches!(bytes[index], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
                {
                    index += 1;
                }
                let number = canonical_json_number(text.get(start..index)?)?;
                canonical.push('"');
                canonical.push_str(marker);
                canonical.push_str(&number);
                canonical.push('"');
            }
            _ => {
                canonical.push_str(text.get(index..index + 1)?);
                index += 1;
            }
        }
    }
    Some(canonical)
}

fn canonical_json_number(number: &str) -> Option<String> {
    let (negative, unsigned) = number
        .strip_prefix('-')
        .map_or((false, number), |unsigned| (true, unsigned));
    let (mantissa, exponent) = match unsigned.find(['e', 'E']) {
        Some(index) => (
            &unsigned[..index],
            unsigned[index + 1..].parse::<i64>().ok()?,
        ),
        None => (unsigned, 0),
    };
    let (integer, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let mut digits = format!("{integer}{fraction}");
    let Some(first_nonzero) = digits.bytes().position(|byte| byte != b'0') else {
        return Some(format!("{}0", if negative { "-" } else { "" }));
    };
    digits.drain(..first_nonzero);
    let trailing_zeroes = digits
        .bytes()
        .rev()
        .take_while(|byte| *byte == b'0')
        .count();
    digits.truncate(digits.len() - trailing_zeroes);
    let exponent = exponent
        .checked_sub(i64::try_from(fraction.len()).ok()?)?
        .checked_add(i64::try_from(trailing_zeroes).ok()?)?;
    Some(format!(
        "{}{}e{exponent}",
        if negative { "-" } else { "" },
        digits
    ))
}

/// Redacted ownership check for a single destination.
#[derive(Debug, Serialize)]
pub struct McpCheck {
    agent: &'static str,
    path: Option<PathBuf>,
    pub(super) status: State,
    differing_fields: BTreeSet<&'static str>,
    advice: &'static str,
}

impl McpCheck {
    pub(super) fn unresolved(agent: McpAgent) -> Self {
        Self {
            agent: agent.id(),
            path: None,
            status: State::Unverified,
            differing_fields: BTreeSet::new(),
            advice: "Cannot resolve the MCP destination path for this agent; check the OS configuration directory.",
        }
    }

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
                            "environment",
                            "headers",
                            "http_headers",
                            "serverUrl",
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
        let path = self.path.as_deref().map_or_else(
            || "<unresolved destination>".to_owned(),
            |path| path.display().to_string(),
        );
        let mut msg = format!("{} ({}) — {}", self.agent, path, self.advice);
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

fn config_path_for_doctor(
    agent: McpAgent,
    project_root: &Path,
    store: &McpOwnershipStore,
) -> Option<PathBuf> {
    if !matches!(&agent, &McpAgent::KiloCode) {
        return agent.resolved_config_path(project_root);
    }

    let paths = McpAgent::kilo_config_paths(project_root).collect::<Vec<_>>();
    if let Some(path) = paths.iter().find(|path| path.is_file()) {
        return Some(path.clone());
    }
    let manifest = store.read_existing_read_only().ok().flatten();
    paths
        .into_iter()
        .find(|path| {
            manifest.as_ref().is_some_and(|manifest| {
                manifest
                    .configs
                    .contains_key(&store.config_path_id(project_root, path))
            })
        })
        .or_else(|| agent.resolved_config_path(project_root))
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
        let mut plugins = BTreeMap::new();
        let inventory = crate::plugins::PluginManager::new(
            root.to_owned(),
            self.config_path().to_owned(),
            config.plugins.clone(),
        )
        .inspect_status_report_read_only()?;
        for entry in inventory.servers {
            if matches!(entry.approval, crate::plugins::PluginMcpApproval::Allowed) {
                anyhow::ensure!(
                    plugins.get(&entry.name).is_none_or(|v| v == &entry.server),
                    "Conflicting plugin MCP server"
                );
                config.mcp.secret_mode.check_plugin(&entry.server)?;
                plugins.insert(entry.name, entry.server);
            }
        }

        let mut seen = BTreeSet::new();
        let mut checks = Vec::new();
        for agent in selected {
            let Some((_, settings)) = config
                .agents
                .iter()
                .find(|(id, settings)| settings.enabled && McpAgent::from_id(id) == Some(agent))
            else {
                continue;
            };
            if !settings.effective_mcp_enabled(config.mcp.enabled) {
                continue;
            }
            let mut servers = config.project_servers(settings);
            for (name, server) in &plugins {
                anyhow::ensure!(
                    servers.get(name).is_none_or(|v| v == server),
                    "Conflicting plugin MCP server"
                );
                servers.insert(name.clone(), server.clone());
            }
            config.mcp.secret_mode.prepare(agent, &mut servers)?;
            let generator = McpGenerator::new(
                servers,
                settings.effective_mcp_merge_strategy(config.mcp.merge_strategy, false),
            );
            let enabled = generator.get_enabled_servers();
            let Some(path) = config_path_for_doctor(agent, root, &store) else {
                checks.push(McpCheck::unresolved(agent));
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
                path: Some(path.strip_prefix(root).unwrap_or(&path).to_owned()),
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
                        config_path_override: Some(path.clone()),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_creation_without_destination_is_missing() {
        let generated = r#"{"mcpServers":{"tool":{"command":"pnpm"}}}"#;
        let record = OwnershipRecord {
            agent_ids: BTreeSet::from(["claude".to_owned()]),
            original_content: None,
            pre_write_sha256: None,
            applied_sha256: sha256_bytes(generated.as_bytes()),
        };

        assert_eq!(
            State::classify(Some(&record), None, generated, McpAgent::ClaudeCode),
            State::Missing
        );
    }

    #[test]
    fn codex_hash_inside_string_is_not_a_comment() {
        let current = "[mcp_servers.tool]\nurl = 'https://example.test/mcp#fragment'\n";
        let expected = "[mcp_servers.tool]\nurl = \"https://example.test/mcp#fragment\"\n";

        assert!(equivalent(McpAgent::CodexCli, current, expected));
    }

    #[test]
    fn codex_comment_is_not_format_only() {
        let current = "[mcp_servers.tool]\nurl = 'https://example.test/mcp' # local note\n";
        let expected = "[mcp_servers.tool]\nurl = 'https://example.test/mcp'\n";

        assert!(!equivalent(McpAgent::CodexCli, current, expected));
    }

    #[test]
    fn json_decimal_comparison_is_lossless() {
        assert!(equivalent(
            McpAgent::ClaudeCode,
            r#"{"mcpServers":{"tool":{"timeout":1.50}}}"#,
            r#"{"mcpServers":{"tool":{"timeout":1.5}}}"#,
        ));
        assert!(!equivalent(
            McpAgent::ClaudeCode,
            r#"{"mcpServers":{"tool":{"timeout":9007199254740992.0}}}"#,
            r#"{"mcpServers":{"tool":{"timeout":9007199254740993.0}}}"#,
        ));
    }

    #[test]
    fn equivalent_content_matching_prewrite_hash_is_format_only() {
        let generated = r#"{"mcpServers":{"tool":{"command":"pnpm","args":["run","server"]}}}"#;
        let reformatted = r#"{
  "mcpServers": {
    "tool": {
      "command": "pnpm",
      "args": ["run", "server"]
    }
  }
}"#;
        let record = OwnershipRecord {
            agent_ids: BTreeSet::from(["claude".to_owned()]),
            original_content: Some("original configuration".to_owned()),
            pre_write_sha256: Some(sha256_bytes(reformatted.as_bytes())),
            applied_sha256: sha256_bytes(generated.as_bytes()),
        };

        let state = State::classify(
            Some(&record),
            Some(reformatted),
            generated,
            McpAgent::ClaudeCode,
        );

        assert_eq!(state, State::FormatOnly);
        assert!(state.repairable());
    }

    #[test]
    fn formatter_specific_field_names_are_reported_without_values() {
        fn message(agent: McpAgent, current: &str, rendered: &str) -> String {
            let mut check = McpCheck {
                agent: agent.id(),
                path: Some(PathBuf::from("mcp.json")),
                status: State::Modified,
                differing_fields: BTreeSet::new(),
                advice: State::Modified.advice(),
            };
            check.record(State::Modified, Some(current), rendered, agent);
            check.message()
        }

        let codex = message(
            McpAgent::CodexCli,
            "[mcp_servers.tool]\nhttp_headers = { Authorization = 'secret-before' }\n",
            "[mcp_servers.tool]\nhttp_headers = { Authorization = 'secret-after' }\n",
        );
        assert!(codex.contains("http_headers"));
        assert!(!codex.contains("secret-before"));
        assert!(!codex.contains("secret-after"));

        let opencode = message(
            McpAgent::OpenCode,
            r#"{"mcp":{"tool":{"environment":{"TOKEN":"secret-before"}}}}"#,
            r#"{"mcp":{"tool":{"environment":{"TOKEN":"secret-after"}}}}"#,
        );
        assert!(opencode.contains("environment"));
        assert!(!opencode.contains("secret-before"));
        assert!(!opencode.contains("secret-after"));

        let antigravity = message(
            McpAgent::AntigravityCli,
            r#"{"mcpServers":{"tool":{"serverUrl":"https://before.example"}}}"#,
            r#"{"mcpServers":{"tool":{"serverUrl":"https://after.example"}}}"#,
        );
        assert!(antigravity.contains("serverUrl"));
        assert!(!antigravity.contains("before.example"));
        assert!(!antigravity.contains("after.example"));
    }

    #[test]
    fn unresolved_destination_is_explicit_and_blocking() {
        let check = McpCheck::unresolved(McpAgent::ClaudeDesktop);

        assert_eq!(check.status, State::Unverified);
        assert!(check.blocked());
        assert!(check.message().contains("Cannot resolve"));
        let report = serde_json::to_value(&check).unwrap();
        assert_eq!(report["path"], Value::Null);
        assert_eq!(report["status"], "unverified");
    }
}
