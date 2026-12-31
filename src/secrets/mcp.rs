//! Static late binding. Never access the environment, run a provider or handle resolved bytes.
use crate::config::McpServerConfig;
use crate::mcp::McpAgent;
use anyhow::{Result, ensure};
use serde::Deserialize;
use std::collections::BTreeMap;

/// Project-only policy. Profiles and plugins cannot opt a project into a provider.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum McpSecretMode {
    /// Preserve existing configurations.
    #[default]
    Legacy,
    /// Require canonical environment references on supported targets.
    References,
    /// Also allow delegation of stdio environment references to the 1Password CLI.
    OnePassword,
}

// Deliberately retain neither the reference identifier nor the secret.
#[derive(PartialEq, Eq)]
enum Reference {
    Environment,
    OnePassword,
}

fn identifier(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

pub(crate) fn is_op_reference(value: &str) -> bool {
    let Some(path) = value.strip_prefix("op://") else {
        return false;
    };
    let mut parts = path.split('/');
    matches!(parts.clone().count(), 3 | 4)
        && parts.all(|p| {
            !matches!(p, "" | "." | "..")
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
}

fn reference(value: &str) -> Result<Reference> {
    if value.starts_with("${") && value.trim() == value && super::is_environment_reference(value) {
        Ok(Reference::Environment)
    } else if is_op_reference(value) {
        Ok(Reference::OnePassword)
    } else {
        anyhow::bail!(
            "MCP secret mode requires whole ${{NAME}} references or supported op:// references. Remove literals and check the syntax"
        )
    }
}

pub(crate) fn contains_secret_reference(value: &str) -> bool {
    super::contains_environment_reference(value) || is_op_reference(value)
}

impl crate::config::Config {
    /// Statically check the selected project declarations before any apply writes.
    /// Returns whether a client needs the optional 1Password executable.
    pub fn validate_mcp_secrets(&self, filters: Option<&[String]>) -> Result<bool> {
        if self.mcp.secret_mode == McpSecretMode::Legacy {
            return Ok(false);
        }
        let filters = filters.unwrap_or(&self.default_agents);
        let mut delegated = false;
        for (id, settings) in &self.agents {
            let Some(agent) = McpAgent::from_id(id) else {
                continue;
            };
            if !settings.enabled
                || !settings.effective_mcp_enabled(self.mcp.enabled)
                || (!filters.is_empty()
                    && !filters
                        .iter()
                        .any(|f| crate::agent_ids::mcp_filter_matches(agent.id(), f)))
            {
                continue;
            }
            let mut servers = self.project_servers(settings);
            self.mcp.secret_mode.prepare(agent, &mut servers)?;
            delegated |= servers
                .values()
                .any(|s| !s.disabled && s.env.values().any(|v| is_op_reference(v)));
        }
        Ok(delegated)
    }

    pub(crate) fn project_servers(
        &self,
        agent: &crate::config::AgentConfig,
    ) -> BTreeMap<String, McpServerConfig> {
        let mut servers = self.mcp_servers.clone();
        for (name, override_cfg) in &agent.mcp_servers {
            let merged = override_cfg.apply_to(servers.get(name));
            servers.insert(name.clone(), merged);
        }
        servers
    }
}

fn has_transport_reference(server: &McpServerConfig) -> bool {
    server
        .command
        .iter()
        .chain(&server.args)
        .chain(&server.url)
        .any(|value| value.contains('$') || value.contains("op://"))
}

impl McpSecretMode {
    /// Probes must not forward strict references or resolve native bindings.
    pub fn requires_native_binding(self, server: &McpServerConfig) -> bool {
        self != Self::Legacy
            && (!server.env.is_empty()
                || !server.headers.is_empty()
                || has_transport_reference(server))
    }

    // A project may approve a plugin server without authorizing vault access.
    pub(crate) fn check_plugin(self, server: &McpServerConfig) -> Result<()> {
        ensure!(
            self == Self::Legacy || !server.env.values().any(|v| is_op_reference(v)),
            "1Password delegation is restricted to project MCP servers"
        );
        Ok(())
    }

    /// Prepare a copy for a native formatter, after overrides and plugin approval.
    pub(crate) fn prepare(
        self,
        agent: McpAgent,
        servers: &mut BTreeMap<String, McpServerConfig>,
    ) -> Result<()> {
        if self == Self::Legacy {
            return Ok(());
        }
        for server in servers.values_mut().filter(|s| !s.disabled) {
            self.prepare_server(agent, server)?;
        }
        Ok(())
    }

    pub(crate) fn prepare_server(self, agent: McpAgent, s: &mut McpServerConfig) -> Result<()> {
        ensure!(
            !has_transport_reference(s)
                && !super::has_opaque_sensitive_argument(&s.args)
                && !s
                    .command
                    .as_ref()
                    .is_some_and(|v| super::has_opaque_sensitive_argument(std::slice::from_ref(v)))
                && !s
                    .url
                    .as_deref()
                    .is_some_and(super::has_opaque_sensitive_url_value),
            "Move MCP credentials out of commands, arguments and URLs into env or headers"
        );
        if s.env.is_empty() && s.headers.is_empty() {
            return Ok(());
        }
        if !s.headers.is_empty() {
            ensure!(
                agent == McpAgent::ClaudeCode
                    && s.env.is_empty()
                    && s.command.is_none()
                    && matches!(s.transport_type.as_deref(), None | Some("http"))
                    && s.url
                        .as_deref()
                        .and_then(|v| url::Url::parse(v).ok())
                        .is_some_and(|url| url.scheme() == "https"
                            && url.username().is_empty()
                            && url.password().is_none()
                            && url.query().is_none()
                            && url.fragment().is_none()),
                "MCP header references require Claude Code with an HTTPS endpoint without credentials, query or fragment"
            );
            for value in s.headers.values() {
                ensure!(
                    reference(value.strip_prefix("Bearer ").unwrap_or(value))?
                        == Reference::Environment,
                    "1Password references are supported only in stdio env"
                );
            }
            s.transport_type.get_or_insert_with(|| "http".into());
            return Ok(());
        }
        ensure!(
            s.url.is_none()
                && matches!(s.transport_type.as_deref(), None | Some("stdio"))
                && s.command
                    .as_deref()
                    .is_some_and(|v| !v.trim().is_empty() && !v.starts_with('-')),
            "MCP environment references require a stdio command"
        );
        let mut delegate = false;
        for (key, value) in &s.env {
            let normalized = key.to_ascii_uppercase();
            ensure!(
                identifier(key)
                    && !normalized.starts_with("OP_")
                    && !normalized.starts_with("LD_")
                    && !normalized.starts_with("DYLD_")
                    && !matches!(
                        normalized.as_str(),
                        "PATH" | "HOME" | "NODE_OPTIONS" | "PYTHONPATH" | "BASH_ENV" | "ENV"
                    ),
                "Invalid or reserved MCP environment variable name"
            );
            match reference(value)? {
                Reference::Environment => ensure!(
                    agent == McpAgent::ClaudeCode,
                    "Native MCP environment references require Claude Code. Disable this server for unsupported agents"
                ),
                Reference::OnePassword => {
                    ensure!(
                        self == Self::OnePassword
                            && matches!(agent, McpAgent::ClaudeCode | McpAgent::CodexCli),
                        "1Password references require mcp.secret_mode = 'onepassword' and Claude Code or Codex stdio"
                    );
                    delegate = true;
                }
            }
        }
        if delegate {
            ensure!(
                s.env.values().all(|v| is_op_reference(v)),
                "Use only 1Password references for this server"
            );
            let command = s
                .command
                .replace("op".into())
                .ok_or_else(|| anyhow::anyhow!("Missing stdio command"))?;
            s.args.splice(0..0, ["run".into(), "--".into(), command]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn approval_does_not_authorize_provider_delegation() {
        let plugin: McpServerConfig =
            toml::from_str("command='fixture'\nenv={SETTING='op://vault/item/field'}").unwrap();
        assert!(McpSecretMode::OnePassword.check_plugin(&plugin).is_err());
        assert!(McpSecretMode::Legacy.check_plugin(&plugin).is_ok());
    }
}
