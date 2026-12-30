//! MCP (Model Context Protocol) configuration generation
//!
//! This module handles generating MCP configuration files for different
//! AI agents. Each agent may have different file formats and locations.

use anyhow::{Context, Result};
use colored::Colorize;
use jsonc_parser::ParseOptions;
use jsonc_parser::cst::{CstInputValue, CstObject, CstRootNode};
use jsonc_parser::parse_to_serde_value;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use toml::{Table as TomlTable, Value as TomlValue};

mod recovery;
use crate::agent_ids;
use crate::config::{McpMergeStrategy, McpServerConfig};
use crate::mcp_ownership::McpOwnershipStore;
pub use recovery::McpCheck;
use recovery::State;

// =============================================================================
// MCP Output Format
// =============================================================================

/// The standard JSON structure for MCP servers.
/// Uses BTreeMap for deterministic output and performance efficiency.
#[derive(Debug, Clone)]
pub struct McpOutput {
    /// The mcpServers object
    pub servers: BTreeMap<String, McpServerConfig>,
}

impl McpOutput {
    /// Create a new McpOutput from an iterator of server configurations.
    pub fn new<I>(servers: I) -> Self
    where
        I: IntoIterator<Item = (String, McpServerConfig)>,
    {
        Self {
            servers: servers.into_iter().collect(),
        }
    }

    /// Filter out disabled servers
    pub fn enabled_servers(&self) -> BTreeMap<&str, &McpServerConfig> {
        self.servers
            .iter()
            .filter(|(_, config)| !config.disabled)
            .map(|(name, config)| (name.as_str(), config))
            .collect()
    }
}

// =============================================================================
// Agent Definition
// =============================================================================

/// Known MCP-compatible agent identifiers
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum McpAgent {
    /// Claude Code (.mcp.json)
    ClaudeCode,
    /// Command Code (.mcp.json, shared with Claude Code)
    CommandCode,
    /// Claude Desktop (global: ~/Library/Application Support/Claude/claude_desktop_config.json)
    ClaudeDesktop,
    /// GitHub Copilot (.vscode/mcp.json)
    GithubCopilot,
    /// OpenAI Codex CLI (.codex/config.toml)
    CodexCli,
    /// Gemini CLI (.gemini/settings.json)
    GeminiCli,
    /// Qwen Code (.qwen/settings.json)
    QwenCode,
    /// Kiro IDE (.kiro/settings/mcp.json)
    Kiro,
    /// Kimi Code CLI (.kimi-code/mcp.json)
    Kimi,
    /// Kilo Code (.kilo/kilo.json)
    KiloCode,
    /// Antigravity CLI (.agents/mcp_config.json)
    AntigravityCli,
    /// VS Code (.vscode/mcp.json)
    VsCode,
    /// Cursor (.cursor/mcp.json)
    Cursor,
    /// OpenCode (opencode.json)
    OpenCode,
    /// Pi Coding Agent (.pi/mcp.json)
    Pi,
    /// Z-Code (.zcode/config.json)
    ZCode,
    /// MiniMax Code (.mcp.json)
    MiniMax,
    /// Junie (.junie/mcp/mcp.json)
    Junie,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct McpAgentDocumentation {
    pub id: &'static str,
    pub name: &'static str,
    pub destination: &'static str,
    pub format: &'static str,
    pub global: bool,
    pub notes: &'static str,
}

impl McpAgent {
    pub fn documentation(&self) -> McpAgentDocumentation {
        match self {
            Self::ClaudeCode => McpAgentDocumentation {
                id: "claude",
                name: "Claude Code",
                destination: ".mcp.json",
                format: "JSON",
                global: false,
                notes: "Standard format",
            },
            Self::CommandCode => McpAgentDocumentation {
                id: "commandcode",
                name: "Command Code",
                destination: ".mcp.json",
                format: "JSON",
                global: false,
                notes: "Project-level standard format; shared with Claude Code",
            },
            Self::ClaudeDesktop => McpAgentDocumentation {
                id: "claude-desktop",
                name: "Claude Desktop",
                destination: "Global OS-dependent config",
                format: "JSON",
                global: true,
                notes: "Global; disabled by default",
            },
            Self::GithubCopilot => McpAgentDocumentation {
                id: "copilot",
                name: "GitHub Copilot",
                destination: ".vscode/mcp.json",
                format: "JSON",
                global: false,
                notes: "Shared with VS Code",
            },
            Self::CodexCli => McpAgentDocumentation {
                id: "codex",
                name: "OpenAI Codex CLI",
                destination: ".codex/config.toml",
                format: "TOML",
                global: false,
                notes: "Maps headers to http_headers",
            },
            Self::GeminiCli => McpAgentDocumentation {
                id: "gemini",
                name: "Gemini CLI",
                destination: ".gemini/settings.json",
                format: "JSON",
                global: false,
                notes: "Adds trust: true",
            },
            Self::QwenCode => McpAgentDocumentation {
                id: "qwen",
                name: "Qwen Code",
                destination: ".qwen/settings.json",
                format: "JSON",
                global: false,
                notes: "Standard MCP format; preserves other project settings",
            },
            Self::Kiro => McpAgentDocumentation {
                id: "kiro",
                name: "Kiro IDE",
                destination: ".kiro/settings/mcp.json",
                format: "JSON",
                global: false,
                notes: "Standard MCP format",
            },
            Self::Kimi => McpAgentDocumentation {
                id: "kimi",
                name: "Kimi Code CLI",
                destination: ".kimi-code/mcp.json",
                format: "JSON",
                global: false,
                notes: "Standard MCP format; preserves other project settings",
            },
            Self::KiloCode => McpAgentDocumentation {
                id: "kilocode",
                name: "Kilo Code",
                destination: ".kilo/kilo.json",
                format: "JSON",
                global: false,
                notes: "Uses mcp, reuses existing project kilo.json or kilo.jsonc, preserves other settings",
            },
            Self::AntigravityCli => McpAgentDocumentation {
                id: "antigravity",
                name: "Antigravity CLI",
                destination: ".agents/mcp_config.json",
                format: "JSON",
                global: false,
                notes: "Project-level standard format; uses native .agents/ resources",
            },
            Self::VsCode => McpAgentDocumentation {
                id: "vscode",
                name: "VS Code",
                destination: ".vscode/mcp.json",
                format: "JSON",
                global: false,
                notes: "Shared with GitHub Copilot",
            },
            Self::Cursor => McpAgentDocumentation {
                id: "cursor",
                name: "Cursor",
                destination: ".cursor/mcp.json",
                format: "JSON",
                global: false,
                notes: "Standard format",
            },
            Self::OpenCode => McpAgentDocumentation {
                id: "opencode",
                name: "OpenCode",
                destination: "opencode.json",
                format: "JSON",
                global: false,
                notes: "Standard format",
            },
            Self::Pi => McpAgentDocumentation {
                id: "pi",
                name: "Pi Coding Agent",
                destination: ".pi/mcp.json",
                format: "JSON",
                global: false,
                notes: "Project-level standard format; preserves other project settings",
            },
            Self::ZCode => McpAgentDocumentation {
                id: "zcode",
                name: "Z-Code",
                destination: ".zcode/config.json",
                format: "JSON",
                global: false,
                notes: "Uses the mcp.servers object and preserves other Z-Code settings",
            },
            Self::MiniMax => McpAgentDocumentation {
                id: "minimax",
                name: "MiniMax Code",
                destination: ".mcp.json",
                format: "JSON",
                global: false,
                notes: "Project-level standard format",
            },
            Self::Junie => McpAgentDocumentation {
                id: "junie",
                name: "Junie",
                destination: ".junie/mcp/mcp.json",
                format: "JSON",
                global: false,
                notes: "Standard format; preserves other project settings",
            },
        }
    }
    /// Get all supported agents
    pub fn all() -> &'static [McpAgent] {
        &[
            McpAgent::ClaudeCode,
            McpAgent::CommandCode,
            McpAgent::ClaudeDesktop,
            McpAgent::GithubCopilot,
            McpAgent::CodexCli,
            McpAgent::GeminiCli,
            McpAgent::QwenCode,
            McpAgent::Kiro,
            McpAgent::Kimi,
            McpAgent::KiloCode,
            McpAgent::AntigravityCli,
            McpAgent::VsCode,
            McpAgent::Cursor,
            McpAgent::OpenCode,
            McpAgent::Pi,
            McpAgent::ZCode,
            McpAgent::MiniMax,
            McpAgent::Junie,
        ]
    }

    /// Get the agent identifier string (used in config)
    pub fn id(&self) -> &'static str {
        match self {
            McpAgent::ClaudeCode => "claude",
            McpAgent::CommandCode => "commandcode",
            McpAgent::ClaudeDesktop => "claude-desktop",
            McpAgent::GithubCopilot => "copilot",
            McpAgent::CodexCli => "codex",
            McpAgent::GeminiCli => "gemini",
            McpAgent::QwenCode => "qwen",
            McpAgent::Kiro => "kiro",
            McpAgent::Kimi => "kimi",
            McpAgent::KiloCode => "kilocode",
            McpAgent::AntigravityCli => "antigravity",
            McpAgent::VsCode => "vscode",
            McpAgent::Cursor => "cursor",
            McpAgent::OpenCode => "opencode",
            McpAgent::Pi => "pi",
            McpAgent::ZCode => "zcode",
            McpAgent::MiniMax => "minimax",
            McpAgent::Junie => "junie",
        }
    }

    /// Get human-readable name
    pub fn name(&self) -> &'static str {
        match self {
            McpAgent::ClaudeCode => "Claude Code",
            McpAgent::CommandCode => "Command Code",
            McpAgent::ClaudeDesktop => "Claude Desktop",
            McpAgent::GithubCopilot => "GitHub Copilot",
            McpAgent::CodexCli => "OpenAI Codex CLI",
            McpAgent::GeminiCli => "Gemini CLI",
            McpAgent::QwenCode => "Qwen Code",
            McpAgent::Kiro => "Kiro IDE",
            McpAgent::Kimi => "Kimi Code CLI",
            McpAgent::KiloCode => "Kilo Code",
            McpAgent::AntigravityCli => "Antigravity CLI",
            McpAgent::VsCode => "VS Code",
            McpAgent::Cursor => "Cursor",
            McpAgent::OpenCode => "OpenCode",
            McpAgent::Pi => "Pi Coding Agent",
            McpAgent::ZCode => "Z-Code",
            McpAgent::MiniMax => "MiniMax Code",
            McpAgent::Junie => "Junie",
        }
    }

    /// Get the project-level config file path (relative to project root).
    ///
    /// # Panics
    ///
    /// Panics in debug builds for global agents (e.g. Claude Desktop) which
    /// have no project-relative path.  Always use [`resolved_config_path()`]
    /// instead when the result will touch the filesystem.
    pub fn config_path(&self) -> &'static str {
        debug_assert!(
            !self.is_global(),
            "config_path() must not be called on global agent {:?}; use resolved_config_path()",
            self
        );
        match self {
            McpAgent::ClaudeCode => ".mcp.json",
            McpAgent::CommandCode => ".mcp.json",
            McpAgent::ClaudeDesktop => "<global:claude-desktop>",
            McpAgent::GithubCopilot => ".vscode/mcp.json",
            McpAgent::CodexCli => ".codex/config.toml",
            McpAgent::GeminiCli => ".gemini/settings.json",
            McpAgent::QwenCode => ".qwen/settings.json",
            McpAgent::Kiro => ".kiro/settings/mcp.json",
            McpAgent::Kimi => ".kimi-code/mcp.json",
            McpAgent::KiloCode => ".kilo/kilo.json",
            McpAgent::AntigravityCli => ".agents/mcp_config.json",
            McpAgent::VsCode => ".vscode/mcp.json",
            McpAgent::Cursor => ".cursor/mcp.json",
            McpAgent::OpenCode => "opencode.json",
            McpAgent::Pi => ".pi/mcp.json",
            McpAgent::ZCode => ".zcode/config.json",
            McpAgent::MiniMax => ".mcp.json",
            McpAgent::Junie => ".junie/mcp/mcp.json",
        }
    }

    pub(crate) fn kilo_config_paths(project_root: &Path) -> impl Iterator<Item = PathBuf> {
        [
            "kilo.json",
            "kilo.jsonc",
            ".kilo/kilo.json",
            ".kilo/kilo.jsonc",
        ]
        .into_iter()
        .map(|path| project_root.join(path))
    }

    /// Resolve the actual config file path for this agent.
    /// For project-level agents, joins with `project_root`.
    /// For global agents (e.g. Claude Desktop), returns the OS-specific
    /// absolute path. Returns `None` if the path cannot be determined.
    pub fn resolved_config_path(&self, project_root: &Path) -> Option<PathBuf> {
        match self {
            McpAgent::ClaudeDesktop => {
                dirs::config_dir().map(|d| d.join("Claude").join("claude_desktop_config.json"))
            }
            McpAgent::KiloCode => Self::kilo_config_paths(project_root)
                .find(|path| path.is_file())
                .or_else(|| Some(project_root.join(self.config_path()))),
            _ => Some(project_root.join(self.config_path())),
        }
    }

    /// Whether this agent writes to a global (user-level) config path
    /// rather than a project-relative path.
    pub fn is_global(&self) -> bool {
        matches!(self, McpAgent::ClaudeDesktop)
    }

    /// Get the formatter for this agent
    pub fn formatter(&self) -> Box<dyn McpFormatter> {
        match self {
            McpAgent::ClaudeCode => Box::new(ClaudeCodeFormatter),
            McpAgent::CommandCode => Box::new(ClaudeCodeFormatter),
            McpAgent::ClaudeDesktop => Box::new(ClaudeDesktopFormatter),
            McpAgent::GithubCopilot => Box::new(GithubCopilotFormatter),
            McpAgent::CodexCli => Box::new(CodexCliFormatter),
            McpAgent::GeminiCli => Box::new(GeminiCliFormatter),
            McpAgent::QwenCode => Box::new(QwenCodeFormatter),
            McpAgent::Kiro => Box::new(KiroFormatter),
            McpAgent::Kimi => Box::new(KimiFormatter),
            McpAgent::KiloCode => Box::new(KiloCodeFormatter),
            McpAgent::AntigravityCli => Box::new(AntigravityCliFormatter),
            McpAgent::VsCode => Box::new(VsCodeFormatter),
            McpAgent::Cursor => Box::new(CursorFormatter),
            McpAgent::OpenCode => Box::new(OpenCodeFormatter),
            McpAgent::Pi => Box::new(PiFormatter),
            McpAgent::ZCode => Box::new(ZCodeFormatter),
            McpAgent::MiniMax => Box::new(MiniMaxFormatter),
            McpAgent::Junie => Box::new(JunieFormatter),
        }
    }

    /// Parse agent from string identifier
    pub fn from_id(id: &str) -> Option<McpAgent> {
        match agent_ids::canonical_mcp_agent_id(id)? {
            "claude" => Some(McpAgent::ClaudeCode),
            "commandcode" => Some(McpAgent::CommandCode),
            "claude-desktop" => Some(McpAgent::ClaudeDesktop),
            "copilot" => Some(McpAgent::GithubCopilot),
            "codex" => Some(McpAgent::CodexCli),
            "gemini" => Some(McpAgent::GeminiCli),
            "qwen" => Some(McpAgent::QwenCode),
            "kiro" => Some(McpAgent::Kiro),
            "kimi" => Some(McpAgent::Kimi),
            "kilocode" => Some(McpAgent::KiloCode),
            "antigravity" => Some(McpAgent::AntigravityCli),
            "vscode" => Some(McpAgent::VsCode),
            "cursor" => Some(McpAgent::Cursor),
            "opencode" => Some(McpAgent::OpenCode),
            "pi" => Some(McpAgent::Pi),
            "zcode" => Some(McpAgent::ZCode),
            "minimax" => Some(McpAgent::MiniMax),
            "junie" => Some(McpAgent::Junie),
            _ => None,
        }
    }
}

// =============================================================================
// MCP Formatter Trait
// =============================================================================

/// Trait for formatting MCP configuration for different agents.
///
/// Revert restores the exact apply-time file snapshot from the ownership journal;
/// formatters do not implement format-specific deletion.
pub trait McpFormatter: Send + Sync {
    /// Format MCP servers into an agent-specific logical `Value` representation.
    ///
    /// This is used as a common in-memory shape across formatters and tests.
    /// On-disk serialization should use `format_to_string()`.
    fn format(&self, servers: &BTreeMap<&str, &McpServerConfig>) -> Value;

    /// Format MCP servers into the agent-specific file content.
    /// By default this returns pretty JSON for agents that use JSON configs.
    fn format_to_string(&self, servers: &BTreeMap<&str, &McpServerConfig>) -> Result<String> {
        let output = self.format(servers);
        serde_json::to_string_pretty(&output).context("Failed to serialize MCP config")
    }

    /// Parse existing configuration file to extract mcpServers
    fn parse_existing(&self, content: &str) -> Result<BTreeMap<String, Value>>;

    /// Merge new servers with existing configuration
    fn merge(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
    ) -> Result<String>;

    /// Remove servers that are no longer in the configuration
    /// Default implementation just calls merge, but specific formatters can override
    fn cleanup_removed_servers(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
    ) -> Result<String> {
        self.merge(existing_content, new_servers)
    }

    /// Whether this formatter wraps mcpServers in another key
    fn wrapper_key(&self) -> Option<&'static str> {
        None
    }

    /// Whether the formatter should preserve unrelated top-level settings when
    /// running in Overwrite mode. Some agents (Gemini, OpenCode, Pi, Qwen Code,
    /// Z-Code, and Junie) keep other settings in their config files.
    fn preserve_on_overwrite(&self) -> bool {
        false
    }

    /// Whether merge mode needs the ownership snapshot to distinguish unmanaged
    /// entries from removed declarations.
    fn preserve_unmanaged_on_merge(&self) -> bool {
        false
    }

    /// Merge using the server names that are not managed by AgentSync.
    /// `None` means no ownership metadata is available to identify managed servers.
    fn merge_with_unmanaged_servers(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
        _unmanaged_server_names: Option<&BTreeSet<String>>,
    ) -> Result<String> {
        self.merge(existing_content, new_servers)
    }
}

fn unmanaged_server_names_from_current(
    formatter: &dyn McpFormatter,
    current_content: Option<&str>,
    previously_managed_server_names: Option<&BTreeSet<String>>,
) -> Result<Option<BTreeSet<String>>> {
    match (current_content, previously_managed_server_names) {
        (Some(content), Some(managed_names)) => Ok(Some(
            formatter
                .parse_existing(content)?
                .into_keys()
                .filter(|name| !managed_names.contains(name))
                .collect(),
        )),
        _ => Ok(None),
    }
}

// =============================================================================
// Standard MCP Helper Functions
// =============================================================================

/// Build a JSON object from key/value pairs.
/// Order is deterministic if the iterator is from a BTreeMap. This eliminates
/// the need for manual sorting (O(N log N)) during every serialization run.
fn json_map_from_pairs<I>(pairs: I) -> Map<String, Value>
where
    I: IntoIterator<Item = (String, Value)>,
{
    pairs.into_iter().collect()
}

/// Build a JSON object from server configs.
fn json_map_from_server_refs<F>(
    servers: &BTreeMap<&str, &McpServerConfig>,
    mut server_to_value: F,
) -> Map<String, Value>
where
    F: FnMut(&McpServerConfig) -> Value,
{
    json_map_from_pairs(
        servers
            .iter()
            .map(|(name, config)| ((*name).to_string(), server_to_value(config))),
    )
}

/// Build a JSON object from existing JSON values.
fn json_map_from_values(values: BTreeMap<String, Value>) -> Map<String, Value> {
    json_map_from_pairs(values)
}

/// Format servers into standard { "mcpServers": { ... } } structure
fn format_standard_mcp(servers: &BTreeMap<&str, &McpServerConfig>) -> Value {
    let mcp_servers = json_map_from_server_refs(servers, server_to_json);

    json!({
        "mcpServers": mcp_servers
    })
}

/// Parse standard MCP config structure
fn parse_standard_mcp(content: &str, context_msg: &str) -> Result<BTreeMap<String, Value>> {
    let mut parsed: Value = serde_json::from_str(content).context(context_msg.to_string())?;

    let servers = if let Some(obj) = parsed.get_mut("mcpServers").and_then(|v| v.as_object_mut()) {
        std::mem::take(obj).into_iter().collect()
    } else {
        BTreeMap::new()
    };

    Ok(servers)
}

/// Merge new servers into standard MCP config structure
fn merge_standard_mcp(
    existing_content: &str,
    new_servers: &BTreeMap<&str, &McpServerConfig>,
    context_msg: &str,
    server_to_value: fn(&McpServerConfig) -> Value,
) -> Result<String> {
    let mut existing = parse_standard_mcp(existing_content, context_msg)?;

    // New servers override existing ones with same name
    for (name, config) in new_servers {
        existing.insert((*name).to_string(), server_to_value(config));
    }

    let output = json!({
        "mcpServers": json_map_from_values(existing)
    });

    serde_json::to_string_pretty(&output).context("Failed to serialize merged config")
}

/// Merge new servers into standard MCP config structure with pre-filtered existing servers
fn merge_standard_mcp_filtered(
    existing_servers: BTreeMap<String, Value>,
    new_servers: &BTreeMap<&str, &McpServerConfig>,
    _context_msg: &str,
    server_to_value: fn(&McpServerConfig) -> Value,
) -> Result<String> {
    let mut existing = existing_servers;

    // New servers override existing ones with same name
    for (name, config) in new_servers {
        existing.insert((*name).to_string(), server_to_value(config));
    }

    let output = json!({
        "mcpServers": json_map_from_values(existing)
    });

    serde_json::to_string_pretty(&output).context("Failed to serialize merged config")
}

macro_rules! impl_standard_mcp_formatter {
    ($formatter:ty, $agent_name:literal, $parse_context:literal, $preserve_settings:literal, $preserve_on_overwrite:literal) => {
        impl_standard_mcp_formatter!(
            $formatter,
            $agent_name,
            $parse_context,
            $preserve_settings,
            $preserve_on_overwrite,
            server_to_json,
            &[]
        );
    };
    ($formatter:ty, $agent_name:literal, $parse_context:literal, $preserve_settings:literal, $preserve_on_overwrite:literal, $server_to_value:path) => {
        impl_standard_mcp_formatter!(
            $formatter,
            $agent_name,
            $parse_context,
            $preserve_settings,
            $preserve_on_overwrite,
            $server_to_value,
            &[]
        );
    };
    ($formatter:ty, $agent_name:literal, $parse_context:literal, $preserve_settings:literal, $preserve_on_overwrite:literal, $server_to_value:path, $preserve_existing_fields:expr) => {
        impl McpFormatter for $formatter {
            fn format(&self, servers: &BTreeMap<&str, &McpServerConfig>) -> Value {
                json!({ "mcpServers": json_map_from_server_refs(servers, $server_to_value) })
            }

            fn parse_existing(&self, content: &str) -> Result<BTreeMap<String, Value>> {
                parse_standard_mcp(content, $parse_context)
            }

            fn merge(
                &self,
                existing_content: &str,
                new_servers: &BTreeMap<&str, &McpServerConfig>,
            ) -> Result<String> {
                if $preserve_settings {
                    merge_standard_mcp_config(
                        existing_content,
                        new_servers,
                        None,
                        $agent_name,
                        $server_to_value,
                        $preserve_existing_fields,
                    )
                } else {
                    merge_standard_mcp(existing_content, new_servers, $parse_context, $server_to_value)
                }
            }

            fn merge_with_unmanaged_servers(
                &self,
                existing_content: &str,
                new_servers: &BTreeMap<&str, &McpServerConfig>,
                unmanaged_server_names: Option<&BTreeSet<String>>,
            ) -> Result<String> {
                if $preserve_settings {
                    merge_standard_mcp_config(
                        existing_content,
                        new_servers,
                        unmanaged_server_names,
                        $agent_name,
                        $server_to_value,
                        $preserve_existing_fields,
                    )
                } else {
                    self.merge(existing_content, new_servers)
                }
            }

            fn cleanup_removed_servers(
                &self,
                existing_content: &str,
                new_servers: &BTreeMap<&str, &McpServerConfig>,
            ) -> Result<String> {
                if $preserve_settings {
                    merge_standard_mcp_config(
                        existing_content,
                        new_servers,
                        Some(&BTreeSet::new()),
                        $agent_name,
                        $server_to_value,
                        $preserve_existing_fields,
                    )
                } else {
                    let existing = parse_standard_mcp(existing_content, $parse_context)?;
                    let filtered_existing = existing
                        .into_iter()
                        .filter(|(name, _)| new_servers.contains_key(name.as_str()))
                        .collect();
                    merge_standard_mcp_filtered(filtered_existing, new_servers, $parse_context, $server_to_value)
                }
            }

            fn preserve_on_overwrite(&self) -> bool {
                $preserve_on_overwrite
            }

            fn preserve_unmanaged_on_merge(&self) -> bool {
                $preserve_settings
            }
        }
    };
}

// =============================================================================
// Claude Code Formatter
// =============================================================================

/// Formatter for Claude Code (.mcp.json)
/// Format: { "mcpServers": { ... } }
#[derive(Debug)]
pub struct ClaudeCodeFormatter;

impl_standard_mcp_formatter!(
    ClaudeCodeFormatter,
    "Claude Code",
    "Failed to parse existing MCP config as JSON",
    false,
    false
);

// =============================================================================
// Claude Desktop Formatter
// =============================================================================

/// Formatter for Claude Desktop (global config)
/// Format: { "mcpServers": { ... } } with other top-level keys preserved
#[derive(Debug)]
pub struct ClaudeDesktopFormatter;

impl McpFormatter for ClaudeDesktopFormatter {
    fn format(&self, servers: &BTreeMap<&str, &McpServerConfig>) -> Value {
        format_standard_mcp(servers)
    }

    fn parse_existing(&self, content: &str) -> Result<BTreeMap<String, Value>> {
        parse_standard_mcp(
            content,
            "Failed to parse existing Claude Desktop config as JSON",
        )
    }

    fn merge(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
    ) -> Result<String> {
        let mut existing_doc: Value =
            serde_json::from_str(existing_content).unwrap_or_else(|_| json!({}));

        let mut existing_servers = if let Some(obj) = existing_doc
            .get_mut("mcpServers")
            .and_then(|v| v.as_object_mut())
        {
            std::mem::take(obj).into_iter().collect()
        } else {
            BTreeMap::new()
        };

        for (name, config) in new_servers {
            existing_servers.insert((*name).to_string(), server_to_json(config));
        }

        if let Some(doc_obj) = existing_doc.as_object_mut() {
            doc_obj.insert(
                "mcpServers".to_string(),
                Value::Object(json_map_from_values(existing_servers)),
            );
        }

        serde_json::to_string_pretty(&existing_doc).context("Failed to serialize merged config")
    }

    fn cleanup_removed_servers(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
    ) -> Result<String> {
        let mut existing_doc: Value =
            serde_json::from_str(existing_content).unwrap_or_else(|_| json!({}));

        let existing_servers = if let Some(obj) = existing_doc
            .get_mut("mcpServers")
            .and_then(|v| v.as_object_mut())
        {
            std::mem::take(obj).into_iter().collect()
        } else {
            BTreeMap::new()
        };

        let filtered_existing: BTreeMap<String, Value> = existing_servers
            .into_iter()
            .filter(|(name, _)| new_servers.contains_key(name.as_str()))
            .collect();

        let mut final_servers = filtered_existing;
        for (name, config) in new_servers {
            final_servers.insert((*name).to_string(), server_to_json(config));
        }

        if let Some(doc_obj) = existing_doc.as_object_mut() {
            doc_obj.insert(
                "mcpServers".to_string(),
                Value::Object(json_map_from_values(final_servers)),
            );
        }

        serde_json::to_string_pretty(&existing_doc).context("Failed to serialize cleaned config")
    }

    fn preserve_on_overwrite(&self) -> bool {
        true
    }
}

// =============================================================================
// GitHub Copilot Formatter
// =============================================================================

/// Formatter for GitHub Copilot (.vscode/mcp.json)
/// Format: { "mcpServers": { ... } }
#[derive(Debug)]
pub struct GithubCopilotFormatter;

impl_standard_mcp_formatter!(
    GithubCopilotFormatter,
    "Copilot",
    "Failed to parse existing Copilot MCP config as JSON",
    false,
    false
);

// =============================================================================
// OpenAI Codex CLI Formatter
// =============================================================================

/// Formatter for OpenAI Codex CLI (.codex/config.toml)
/// Format: [mcp_servers.<name>] tables
#[derive(Debug)]
pub struct CodexCliFormatter;

impl McpFormatter for CodexCliFormatter {
    /// Returns a logical Value representation (`mcp_servers`) for parity with the
    /// formatter trait. Codex file output is TOML and is produced by
    /// `format_to_string()`.
    fn format(&self, servers: &BTreeMap<&str, &McpServerConfig>) -> Value {
        let mut mcp_servers = Map::new();

        for (name, config) in servers {
            mcp_servers.insert((*name).to_string(), server_to_json(config));
        }

        json!({
            "mcp_servers": mcp_servers
        })
    }

    fn format_to_string(&self, servers: &BTreeMap<&str, &McpServerConfig>) -> Result<String> {
        let mut doc = TomlTable::new();
        let mut mcp_servers = TomlTable::new();

        for (name, config) in servers {
            mcp_servers.insert((*name).to_string(), server_to_codex_toml(config));
        }

        doc.insert("mcp_servers".to_string(), TomlValue::Table(mcp_servers));

        toml::to_string_pretty(&TomlValue::Table(doc)).context("Failed to serialize Codex config")
    }

    fn parse_existing(&self, content: &str) -> Result<BTreeMap<String, Value>> {
        let mut doc = parse_codex_doc(content)?;
        let servers = if let Some(TomlValue::Table(table)) = doc.remove("mcp_servers") {
            table
        } else {
            TomlTable::new()
        };

        let parsed = servers
            .into_iter()
            .map(|(k, v)| (k, toml_to_json_value(&v)))
            .collect();

        Ok(parsed)
    }

    fn merge(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
    ) -> Result<String> {
        self.merge_with_unmanaged_servers(existing_content, new_servers, None)
    }

    fn preserve_unmanaged_on_merge(&self) -> bool {
        true
    }

    fn merge_with_unmanaged_servers(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
        unmanaged_server_names: Option<&BTreeSet<String>>,
    ) -> Result<String> {
        let mut doc = parse_codex_doc(existing_content)?;
        let mut existing_servers = if let Some(TomlValue::Table(table)) = doc.remove("mcp_servers")
        {
            table
        } else {
            TomlTable::new()
        };

        // A first apply or legacy journal has no evidence of prior ownership.
        if let Some(unmanaged) = unmanaged_server_names {
            existing_servers.retain(|name, _| unmanaged.contains(name));
        }

        for (name, config) in new_servers {
            existing_servers.insert((*name).to_string(), server_to_codex_toml(config));
        }

        doc.insert(
            "mcp_servers".to_string(),
            TomlValue::Table(existing_servers),
        );

        toml::to_string_pretty(&TomlValue::Table(doc))
            .context("Failed to serialize merged Codex config")
    }

    fn cleanup_removed_servers(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
    ) -> Result<String> {
        self.merge_with_unmanaged_servers(existing_content, new_servers, Some(&BTreeSet::new()))
    }

    fn preserve_on_overwrite(&self) -> bool {
        true
    }
}

// =============================================================================
// Gemini CLI Formatter
// =============================================================================

/// Formatter for Gemini CLI (.gemini/settings.json)
/// Format: { "mcpServers": { ... } } with additional `trust: true` per server
#[derive(Debug)]
pub struct GeminiCliFormatter; // keep type name

impl McpFormatter for GeminiCliFormatter {
    fn format(&self, servers: &BTreeMap<&str, &McpServerConfig>) -> Value {
        let mcp_servers = json_map_from_server_refs(servers, |config| {
            let mut server_json = server_to_json(config);
            // Gemini requires trust: true for non-interactive execution
            if let Some(obj) = server_json.as_object_mut() {
                obj.insert("trust".to_string(), json!(true));
            }
            server_json
        });

        json!({
            "mcpServers": mcp_servers
        })
    }

    fn parse_existing(&self, content: &str) -> Result<BTreeMap<String, Value>> {
        let mut parsed: Value = serde_json::from_str(content)
            .context("Failed to parse existing Gemini settings as JSON")?;

        let servers =
            if let Some(obj) = parsed.get_mut("mcpServers").and_then(|v| v.as_object_mut()) {
                std::mem::take(obj).into_iter().collect()
            } else {
                BTreeMap::new()
            };

        Ok(servers)
    }

    fn merge(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
    ) -> Result<String> {
        // For Gemini, we need to preserve other settings in the file
        let mut existing_doc: Value =
            serde_json::from_str(existing_content).unwrap_or_else(|_| json!({}));

        let mut existing_servers = if let Some(obj) = existing_doc
            .get_mut("mcpServers")
            .and_then(|v| v.as_object_mut())
        {
            std::mem::take(obj).into_iter().collect()
        } else {
            BTreeMap::new()
        };

        for (name, config) in new_servers {
            let mut server_json = server_to_json(config);
            if let Some(obj) = server_json.as_object_mut() {
                obj.insert("trust".to_string(), json!(true));
            }
            existing_servers.insert((*name).to_string(), server_json);
        }

        // Update only the mcpServers key, preserving other settings
        if let Some(doc_obj) = existing_doc.as_object_mut() {
            doc_obj.insert(
                "mcpServers".to_string(),
                Value::Object(json_map_from_values(existing_servers)),
            );
        }

        serde_json::to_string_pretty(&existing_doc).context("Failed to serialize merged config")
    }

    fn cleanup_removed_servers(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
    ) -> Result<String> {
        // For Gemini, we need to preserve other settings but clean up removed servers
        let mut existing_doc: Value =
            serde_json::from_str(existing_content).unwrap_or_else(|_| json!({}));

        let existing_servers = if let Some(obj) = existing_doc
            .get_mut("mcpServers")
            .and_then(|v| v.as_object_mut())
        {
            std::mem::take(obj).into_iter().collect()
        } else {
            BTreeMap::new()
        };

        // Filter existing servers to only keep those that are in new_servers
        let filtered_existing: BTreeMap<String, Value> = existing_servers
            .into_iter()
            .filter(|(name, _)| new_servers.contains_key(name.as_str()))
            .collect();

        // Add new servers (with trust: true)
        let mut final_servers = filtered_existing;
        for (name, config) in new_servers {
            let mut server_json = server_to_json(config);
            if let Some(obj) = server_json.as_object_mut() {
                obj.insert("trust".to_string(), json!(true));
            }
            final_servers.insert((*name).to_string(), server_json);
        }

        // Update only the mcpServers key, preserving other settings
        if let Some(doc_obj) = existing_doc.as_object_mut() {
            doc_obj.insert(
                "mcpServers".to_string(),
                Value::Object(json_map_from_values(final_servers)),
            );
        }

        serde_json::to_string_pretty(&existing_doc).context("Failed to serialize cleaned config")
    }

    fn preserve_on_overwrite(&self) -> bool {
        true
    }
}

// =============================================================================
// Antigravity CLI Formatter
// =============================================================================

fn normalize_antigravity_mcp_config(mut config: Value) -> Value {
    if let Some(servers) = config.get_mut("mcpServers").and_then(Value::as_object_mut) {
        for server in servers.values_mut() {
            if let Some(fields) = server.as_object_mut() {
                if let Some(url) = fields.remove("url") {
                    fields.insert("serverUrl".to_string(), url);
                }
                fields.remove("type");
            }
        }
    }

    config
}

fn normalize_antigravity_mcp_config_string(content: &str) -> Result<String> {
    let config: Value = serde_json::from_str(content)
        .context("Failed to parse existing Antigravity MCP config as JSON")?;
    serde_json::to_string_pretty(&normalize_antigravity_mcp_config(config))
        .context("Failed to serialize Antigravity MCP config")
}

/// Formatter for Antigravity CLI's workspace MCP config (`.agents/mcp_config.json`).
/// Remote server URLs use Antigravity's `serverUrl` field; the generic `type` field is omitted.
#[derive(Debug)]
pub struct AntigravityCliFormatter;

impl McpFormatter for AntigravityCliFormatter {
    fn format(&self, servers: &BTreeMap<&str, &McpServerConfig>) -> Value {
        normalize_antigravity_mcp_config(format_standard_mcp(servers))
    }

    fn parse_existing(&self, content: &str) -> Result<BTreeMap<String, Value>> {
        parse_standard_mcp(
            content,
            "Failed to parse existing Antigravity MCP config as JSON",
        )
    }

    fn merge(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
    ) -> Result<String> {
        let merged = merge_standard_mcp(
            existing_content,
            new_servers,
            "Failed to parse existing Antigravity MCP config as JSON",
            server_to_json,
        )?;
        normalize_antigravity_mcp_config_string(&merged)
    }

    fn cleanup_removed_servers(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
    ) -> Result<String> {
        let cleaned = ClaudeCodeFormatter.cleanup_removed_servers(existing_content, new_servers)?;
        normalize_antigravity_mcp_config_string(&cleaned)
    }
}

// =============================================================================
// VS Code Formatter
// =============================================================================

/// Formatter for VS Code (.vscode/mcp.json)
/// Format: { "mcpServers": { ... } }
#[derive(Debug)]
pub struct VsCodeFormatter;

impl_standard_mcp_formatter!(
    VsCodeFormatter,
    "VS Code",
    "Failed to parse existing VS Code MCP config as JSON",
    false,
    false
);

// =============================================================================
// Cursor Formatter
// =============================================================================

/// Formatter for Cursor (.cursor/mcp.json)
/// Format: { "mcpServers": { ... } }
#[derive(Debug)]
pub struct CursorFormatter;

impl_standard_mcp_formatter!(
    CursorFormatter,
    "Cursor",
    "Failed to parse existing Cursor MCP config as JSON",
    false,
    false
);

// =============================================================================
// OpenCode Formatter
// =============================================================================

/// Formatter for OpenCode (opencode.json)
/// Format: { "mcp": { "server-name": { "type": "local", "command": [...] } } }
#[derive(Debug)]
pub struct OpenCodeFormatter;

/// Formatter for Z-Code (.zcode/config.json).
/// Format: { "mcp": { "servers": { ... } } }
#[derive(Debug)]
pub struct ZCodeFormatter;

fn zcode_servers_mut(document: &mut Value) -> Result<&mut Map<String, Value>> {
    let doc = document
        .as_object_mut()
        .context("Z-Code MCP config must contain a JSON object")?;
    let mcp = doc.entry("mcp".to_string()).or_insert_with(|| json!({}));
    let mcp_object = mcp
        .as_object_mut()
        .context("Z-Code mcp setting must be a JSON object")?;
    let servers = mcp_object
        .entry("servers".to_string())
        .or_insert_with(|| json!({}));
    servers
        .as_object_mut()
        .context("Z-Code mcp.servers setting must be a JSON object")
}

impl McpFormatter for ZCodeFormatter {
    fn format(&self, servers: &BTreeMap<&str, &McpServerConfig>) -> Value {
        json!({
            "mcp": {
                "servers": json_map_from_server_refs(servers, server_to_json)
            }
        })
    }

    fn parse_existing(&self, content: &str) -> Result<BTreeMap<String, Value>> {
        let parsed: Value = serde_json::from_str(content)
            .context("Failed to parse existing Z-Code MCP config as JSON")?;
        Ok(parsed
            .pointer("/mcp/servers")
            .and_then(Value::as_object)
            .map(|servers| {
                servers
                    .iter()
                    .map(|(name, config)| (name.clone(), config.clone()))
                    .collect()
            })
            .unwrap_or_default())
    }

    fn merge(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
    ) -> Result<String> {
        let mut existing_doc: Value = serde_json::from_str(existing_content)
            .context("Failed to parse existing Z-Code MCP config as JSON")?;
        let servers_object = zcode_servers_mut(&mut existing_doc)?;

        for (name, config) in new_servers {
            servers_object.insert((*name).to_string(), server_to_json(config));
        }

        serde_json::to_string_pretty(&existing_doc)
            .context("Failed to serialize merged Z-Code config")
    }

    fn cleanup_removed_servers(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
    ) -> Result<String> {
        let mut existing_doc: Value = serde_json::from_str(existing_content)
            .context("Failed to parse existing Z-Code MCP config as JSON")?;
        let servers = zcode_servers_mut(&mut existing_doc)?;
        servers.retain(|name, _| new_servers.contains_key(name.as_str()));
        for (name, config) in new_servers {
            servers.insert((*name).to_string(), server_to_json(config));
        }
        serde_json::to_string_pretty(&existing_doc)
            .context("Failed to serialize cleaned Z-Code config")
    }

    fn preserve_on_overwrite(&self) -> bool {
        true
    }
}

/// Formatter for MiniMax Code (.mcp.json).
#[derive(Debug)]
pub struct MiniMaxFormatter;

impl McpFormatter for MiniMaxFormatter {
    fn format(&self, servers: &BTreeMap<&str, &McpServerConfig>) -> Value {
        format_standard_mcp(servers)
    }

    fn parse_existing(&self, content: &str) -> Result<BTreeMap<String, Value>> {
        parse_standard_mcp(
            content,
            "Failed to parse existing MiniMax MCP config as JSON",
        )
    }

    fn merge(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
    ) -> Result<String> {
        merge_standard_mcp(
            existing_content,
            new_servers,
            "Failed to parse existing MiniMax MCP config as JSON",
            server_to_json,
        )
    }
}

/// Formatter for Pi Coding Agent (.pi/mcp.json), which uses the standard
/// MCP server shape and keeps other project settings in the same file.
#[derive(Debug)]
pub struct PiFormatter;

impl_standard_mcp_formatter!(
    PiFormatter,
    "Pi",
    "Failed to parse existing Pi MCP config as JSON",
    true,
    true
);

/// Formatter for Qwen Code's project settings (`.qwen/settings.json`), which
/// stores MCP servers alongside unrelated settings.
#[derive(Debug)]
pub struct QwenCodeFormatter;

impl_standard_mcp_formatter!(
    QwenCodeFormatter,
    "Qwen Code",
    "Failed to parse existing Qwen Code MCP config as JSON",
    true,
    true
);

/// Formatter for Kiro's workspace MCP configuration (.kiro/settings/mcp.json).
#[derive(Debug)]
pub struct KiroFormatter;

fn server_to_kiro_json(config: &McpServerConfig) -> Value {
    let mut server = server_to_json(config);
    if let Some(fields) = server.as_object_mut() {
        fields.insert("disabled".to_string(), json!(config.disabled));
    }
    server
}

impl_standard_mcp_formatter!(
    KiroFormatter,
    "Kiro",
    "Failed to parse existing Kiro MCP config as JSON",
    true,
    false,
    server_to_kiro_json,
    &[
        "disabled",
        "autoApprove",
        "disabledTools",
        "oauthScopes",
        "oauth",
    ]
);

/// Formatter for Kimi Code CLI's project MCP configuration (`.kimi-code/mcp.json`).
#[derive(Debug)]
pub struct KimiFormatter;

fn server_to_kimi_json(config: &McpServerConfig) -> Value {
    let mut server = server_to_json(config);
    if config.transport_type.as_deref() == Some("sse")
        && let Some(fields) = server.as_object_mut()
    {
        fields.remove("type");
        fields.insert("transport".to_string(), json!("sse"));
    }
    server
}

impl_standard_mcp_formatter!(
    KimiFormatter,
    "Kimi Code CLI",
    "Failed to parse existing Kimi Code CLI MCP config as JSON",
    true,
    true,
    server_to_kimi_json
);

/// Formatter for Kilo Code's project config (`.kilo/kilo.json`).
#[derive(Debug)]
pub struct KiloCodeFormatter;

fn kilocode_parse_options() -> ParseOptions {
    ParseOptions {
        allow_trailing_commas: true,
        ..ParseOptions::default()
    }
}

fn parse_kilocode_config(content: &str) -> Result<Value> {
    parse_to_serde_value(content, &kilocode_parse_options())
        .context("Failed to parse existing Kilo Code config as JSONC")
}

fn kilocode_cst_value(value: &Value) -> CstInputValue {
    match value {
        Value::Null => CstInputValue::Null,
        Value::Bool(value) => CstInputValue::Bool(*value),
        Value::Number(value) => CstInputValue::Number(value.to_string()),
        Value::String(value) => CstInputValue::String(value.clone()),
        Value::Array(values) => {
            CstInputValue::Array(values.iter().map(kilocode_cst_value).collect())
        }
        Value::Object(values) => CstInputValue::Object(
            values
                .iter()
                .map(|(name, value)| (name.clone(), kilocode_cst_value(value)))
                .collect(),
        ),
    }
}

fn kilocode_mcp_object(root_object: &CstObject) -> Result<CstObject> {
    anyhow::ensure!(
        root_object
            .properties()
            .iter()
            .filter(|property| property.decoded_name().as_deref() == Some("mcp"))
            .count()
            <= 1,
        "Kilo Code config contains duplicate mcp properties"
    );
    if root_object.get("mcp").is_none() {
        root_object.append("mcp", CstInputValue::Object(Vec::new()));
    }

    root_object
        .object_value("mcp")
        .context("Kilo Code mcp setting must be a JSON object")
}

fn merge_kilocode_config(
    existing_content: &str,
    new_servers: &BTreeMap<&str, &McpServerConfig>,
    unmanaged_server_names: Option<&BTreeSet<String>>,
) -> Result<String> {
    let existing_doc = parse_kilocode_config(existing_content)?;
    let existing_servers = match existing_doc.get("mcp") {
        Some(Value::Object(servers)) => servers.clone(),
        Some(_) => anyhow::bail!("Kilo Code mcp setting must be a JSON object"),
        None => Map::new(),
    };
    let root = CstRootNode::parse(existing_content, &kilocode_parse_options())
        .context("Failed to parse existing Kilo Code config as JSONC")?;
    let root_object = root
        .object_value_or_create()
        .context("Kilo Code config must contain a JSON object")?;
    let mcp_object = kilocode_mcp_object(&root_object)?;
    let mut names = BTreeSet::new();
    for name in mcp_object
        .properties()
        .iter()
        .filter_map(|property| property.decoded_name())
    {
        anyhow::ensure!(
            names.insert(name.clone()),
            "Kilo Code config contains duplicate MCP server name: {name:?}"
        );
    }

    if let Some(unmanaged_server_names) = unmanaged_server_names {
        for name in existing_servers.keys() {
            if !unmanaged_server_names.contains(name)
                && !new_servers.contains_key(name.as_str())
                && let Some(property) = mcp_object.get(name)
            {
                property.remove();
            }
        }
    }

    for (name, config) in new_servers {
        let server = server_to_opencode_json(config);
        let cst_server = kilocode_cst_value(&server);
        if let Some(property) = mcp_object.get(name) {
            property.set_value(cst_server);
        } else {
            mcp_object.append(name, cst_server);
        }
    }

    Ok(root.to_string())
}

impl McpFormatter for KiloCodeFormatter {
    fn format(&self, servers: &BTreeMap<&str, &McpServerConfig>) -> Value {
        json!({
            "mcp": json_map_from_server_refs(servers, server_to_opencode_json)
        })
    }

    fn parse_existing(&self, content: &str) -> Result<BTreeMap<String, Value>> {
        let parsed = parse_kilocode_config(content)?;
        match parsed.get("mcp") {
            Some(Value::Object(servers)) => Ok(servers
                .iter()
                .map(|(name, config)| (name.clone(), config.clone()))
                .collect()),
            Some(_) => anyhow::bail!("Kilo Code mcp setting must be a JSON object"),
            None => Ok(BTreeMap::new()),
        }
    }

    fn merge(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
    ) -> Result<String> {
        merge_kilocode_config(existing_content, new_servers, None)
    }

    fn merge_with_unmanaged_servers(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
        unmanaged_server_names: Option<&BTreeSet<String>>,
    ) -> Result<String> {
        merge_kilocode_config(existing_content, new_servers, unmanaged_server_names)
    }

    fn cleanup_removed_servers(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
    ) -> Result<String> {
        merge_kilocode_config(existing_content, new_servers, Some(&BTreeSet::new()))
    }

    fn preserve_on_overwrite(&self) -> bool {
        true
    }

    fn preserve_unmanaged_on_merge(&self) -> bool {
        true
    }
}

/// Formatter for Junie (.junie/mcp/mcp.json), which uses the standard MCP
/// server shape and keeps other project settings in the same file.
#[derive(Debug)]
pub struct JunieFormatter;

fn merge_standard_mcp_config(
    existing_content: &str,
    new_servers: &BTreeMap<&str, &McpServerConfig>,
    unmanaged_server_names: Option<&BTreeSet<String>>,
    agent_name: &str,
    server_to_value: fn(&McpServerConfig) -> Value,
    preserve_existing_fields: &[&str],
) -> Result<String> {
    let mut existing_doc: Value = serde_json::from_str(existing_content)
        .with_context(|| format!("Failed to parse existing {agent_name} MCP config as JSON"))?;
    let mut existing_servers = if let Some(obj) = existing_doc
        .get_mut("mcpServers")
        .and_then(|value| value.as_object_mut())
    {
        std::mem::take(obj).into_iter().collect()
    } else {
        BTreeMap::new()
    };

    if let Some(unmanaged_server_names) = unmanaged_server_names {
        existing_servers.retain(|name, _| {
            unmanaged_server_names.contains(name) || new_servers.contains_key(name.as_str())
        });
    }

    for (name, config) in new_servers {
        let mut server = server_to_value(config);
        if let (Some(server_object), Some(existing_object)) = (
            server.as_object_mut(),
            existing_servers.get(*name).and_then(Value::as_object),
        ) {
            for field in preserve_existing_fields {
                if !server_object.contains_key(*field)
                    && let Some(value) = existing_object.get(*field)
                {
                    server_object.insert((*field).to_string(), value.clone());
                }
            }
        }
        existing_servers.insert((*name).to_string(), server);
    }

    if let Some(doc_obj) = existing_doc.as_object_mut() {
        doc_obj.insert(
            "mcpServers".to_string(),
            Value::Object(json_map_from_values(existing_servers)),
        );
    } else {
        existing_doc = json!({
            "mcpServers": json_map_from_values(existing_servers)
        });
    }

    serde_json::to_string_pretty(&existing_doc)
        .with_context(|| format!("Failed to serialize merged {agent_name} config"))
}

impl_standard_mcp_formatter!(
    JunieFormatter,
    "Junie",
    "Failed to parse existing Junie MCP config as JSON",
    true,
    true
);

impl McpFormatter for OpenCodeFormatter {
    fn format(&self, servers: &BTreeMap<&str, &McpServerConfig>) -> Value {
        let mcp_servers = json_map_from_server_refs(servers, server_to_opencode_json);

        json!({
            "$schema": "https://opencode.ai/config.json",
            "mcp": mcp_servers
        })
    }

    fn parse_existing(&self, content: &str) -> Result<BTreeMap<String, Value>> {
        let mut parsed: Value = serde_json::from_str(content)
            .context("Failed to parse existing OpenCode MCP config as JSON")?;

        let servers = if let Some(obj) = parsed.get_mut("mcp").and_then(|v| v.as_object_mut()) {
            std::mem::take(obj).into_iter().collect()
        } else {
            BTreeMap::new()
        };

        Ok(servers)
    }

    fn merge(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
    ) -> Result<String> {
        // Parse existing document to preserve other fields
        let mut existing_doc: Value =
            serde_json::from_str(existing_content).unwrap_or_else(|_| json!({}));

        let mut existing_servers =
            if let Some(obj) = existing_doc.get_mut("mcp").and_then(|v| v.as_object_mut()) {
                std::mem::take(obj).into_iter().collect()
            } else {
                BTreeMap::new()
            };

        for (name, config) in new_servers {
            existing_servers.insert((*name).to_string(), server_to_opencode_json(config));
        }

        // Update only the mcp key
        if let Some(doc_obj) = existing_doc.as_object_mut() {
            doc_obj.insert(
                "mcp".to_string(),
                Value::Object(json_map_from_values(existing_servers)),
            );
            // Add schema if missing
            if !doc_obj.contains_key("$schema") {
                doc_obj.insert(
                    "$schema".to_string(),
                    json!("https://opencode.ai/config.json"),
                );
            }
        } else {
            // If existing content wasn't an object, overwrite it entirely
            existing_doc = json!({
                "$schema": "https://opencode.ai/config.json",
                "mcp": Value::Object(json_map_from_values(existing_servers))
            });
        }

        serde_json::to_string_pretty(&existing_doc).context("Failed to serialize merged config")
    }

    fn cleanup_removed_servers(
        &self,
        existing_content: &str,
        new_servers: &BTreeMap<&str, &McpServerConfig>,
    ) -> Result<String> {
        // For OpenCode, preserve other settings but clean up removed servers
        let mut existing_doc: Value =
            serde_json::from_str(existing_content).unwrap_or_else(|_| json!({}));

        let existing_servers =
            if let Some(obj) = existing_doc.get_mut("mcp").and_then(|v| v.as_object_mut()) {
                std::mem::take(obj).into_iter().collect()
            } else {
                BTreeMap::new()
            };

        // Filter existing servers to only keep those that are in new_servers
        let filtered_existing: BTreeMap<String, Value> = existing_servers
            .into_iter()
            .filter(|(name, _)| new_servers.contains_key(name.as_str()))
            .collect();

        // Add new servers
        let mut final_servers = filtered_existing;
        for (name, config) in new_servers {
            final_servers.insert((*name).to_string(), server_to_opencode_json(config));
        }

        // Update only the mcp key, preserving other settings
        if let Some(doc_obj) = existing_doc.as_object_mut() {
            doc_obj.insert(
                "mcp".to_string(),
                Value::Object(json_map_from_values(final_servers)),
            );
            // Add schema if missing
            if !doc_obj.contains_key("$schema") {
                doc_obj.insert(
                    "$schema".to_string(),
                    json!("https://opencode.ai/config.json"),
                );
            }
        } else {
            // If existing content wasn't an object, overwrite it entirely
            existing_doc = json!({
                "$schema": "https://opencode.ai/config.json",
                "mcp": Value::Object(json_map_from_values(final_servers))
            });
        }

        serde_json::to_string_pretty(&existing_doc).context("Failed to serialize cleaned config")
    }

    fn preserve_on_overwrite(&self) -> bool {
        true
    }
}

/// Convert McpServerConfig to OpenCode JSON format
fn server_to_opencode_json(config: &McpServerConfig) -> Value {
    let mut obj = Map::new();

    if let Some(ref url) = config.url {
        obj.insert("type".to_string(), json!("remote"));
        obj.insert("url".to_string(), json!(url));
        if !config.headers.is_empty() {
            obj.insert(
                "headers".to_string(),
                serde_json::to_value(&config.headers).unwrap_or_else(|_| json!({})),
            );
        }
    } else {
        obj.insert("type".to_string(), json!("local"));

        let mut command_parts = Vec::new();
        if let Some(ref cmd) = config.command {
            command_parts.push(cmd.clone());
        }
        command_parts.extend(config.args.clone());

        obj.insert("command".to_string(), json!(command_parts));

        if !config.env.is_empty() {
            obj.insert(
                "environment".to_string(),
                serde_json::to_value(&config.env).unwrap_or_else(|_| json!({})),
            );
        }
    }

    // Explicitly set enabled status
    obj.insert("enabled".to_string(), json!(!config.disabled));

    Value::Object(obj)
}

// =============================================================================
// Helper Functions
// =============================================================================

/// Restrict file permissions to owner-only (read/write) on Unix systems.
/// This is used to protect MCP configuration files that may contain credentials.
/// This function explicitly enforces permissions on existing files.
#[cfg(unix)]
pub(crate) fn set_restricted_permissions(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

#[cfg(unix)]
pub(crate) fn set_restricted_directory_permissions(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

/// Render a protected DACL granting full control only to a validated user SID.
///
/// SID input is kept numeric-only so this policy cannot accidentally interpret
/// an account name or group alias (for example, `Users`) as an identity.
#[cfg(any(windows, test))]
fn render_owner_only_dacl(sid: &str) -> Result<String> {
    let mut components = sid.split('-');
    anyhow::ensure!(components.next() == Some("S"), "invalid Windows SID: {sid}");
    anyhow::ensure!(components.next() == Some("1"), "invalid Windows SID: {sid}");

    let _authority = components
        .next()
        .filter(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value <= 0x0000_FFFF_FFFF_FFFF)
        .ok_or_else(|| anyhow::anyhow!("invalid Windows SID authority: {sid}"))?;
    let subauthorities: Vec<u32> = components
        .map(|value| {
            if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err("non-decimal subauthority");
            }
            value
                .parse::<u32>()
                .map_err(|_| "out-of-range subauthority")
        })
        .collect::<std::result::Result<_, _>>()
        .map_err(|_| anyhow::anyhow!("invalid Windows SID subauthority: {sid}"))?;
    anyhow::ensure!(
        !subauthorities.is_empty() && subauthorities.len() <= 15,
        "invalid Windows SID subauthority count: {sid}"
    );
    Ok(format!("D:P(A;;FA;;;{sid})"))
}

/// Restrict file permissions on Windows to the current process-token user.
/// The DACL is protected and read back before success is reported.
#[cfg(windows)]
pub(crate) fn set_restricted_permissions(path: &Path) -> std::io::Result<()> {
    windows_mcp_acl::set_owner_only(path)
}

#[cfg(windows)]
pub(crate) fn set_restricted_directory_permissions(path: &Path) -> std::io::Result<()> {
    windows_mcp_acl::set_owner_only(path)
}

#[cfg(windows)]
pub(crate) fn preserve_windows_file_dacl(source: &Path, destination: &Path) -> std::io::Result<()> {
    windows_mcp_acl::preserve_dacl(source, destination)
}

#[cfg(windows)]
pub(crate) fn preserve_windows_file_owner_sid(
    source: &Path,
    destination: &Path,
) -> std::io::Result<()> {
    windows_mcp_acl::preserve_owner_sid(source, destination)
}

#[cfg(windows)]
pub(crate) fn verify_restricted_permissions(path: &Path) -> std::io::Result<()> {
    let sid = windows_mcp_acl::current_process_user_sid()?;
    windows_mcp_acl::verify_owner_only(path, &sid)
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn set_restricted_permissions(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn set_restricted_directory_permissions(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(windows)]
mod windows_mcp_acl {
    use std::ffi::c_void;
    use std::io;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr::{addr_of, null_mut};

    use windows_sys::Win32::Foundation::{CloseHandle, HLOCAL, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        GetNamedSecurityInfoW, SE_FILE_OBJECT, SetNamedSecurityInfoW,
    };
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
        DACL_SECURITY_INFORMATION, GetAce, GetAclInformation, GetSecurityDescriptorControl,
        GetSecurityDescriptorDacl, GetTokenInformation, IsValidSid,
        PROTECTED_DACL_SECURITY_INFORMATION, SE_DACL_PROTECTED, TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    const SDDL_REVISION_1: u32 = 1;
    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;

    struct LocalAllocation(*mut c_void);

    impl Drop for LocalAllocation {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: These allocations are returned by LocalAlloc-backed
                // Windows security APIs and must be released with LocalFree.
                unsafe {
                    LocalFree(self.0 as HLOCAL);
                }
            }
        }
    }

    struct TokenHandle(windows_sys::Win32::Foundation::HANDLE);

    impl Drop for TokenHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: OpenProcessToken created this owned handle.
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    #[derive(Debug, PartialEq, Eq)]
    struct DaclSnapshot {
        present: bool,
        acl: Option<Vec<u8>>,
        protected: bool,
    }

    struct NamedDacl {
        _descriptor: LocalAllocation,
        acl: *mut ACL,
        snapshot: DaclSnapshot,
    }

    struct NamedOwner {
        _descriptor: LocalAllocation,
        owner: *mut c_void,
        sid: String,
    }

    fn api_error() -> io::Error {
        io::Error::last_os_error()
    }

    fn path_wide(path: &Path) -> io::Result<Vec<u16>> {
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Windows path contains an interior NUL",
            ));
        }
        wide.push(0);
        Ok(wide)
    }

    fn named_dacl(path: &Path) -> io::Result<NamedDacl> {
        let wide_path = path_wide(path)?;
        // SAFETY: GetNamedSecurityInfoW initializes the descriptor on success;
        // LocalAllocation releases it after the DACL snapshot is copied.
        unsafe {
            let mut descriptor = null_mut();
            let status = GetNamedSecurityInfoW(
                wide_path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            );
            if status != 0 {
                return Err(io::Error::from_raw_os_error(status as i32));
            }
            if descriptor.is_null() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Windows returned an empty security descriptor",
                ));
            }
            let descriptor = LocalAllocation(descriptor);
            let mut present = 0;
            let mut acl = null_mut();
            let mut defaulted = 0;
            if GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut acl, &mut defaulted) == 0
            {
                return Err(api_error());
            }
            let mut control = 0;
            let mut revision = 0;
            if GetSecurityDescriptorControl(descriptor.0, &mut control, &mut revision) == 0 {
                return Err(api_error());
            }
            let acl_bytes = if acl.is_null() {
                None
            } else {
                let size = (*acl).AclSize as usize;
                Some(std::slice::from_raw_parts(acl.cast::<u8>(), size).to_vec())
            };
            Ok(NamedDacl {
                _descriptor: descriptor,
                acl,
                snapshot: DaclSnapshot {
                    present: present != 0,
                    acl: acl_bytes,
                    protected: control & SE_DACL_PROTECTED != 0,
                },
            })
        }
    }

    fn named_owner(path: &Path) -> io::Result<NamedOwner> {
        use windows_sys::Win32::Security::OWNER_SECURITY_INFORMATION;

        let wide_path = path_wide(path)?;
        // SAFETY: GetNamedSecurityInfoW initializes the descriptor and owner
        // pointer on success. LocalAllocation keeps the SID's storage alive.
        unsafe {
            let mut owner = null_mut();
            let mut descriptor = null_mut();
            let status = GetNamedSecurityInfoW(
                wide_path.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            );
            if status != 0 {
                return Err(io::Error::from_raw_os_error(status as i32));
            }
            if descriptor.is_null() || owner.is_null() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Windows returned an empty .gitignore owner SID or security descriptor",
                ));
            }
            let descriptor = LocalAllocation(descriptor);
            let sid = sid_to_string(owner)?;
            Ok(NamedOwner {
                _descriptor: descriptor,
                owner,
                sid,
            })
        }
    }

    pub(super) fn preserve_owner_sid(source: &Path, destination: &Path) -> io::Result<()> {
        use windows_sys::Win32::Security::OWNER_SECURITY_INFORMATION;

        let source_owner = named_owner(source)?;
        if source_owner.sid == named_owner(destination)?.sid {
            return Ok(());
        }

        let wide_destination = path_wide(destination)?;
        // SAFETY: `source_owner.owner` points into the live security descriptor
        // retained by `source_owner`; the destination path is NUL-terminated.
        let status = unsafe {
            SetNamedSecurityInfoW(
                wide_destination.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                source_owner.owner,
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }

        let staged_owner = named_owner(destination)?;
        if staged_owner.sid != source_owner.sid {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "staged .gitignore owner SID does not match the original",
            ));
        }
        Ok(())
    }

    pub(super) fn preserve_dacl(source: &Path, destination: &Path) -> io::Result<()> {
        use windows_sys::Win32::Security::{
            PROTECTED_DACL_SECURITY_INFORMATION, UNPROTECTED_DACL_SECURITY_INFORMATION,
        };

        let source_dacl = named_dacl(source)?;
        if !source_dacl.snapshot.present || source_dacl.acl.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Refusing to copy an absent or NULL .gitignore DACL",
            ));
        }
        if named_dacl(destination)?.snapshot == source_dacl.snapshot {
            return Ok(());
        }

        let wide_destination = path_wide(destination)?;
        let protection = if source_dacl.snapshot.protected {
            PROTECTED_DACL_SECURITY_INFORMATION
        } else {
            UNPROTECTED_DACL_SECURITY_INFORMATION
        };
        // SAFETY: The source descriptor keeps the ACL pointer valid for the
        // duration of SetNamedSecurityInfoW, and the destination path is NUL-terminated.
        let status = unsafe {
            SetNamedSecurityInfoW(
                wide_destination.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | protection,
                null_mut(),
                null_mut(),
                source_dacl.acl,
                null_mut(),
            )
        };
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        if named_dacl(destination)?.snapshot != source_dacl.snapshot {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "staged .gitignore DACL does not match the original",
            ));
        }
        Ok(())
    }

    fn sid_to_string(sid: *mut c_void) -> io::Result<String> {
        // SAFETY: The caller supplies a SID pointer from a validated token or
        // a validated ACE in a Windows security descriptor.
        unsafe {
            if IsValidSid(sid) == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Windows returned an invalid SID",
                ));
            }
            let mut string_sid = std::ptr::null_mut();
            if ConvertSidToStringSidW(sid, &mut string_sid) == 0 || string_sid.is_null() {
                return Err(api_error());
            }
            let allocation = LocalAllocation(string_sid.cast());
            let mut length = 0;
            while *string_sid.add(length) != 0 {
                length += 1;
            }
            let value = String::from_utf16(std::slice::from_raw_parts(string_sid, length))
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            drop(allocation);
            Ok(value)
        }
    }

    pub(super) fn current_process_user_sid() -> io::Result<String> {
        // SAFETY: GetCurrentProcess returns the current process pseudo-handle;
        // OpenProcessToken opens an owned query-only token handle.
        unsafe {
            let mut token = null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(api_error());
            }
            let token = TokenHandle(token);

            let mut required = 0;
            GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut required);
            if required < size_of::<TOKEN_USER>() as u32 {
                return Err(api_error());
            }
            let word_size = size_of::<usize>();
            let mut buffer = vec![0usize; (required as usize).div_ceil(word_size)];
            if GetTokenInformation(
                token.0,
                TokenUser,
                buffer.as_mut_ptr().cast(),
                required,
                &mut required,
            ) == 0
            {
                return Err(api_error());
            }
            let token_user = &*(buffer.as_ptr().cast::<TOKEN_USER>());
            sid_to_string(token_user.User.Sid)
        }
    }

    pub(super) fn verify_owner_only(path: &Path, expected_sid: &str) -> io::Result<()> {
        let wide_path = path_wide(path)?;
        // SAFETY: GetNamedSecurityInfoW initializes the descriptor on success;
        // LocalAllocation releases it after the DACL has been inspected.
        unsafe {
            let mut descriptor = null_mut();
            let status = GetNamedSecurityInfoW(
                wide_path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            );
            if status != 0 {
                return Err(io::Error::from_raw_os_error(status as i32));
            }
            let descriptor = LocalAllocation(descriptor);

            let mut control = 0;
            let mut revision = 0;
            if GetSecurityDescriptorControl(descriptor.0, &mut control, &mut revision) == 0 {
                return Err(api_error());
            }
            if control & SE_DACL_PROTECTED == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "MCP file DACL is not protected from inheritance",
                ));
            }

            let mut dacl_present = 0;
            let mut dacl: *mut ACL = null_mut();
            let mut dacl_defaulted = 0;
            if GetSecurityDescriptorDacl(
                descriptor.0,
                &mut dacl_present,
                &mut dacl,
                &mut dacl_defaulted,
            ) == 0
            {
                return Err(api_error());
            }
            if dacl_present == 0 || dacl.is_null() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "MCP file has no explicit DACL",
                ));
            }

            let mut acl_info = ACL_SIZE_INFORMATION::default();
            if GetAclInformation(
                dacl,
                (&mut acl_info as *mut ACL_SIZE_INFORMATION).cast(),
                size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            ) == 0
            {
                return Err(api_error());
            }
            if acl_info.AceCount != 1 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "MCP file DACL contains unexpected access entries",
                ));
            }

            let mut ace = null_mut();
            if GetAce(dacl, 0, &mut ace) == 0 || ace.is_null() {
                return Err(api_error());
            }
            let header = &*(ace.cast::<windows_sys::Win32::Security::ACE_HEADER>());
            if header.AceType != ACCESS_ALLOWED_ACE_TYPE || header.AceFlags != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "MCP file DACL is not a single explicit allow entry",
                ));
            }
            let allowed = &*(ace.cast::<ACCESS_ALLOWED_ACE>());
            if allowed.Mask != FILE_ALL_ACCESS {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "MCP file DACL does not grant exactly full control",
                ));
            }
            let ace_sid = addr_of!(allowed.SidStart).cast_mut().cast::<c_void>();
            if sid_to_string(ace_sid)? != expected_sid {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "MCP file DACL does not grant access only to the process-token user",
                ));
            }
            drop(descriptor);
            Ok(())
        }
    }

    const ERROR_FILE_NOT_FOUND: u32 = 2;
    const ERROR_PATH_NOT_FOUND: u32 = 3;
    const ERROR_ACCESS_DENIED: u32 = 5;
    const ERROR_SHARING_VIOLATION: u32 = 32;
    const SET_OWNER_ONLY_MAX_ATTEMPTS: usize = 5;

    fn is_transient_acl_propagation_error(status: u32) -> bool {
        matches!(
            status,
            ERROR_FILE_NOT_FOUND
                | ERROR_PATH_NOT_FOUND
                | ERROR_ACCESS_DENIED
                | ERROR_SHARING_VIOLATION
        )
    }

    pub(super) fn set_owner_only(path: &Path) -> io::Result<()> {
        let sid = current_process_user_sid()?;
        // Fast path: if the path already has the exact verified owner-only
        // protected DACL, skip SetNamedSecurityInfoW. On directories,
        // SetNamedSecurityInfoW walks descendant entries to reconcile
        // inheritance and can race with concurrent operations in sibling
        // project state directories under a shared local data root.
        if verify_owner_only(path, &sid).is_ok() {
            return Ok(());
        }

        let sddl = super::render_owner_only_dacl(&sid)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
        let mut wide_sddl: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
        let wide_path = path_wide(path)?;

        // SAFETY: The SDDL and path buffers are NUL-terminated and remain live
        // through both Windows calls. The descriptor is released with LocalFree.
        unsafe {
            let mut descriptor = null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide_sddl.as_mut_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            ) == 0
                || descriptor.is_null()
            {
                return Err(api_error());
            }
            let descriptor = LocalAllocation(descriptor);
            let mut dacl_present = 0;
            let mut dacl: *mut ACL = null_mut();
            let mut dacl_defaulted = 0;
            if GetSecurityDescriptorDacl(
                descriptor.0,
                &mut dacl_present,
                &mut dacl,
                &mut dacl_defaulted,
            ) == 0
                || dacl_present == 0
                || dacl.is_null()
            {
                return Err(api_error());
            }
            let mut last_status = 0;
            for attempt in 0..SET_OWNER_ONLY_MAX_ATTEMPTS {
                let status = SetNamedSecurityInfoW(
                    wide_path.as_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                    null_mut(),
                    null_mut(),
                    dacl,
                    null_mut(),
                );
                if status == 0 {
                    last_status = 0;
                    break;
                }
                if verify_owner_only(path, &sid).is_ok() {
                    return Ok(());
                }
                last_status = status;
                if !is_transient_acl_propagation_error(status)
                    || attempt + 1 == SET_OWNER_ONLY_MAX_ATTEMPTS
                {
                    return Err(io::Error::from_raw_os_error(status as i32));
                }
                std::thread::sleep(std::time::Duration::from_millis(10 * (attempt as u64 + 1)));
                if verify_owner_only(path, &sid).is_ok() {
                    return Ok(());
                }
            }
            if last_status != 0 {
                return Err(io::Error::from_raw_os_error(last_status as i32));
            }
        }

        verify_owner_only(path, &sid)
    }
}

/// No-op on other systems.
#[cfg(not(any(unix, windows)))]
fn set_restricted_permissions(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

pub(crate) fn set_restricted_mcp_staging_permissions(path: &Path) -> Result<()> {
    set_restricted_permissions(path).with_context(|| {
        format!(
            "Failed to restrict permissions on staged MCP file: {}",
            path.display()
        )
    })
}

/// Reject symlinks and non-directory parents beneath an MCP agent's trusted
/// root before touching its config path. Project-root symlinks are intentional:
/// canonicalizing the root first preserves that behavior while checking every
/// component below it.
pub(crate) fn validate_mcp_config_path(
    agent: McpAgent,
    project_root: &Path,
    config_path: &Path,
) -> Result<()> {
    let (canonical_root, relative_path) = if agent.is_global() {
        // Claude Desktop is intentionally rooted at the platform-selected user
        // config directory, not at project_root. Treat that configured root (or
        // its nearest existing ancestor when it does not exist yet) as trusted;
        // reject symlinks in all remaining components, including the final file.
        let global_root = dirs::config_dir()
            .ok_or_else(|| anyhow::anyhow!("Cannot resolve global MCP config directory"))?;
        let expected_path = agent
            .resolved_config_path(project_root)
            .ok_or_else(|| anyhow::anyhow!("Cannot resolve global MCP config path"))?;
        anyhow::ensure!(
            config_path == expected_path,
            "MCP config path does not match the global agent destination"
        );

        let mut trusted_root = global_root;
        loop {
            match fs::canonicalize(&trusted_root) {
                Ok(canonical_root) => {
                    anyhow::ensure!(
                        canonical_root.is_dir(),
                        "Global MCP config root is not a directory: {}",
                        trusted_root.display()
                    );
                    let relative_path =
                        expected_path.strip_prefix(&trusted_root).with_context(|| {
                            format!(
                                "Global MCP config path is outside its configured root: {}",
                                expected_path.display()
                            )
                        })?;
                    break (canonical_root, relative_path.to_path_buf());
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    trusted_root = trusted_root
                        .parent()
                        .ok_or_else(|| {
                            anyhow::anyhow!(
                                "Cannot find an existing ancestor of the global MCP root"
                            )
                        })?
                        .to_path_buf();
                }
                Err(error) => {
                    return Err(error).with_context(|| {
                        format!(
                            "Failed to resolve global MCP config root: {}",
                            trusted_root.display()
                        )
                    });
                }
            }
        }
    } else {
        let supported = if agent == McpAgent::KiloCode {
            McpAgent::kilo_config_paths(project_root).any(|path| path == config_path)
        } else {
            agent.resolved_config_path(project_root).as_deref() == Some(config_path)
        };
        anyhow::ensure!(
            supported,
            "MCP config path does not match the project agent destination"
        );
        let canonical_root = fs::canonicalize(project_root).with_context(|| {
            format!("Failed to resolve project root: {}", project_root.display())
        })?;
        anyhow::ensure!(
            canonical_root.is_dir(),
            "Project root is not a directory: {}",
            project_root.display()
        );
        let relative_path = config_path
            .strip_prefix(project_root)
            .context("MCP project config path is outside the project root")?;
        (canonical_root, relative_path.to_path_buf())
    };

    validate_mcp_path_components(&canonical_root, &relative_path)
}

fn validate_mcp_path_components(canonical_root: &Path, relative_path: &Path) -> Result<()> {
    let components: Vec<_> = relative_path.components().collect();
    anyhow::ensure!(
        !components.is_empty()
            && components
                .iter()
                .all(|component| matches!(component, Component::Normal(_))),
        "Invalid relative MCP config path: {}",
        relative_path.display()
    );

    let mut current = canonical_root.to_path_buf();
    for (index, component) in components.iter().enumerate() {
        let Component::Normal(name) = component else {
            unreachable!("MCP path components were validated above")
        };
        current.push(name);
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            // Once a component is missing, no later component can exist
            // beneath it. The path will be checked again after parent creation
            // and immediately before a write.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                return Err(error).with_context(|| {
                    format!(
                        "Failed to inspect MCP config path component: {}",
                        current.display()
                    )
                });
            }
        };

        anyhow::ensure!(
            !metadata.file_type().is_symlink(),
            "refusing symlinked MCP config path component: {}",
            current.display()
        );
        let is_final = index + 1 == components.len();
        if is_final {
            anyhow::ensure!(
                metadata.is_file(),
                "MCP config is not a regular file: {}",
                current.display()
            );
        } else {
            anyhow::ensure!(
                metadata.is_dir(),
                "MCP config parent is not a directory: {}",
                current.display()
            );
        }

        let canonical_component = fs::canonicalize(&current).with_context(|| {
            format!(
                "Failed to resolve MCP config path component: {}",
                current.display()
            )
        })?;
        anyhow::ensure!(
            canonical_component.starts_with(canonical_root),
            "MCP config path escapes its trusted root: {}",
            current.display()
        );
    }
    Ok(())
}

fn read_mcp_config_if_regular(
    agent: McpAgent,
    project_root: &Path,
    path: &Path,
) -> Result<Option<String>> {
    validate_mcp_config_path(agent, project_root, path)?;
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error)
                .with_context(|| format!("Failed to inspect MCP config: {}", path.display()));
        }
    };
    if metadata.file_type().is_symlink() {
        anyhow::bail!("refusing symlinked MCP config: {}", path.display());
    }
    if !metadata.is_file() {
        anyhow::bail!("MCP config is not a regular file: {}", path.display());
    }
    fs::read_to_string(path)
        .with_context(|| format!("Failed to read existing config: {}", path.display()))
        .map(Some)
}

fn set_mcp_restricted_permissions(agent: McpAgent, project_root: &Path, path: &Path) -> Result<()> {
    validate_mcp_config_path(agent, project_root, path)?;
    set_restricted_permissions(path).with_context(|| {
        format!(
            "Failed to set restricted permissions on MCP config: {}",
            path.display()
        )
    })
}

fn create_mcp_parent(agent: McpAgent, project_root: &Path, path: &Path) -> Result<()> {
    validate_mcp_config_path(agent, project_root, path)?;
    if let Some(parent) = path.parent().filter(|parent| !parent.exists()) {
        fs::create_dir_all(parent).with_context(|| {
            format!(
                "Failed to create MCP config directory: {}",
                parent.display()
            )
        })?;
    }
    validate_mcp_config_path(agent, project_root, path)
}

/// Convert McpServerConfig to JSON Value.
/// Efficiently converts the config using Serde, leveraging BTreeMap for order.
fn server_to_json(config: &McpServerConfig) -> Value {
    serde_json::to_value(config).unwrap_or_else(|_| json!({}))
}

/// Parse Codex CLI config TOML into a document table
fn parse_codex_doc(content: &str) -> Result<TomlTable> {
    let mut parsed: TomlValue =
        toml::from_str(content).context("Failed to parse existing Codex config as TOML")?;
    if let Some(table) = parsed.as_table_mut() {
        Ok(std::mem::take(table))
    } else {
        Ok(TomlTable::new())
    }
}

/// Convert TOML value recursively to JSON value for unified parsing APIs
fn toml_to_json_value(value: &TomlValue) -> Value {
    match value {
        TomlValue::String(s) => Value::String(s.clone()),
        TomlValue::Integer(i) => json!(*i),
        TomlValue::Float(f) => json!(*f),
        TomlValue::Boolean(b) => json!(*b),
        TomlValue::Datetime(d) => Value::String(d.to_string()),
        TomlValue::Array(arr) => Value::Array(arr.iter().map(toml_to_json_value).collect()),
        TomlValue::Table(table) => {
            let mut obj = Map::new();
            for (k, v) in table {
                obj.insert(k.clone(), toml_to_json_value(v));
            }
            Value::Object(obj)
        }
    }
}

/// Convert McpServerConfig into a Codex CLI TOML server table
fn server_to_codex_toml(config: &McpServerConfig) -> TomlValue {
    let mut table = TomlTable::new();

    if let Some(ref cmd) = config.command {
        table.insert("command".to_string(), TomlValue::String(cmd.clone()));
    }

    if !config.args.is_empty() {
        table.insert(
            "args".to_string(),
            TomlValue::Array(config.args.iter().cloned().map(TomlValue::String).collect()),
        );
    }

    if !config.env.is_empty() {
        let mut env_table = TomlTable::new();
        for (k, v) in &config.env {
            env_table.insert(k.clone(), TomlValue::String(v.clone()));
        }
        table.insert("env".to_string(), TomlValue::Table(env_table));
    }

    if let Some(ref url) = config.url {
        table.insert("url".to_string(), TomlValue::String(url.clone()));
    }

    if !config.headers.is_empty() {
        let mut headers_table = TomlTable::new();
        for (k, v) in &config.headers {
            headers_table.insert(k.clone(), TomlValue::String(v.clone()));
        }
        // Codex MCP schema uses `http_headers` for static headers.
        table.insert("http_headers".to_string(), TomlValue::Table(headers_table));
    }

    TomlValue::Table(table)
}

// =============================================================================
// MCP Generator
// =============================================================================

/// Result of MCP generation
#[derive(Debug, Default)]
pub struct McpSyncResult {
    pub created: usize,
    pub updated: usize,
    pub skipped: usize,
    pub errors: usize,
}

#[derive(Debug, thiserror::Error)]
#[error("fatal MCP ownership/safety failure: {0}")]
struct FatalMcpError(#[source] anyhow::Error);

fn fatal_mcp<T>(result: Result<T>) -> Result<T> {
    result.map_err(|error| FatalMcpError(error).into())
}

/// Generator for MCP configuration files
pub struct McpGenerator {
    servers: BTreeMap<String, McpServerConfig>,
    merge_strategy: McpMergeStrategy,
}

/// Resolved effective MCP configuration for a single enabled agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedAgentMcpConfig {
    /// The canonical MCP agent target.
    pub agent: McpAgent,
    /// The configured agent key name from `agentsync.toml` (used in diagnostics).
    pub config_agent_name: String,
    /// Effective merge strategy for this agent.
    pub merge_strategy: McpMergeStrategy,
    /// Effective MCP server map for this agent.
    pub servers: BTreeMap<String, McpServerConfig>,
}

struct McpGenerationOptions<'a> {
    dry_run: bool,
    ownership: Option<(&'a McpOwnershipStore, &'a BTreeSet<String>)>,
    allow_rebase: bool,
    config_path_override: Option<PathBuf>,
    diagnosis: Option<&'a mut McpCheck>,
    after_staging: Box<dyn FnOnce() -> Result<()> + 'a>,
}

impl McpGenerator {
    /// Create a new MCP generator from an iterator of server configurations.
    pub fn new<I>(servers: I, merge_strategy: McpMergeStrategy) -> Self
    where
        I: IntoIterator<Item = (String, McpServerConfig)>,
    {
        let servers = servers
            .into_iter()
            .map(|(name, mut server)| {
                crate::secrets::unescape_mcp_server_escapes(&mut server);
                (name, server)
            })
            .collect();
        Self {
            servers,
            merge_strategy,
        }
    }

    /// Generate MCP config for a specific agent
    pub fn generate_for_agent(
        &self,
        agent: McpAgent,
        project_root: &Path,
        dry_run: bool,
    ) -> Result<McpSyncResult> {
        let enabled_servers = self.get_enabled_servers();
        self.generate_for_agent_with_servers(
            agent,
            project_root,
            &enabled_servers,
            dry_run,
            None,
            false,
        )
    }

    /// Resolve the content to write from the exact previously-read file snapshot.
    fn prepare_mcp_content(
        &self,
        agent: McpAgent,
        formatter: &dyn McpFormatter,
        current: Option<&str>,
        servers: &BTreeMap<&str, &McpServerConfig>,
        managed: Option<&BTreeSet<String>>,
        tracked: bool,
    ) -> Result<String> {
        let render = || {
            let unmanaged = if self.merge_strategy == McpMergeStrategy::Merge
                && formatter.preserve_unmanaged_on_merge()
            {
                unmanaged_server_names_from_current(formatter, current, managed)?
            } else {
                None
            };
            self.resolve_config_content(formatter, current, servers, unmanaged.as_ref())
        };
        let result=render().map_err(|_| {
            anyhow::anyhow!(
                "Cannot render MCP configuration for {}. Check syntax and run agentsync doctor --mcp --agents {}.",
                agent.id(),agent.id()
            )
        });
        if tracked { fatal_mcp(result) } else { result }
    }

    fn resolve_config_content(
        &self,
        formatter: &dyn McpFormatter,
        current_content: Option<&str>,
        enabled_servers: &BTreeMap<&str, &McpServerConfig>,
        unmanaged_server_names: Option<&BTreeSet<String>>,
    ) -> Result<String> {
        if let Some(existing) =
            current_content.filter(|_| self.merge_strategy == McpMergeStrategy::Merge)
        {
            let existing_servers = formatter.parse_existing(existing)?;
            let removed_servers: Vec<&String> = existing_servers
                .keys()
                .filter(|name| !enabled_servers.contains_key(name.as_str()))
                .collect();

            let merged = if formatter.preserve_unmanaged_on_merge() {
                formatter.merge_with_unmanaged_servers(
                    existing,
                    enabled_servers,
                    unmanaged_server_names,
                )?
            } else if !removed_servers.is_empty() {
                if existing_servers.len() != enabled_servers.len() {
                    formatter.cleanup_removed_servers(existing, enabled_servers)?
                } else {
                    formatter.merge(existing, enabled_servers)?
                }
            } else {
                formatter.merge(existing, enabled_servers)?
            };
            Ok(merged)
        } else if let Some(existing) =
            current_content.filter(|_| self.merge_strategy == McpMergeStrategy::Overwrite)
            && formatter.preserve_on_overwrite()
        {
            formatter.cleanup_removed_servers(existing, enabled_servers)
        } else {
            formatter.format_to_string(enabled_servers)
        }
    }

    /// Write config (or report what would be done in dry-run mode), returning result delta.
    fn write_or_report_config(
        &self,
        agent: McpAgent,
        project_root: &Path,
        config_path: &Path,
        content: &str,
        was_existing: bool,
        dry_run: bool,
    ) -> Result<McpSyncResult> {
        let mut result = McpSyncResult::default();
        if dry_run {
            if was_existing {
                println!(
                    "  {} Would update MCP config: {}",
                    "→".cyan(),
                    config_path.display()
                );
                result.updated += 1;
            } else {
                println!(
                    "  {} Would create MCP config: {}",
                    "→".cyan(),
                    config_path.display()
                );
                result.created += 1;
            }
        } else {
            self.write_atomic_secure(agent, project_root, config_path, content)?;
            set_mcp_restricted_permissions(agent, project_root, config_path)?;
            if was_existing {
                println!(
                    "  {} Updated MCP config: {}",
                    "✔".green(),
                    config_path.display()
                );
                result.updated += 1;
            } else {
                println!(
                    "  {} Created MCP config: {}",
                    "✔".green(),
                    config_path.display()
                );
                result.created += 1;
            }
        }
        Ok(result)
    }

    /// Internal method to generate config using pre-calculated enabled servers
    fn generate_for_agent_with_servers(
        &self,
        agent: McpAgent,
        project_root: &Path,
        enabled_servers: &BTreeMap<&str, &McpServerConfig>,
        dry_run: bool,
        ownership: Option<(&McpOwnershipStore, &BTreeSet<String>)>,
        allow_rebase: bool,
    ) -> Result<McpSyncResult> {
        self.generate_for_agent_with_servers_and_hook(
            agent,
            project_root,
            enabled_servers,
            McpGenerationOptions {
                dry_run,
                ownership,
                allow_rebase,
                config_path_override: None,
                diagnosis: None,
                after_staging: Box::new(|| Ok(())),
            },
        )
    }

    fn generate_for_agent_with_servers_and_hook(
        &self,
        agent: McpAgent,
        project_root: &Path,
        enabled_servers: &BTreeMap<&str, &McpServerConfig>,
        options: McpGenerationOptions<'_>,
    ) -> Result<McpSyncResult> {
        let McpGenerationOptions {
            dry_run,
            ownership,
            allow_rebase,
            config_path_override,
            mut diagnosis,
            after_staging,
        } = options;
        let mut result = McpSyncResult::default();
        let formatter = agent.formatter();
        let config_path =
            match config_path_override.or_else(|| agent.resolved_config_path(project_root)) {
                Some(path) => path,
                None => {
                    result.skipped += 1;
                    return Ok(result);
                }
            };

        let can_cleanup_empty_servers = ownership.is_some()
            && match self.merge_strategy {
                McpMergeStrategy::Merge => formatter.preserve_unmanaged_on_merge(),
                McpMergeStrategy::Overwrite => formatter.preserve_on_overwrite(),
            };
        if enabled_servers.is_empty() && !can_cleanup_empty_servers && diagnosis.is_none() {
            result.skipped += 1;
            return Ok(result);
        }
        let managed_server_names: BTreeSet<String> = enabled_servers
            .keys()
            .map(|name| (*name).to_string())
            .collect();

        if !dry_run && let Some((store, agent_ids)) = ownership {
            fatal_mcp(validate_mcp_config_path(agent, project_root, &config_path))?;
            // Lock order: project ownership journal first, then one destination.
            // Do not acquire another project journal lock while holding this guard.
            let mut locked = fatal_mcp(store.lock())?;
            let config_id = store.config_path_id(project_root, &config_path);
            let ownership_record = locked.manifest().configs.get(&config_id);
            if enabled_servers.is_empty() && ownership_record.is_none() {
                result.skipped += 1;
                return Ok(result);
            }
            let _destination_lock = fatal_mcp(store.lock_config_path(&config_path))?;
            let current_content = fatal_mcp(read_mcp_config_if_regular(
                agent,
                project_root,
                &config_path,
            ))?;
            let pending_names_resolved = locked.resolve_pending_managed_server_names(
                project_root,
                &config_path,
                current_content.as_deref(),
            );
            let previously_managed_server_names = locked
                .manifest()
                .managed_server_names
                .get(&config_id)
                .cloned();
            let content = self.prepare_mcp_content(
                agent,
                formatter.as_ref(),
                current_content.as_deref(),
                enabled_servers,
                previously_managed_server_names.as_ref(),
                locked.manifest().configs.contains_key(&config_id),
            )?;
            let state = State::classify(
                locked.manifest().configs.get(&config_id),
                current_content.as_deref(),
                &content,
                agent,
            );
            if let Some(output) = diagnosis.as_deref_mut() {
                output.record(state, current_content.as_deref(), &content, agent);
                if !state.repairable() {
                    return Ok(result);
                }
            }
            if allow_rebase && state.blocked() {
                tracing::warn!(
                    config_path = %config_path.display(),
                    "Explicit MCP ownership rebase accepted; the original snapshot is retained and a later revert can discard intervening edits"
                );
            }
            let allow_rebase = allow_rebase
                || state == State::FormatOnly
                || (diagnosis.is_some() && state == State::Missing);
            let retry_pending_initial_creation = diagnosis.is_none()
                && current_content.is_none()
                && state == State::Missing
                && pending_names_resolved
                && locked
                    .manifest()
                    .configs
                    .get(&config_id)
                    .is_some_and(|record| record.pre_write_sha256.is_none());
            if !retry_pending_initial_creation {
                fatal_mcp(state.validate(agent, &config_path, allow_rebase))?;
            }
            let was_existing = current_content.is_some();
            if current_content.as_deref() == Some(content.as_str()) {
                let owners_changed = locked.add_owners_if_recorded(
                    project_root,
                    &config_path,
                    current_content.as_deref(),
                    agent_ids.clone(),
                );
                let journal_changed = fatal_mcp(locked.record_before_write_with_rebase(
                    project_root,
                    &config_path,
                    agent_ids.clone(),
                    current_content.as_deref(),
                    &content,
                    allow_rebase,
                ))?;
                let managed_names_changed = locked.set_managed_server_names(
                    project_root,
                    &config_path,
                    &managed_server_names,
                );
                let pending_names_cleared =
                    locked.clear_pending_managed_server_names(project_root, &config_path);
                fatal_mcp(set_mcp_restricted_permissions(
                    agent,
                    project_root,
                    &config_path,
                ))?;
                if owners_changed
                    || journal_changed
                    || managed_names_changed
                    || pending_names_cleared
                    || pending_names_resolved
                {
                    fatal_mcp(locked.persist())?;
                }
                result.skipped += 1;
                return Ok(result);
            }

            fatal_mcp(locked.record_before_write_with_rebase(
                project_root,
                &config_path,
                agent_ids.clone(),
                current_content.as_deref(),
                &content,
                allow_rebase,
            ))?;
            locked.set_pending_managed_server_names(
                project_root,
                &config_path,
                &managed_server_names,
            );
            fatal_mcp(locked.persist())?;
            if fatal_mcp(read_mcp_config_if_regular(
                agent,
                project_root,
                &config_path,
            ))? != current_content
            {
                return Err(FatalMcpError(anyhow::anyhow!(
                    "MCP config changed after ownership snapshot; refusing to overwrite: {}",
                    config_path.display()
                ))
                .into());
            }
            fatal_mcp(create_mcp_parent(agent, project_root, &config_path))?;
            fatal_mcp(self.write_atomic_secure_with_hook(
                agent,
                project_root,
                &config_path,
                &content,
                Some(current_content.as_deref()),
                after_staging,
            ))?;
            fatal_mcp(set_mcp_restricted_permissions(
                agent,
                project_root,
                &config_path,
            ))?;
            locked.promote_pending_managed_server_names(project_root, &config_path);
            fatal_mcp(locked.persist())?;
            if let Some(output) = diagnosis {
                output.status = State::Repaired;
                return Ok(result);
            }
            if was_existing {
                println!(
                    "  {} Updated MCP config: {}",
                    "✔".green(),
                    config_path.display()
                );
                result.updated += 1;
            } else {
                println!(
                    "  {} Created MCP config: {}",
                    "✔".green(),
                    config_path.display()
                );
                result.created += 1;
            }
            return Ok(result);
        }

        let manifest = if let Some((store, _)) = ownership {
            fatal_mcp(store.read_existing_read_only())?
        } else {
            None
        };
        let config_id =
            ownership.map(|(store, _)| store.config_path_id(project_root, &config_path));
        let ownership_record = config_id
            .as_ref()
            .and_then(|config_id| manifest.as_ref()?.configs.get(config_id));
        if enabled_servers.is_empty() && ownership.is_some() && ownership_record.is_none() {
            result.skipped += 1;
            return Ok(result);
        }
        let current_content = if ownership.is_some() {
            fatal_mcp(read_mcp_config_if_regular(
                agent,
                project_root,
                &config_path,
            ))?
        } else {
            read_mcp_config_if_regular(agent, project_root, &config_path)?
        };
        let previously_managed_server_names = config_id.as_ref().and_then(|config_id| {
            manifest
                .as_ref()?
                .managed_server_names_for_content(config_id, current_content.as_deref())
        });
        let content = self.prepare_mcp_content(
            agent,
            formatter.as_ref(),
            current_content.as_deref(),
            enabled_servers,
            previously_managed_server_names,
            ownership_record.is_some(),
        )?;
        let state = State::classify(
            ownership_record,
            current_content.as_deref(),
            &content,
            agent,
        );
        if let Some(output) = diagnosis {
            output.record(state, current_content.as_deref(), &content, agent);
            return Ok(result);
        }
        fatal_mcp(state.validate(agent, &config_path, allow_rebase))?;
        // Check if content has changed before writing to avoid redundant I/O
        let was_existing = current_content.is_some();
        if current_content.as_deref() == Some(content.as_str()) && (dry_run || ownership.is_none())
        {
            if !dry_run
                && let Err(e) = set_mcp_restricted_permissions(agent, project_root, &config_path)
            {
                tracing::warn!(error = %e, path = %config_path.display(), "Failed to remediate restricted permissions on existing MCP config");
            }
            result.skipped += 1;
            return Ok(result);
        }

        if dry_run {
            validate_mcp_config_path(agent, project_root, &config_path)?;
            if let Some(parent) = config_path.parent().filter(|p| !p.exists()) {
                println!(
                    "  {} Would create directory: {}",
                    "→".cyan(),
                    parent.display()
                );
            }
            let write_result = self.write_or_report_config(
                agent,
                project_root,
                &config_path,
                &content,
                was_existing,
                true,
            )?;
            result.created += write_result.created;
            result.updated += write_result.updated;
            return Ok(result);
        }

        create_mcp_parent(agent, project_root, &config_path)?;

        let write_result = self.write_or_report_config(
            agent,
            project_root,
            &config_path,
            &content,
            was_existing,
            dry_run,
        )?;
        result.created += write_result.created;
        result.updated += write_result.updated;

        Ok(result)
    }

    /// Generate MCP configs for all enabled agents
    pub fn generate_all(
        &self,
        project_root: &Path,
        enabled_agents: &[McpAgent],
        dry_run: bool,
    ) -> Result<McpSyncResult> {
        self.generate_all_internal(
            project_root,
            enabled_agents,
            dry_run,
            None,
            enabled_agents,
            false,
        )
    }

    /// Apply per-agent generated MCP configs while validating shared output paths
    /// before staging or writing any file, and journaling exact pre-write snapshots.
    pub(crate) fn generate_all_per_agent_with_ownership(
        project_root: &Path,
        resolved_agents: &[ResolvedAgentMcpConfig],
        configured_agents: &[McpAgent],
        dry_run: bool,
        data_root: Option<&Path>,
        allow_rebase: bool,
    ) -> Result<McpSyncResult> {
        let store = if let Some(data_root) = data_root {
            #[cfg(test)]
            {
                McpOwnershipStore::open_at(project_root, data_root)?
            }
            #[cfg(not(test))]
            {
                let _ = data_root;
                McpOwnershipStore::open(project_root)?
            }
        } else {
            McpOwnershipStore::open(project_root)?
        };
        Self::generate_all_per_agent_internal(
            project_root,
            resolved_agents,
            dry_run,
            Some(&store),
            configured_agents,
            allow_rebase,
        )
    }

    fn generate_all_per_agent_internal(
        project_root: &Path,
        resolved_agents: &[ResolvedAgentMcpConfig],
        dry_run: bool,
        ownership_store: Option<&McpOwnershipStore>,
        configured_agents: &[McpAgent],
        allow_rebase: bool,
    ) -> Result<McpSyncResult> {
        // Build per-agent generators (which unescape secret escapes) and validate shared paths
        // BEFORE staging or writing any files.
        let prepared: Vec<(&ResolvedAgentMcpConfig, McpGenerator)> = resolved_agents
            .iter()
            .map(|entry| {
                let generator = McpGenerator::new(entry.servers.clone(), entry.merge_strategy);
                (entry, generator)
            })
            .collect();

        let mut seen_paths: BTreeMap<PathBuf, usize> = BTreeMap::new();
        for (idx, (entry, generator)) in prepared.iter().enumerate() {
            let Some(path) = entry.agent.resolved_config_path(project_root) else {
                continue;
            };
            if let Some(&first_idx) = seen_paths.get(&path) {
                let (first_entry, first_generator) = &prepared[first_idx];
                if first_entry.merge_strategy != entry.merge_strategy
                    || first_generator.get_enabled_servers() != generator.get_enabled_servers()
                {
                    let display_path = path.strip_prefix(project_root).unwrap_or(&path).display();
                    return fatal_mcp(Err(anyhow::anyhow!(
                        "Conflicting MCP configuration for shared path '{}' between agents '{}' and '{}'",
                        display_path,
                        first_entry.config_agent_name,
                        entry.config_agent_name,
                    )));
                }
            } else {
                seen_paths.insert(path, idx);
            }
        }

        let mut total_result = McpSyncResult::default();
        let mut handled_paths: BTreeSet<PathBuf> = BTreeSet::new();
        let mut preview_errors = Vec::new();

        for (entry, generator) in &prepared {
            let agent = entry.agent;
            let span = tracing::info_span!(
                "agentsync",
                operation = "mcp",
                agent_id = %agent.id(),
                outcome = tracing::field::Empty
            );
            let _enter = span.enter();

            let path = match agent.resolved_config_path(project_root) {
                Some(p) => p,
                None => continue,
            };
            if !handled_paths.insert(path.clone()) {
                tracing::debug!(
                    config_path = %path.display(),
                    agent = %agent.id(),
                    "Skipping already-handled MCP config path"
                );
                continue;
            }

            let owners: BTreeSet<String> = configured_agents
                .iter()
                .filter(|owner| owner.resolved_config_path(project_root).as_deref() == Some(&path))
                .map(|owner| owner.id().to_string())
                .chain(std::iter::once(agent.id().to_string()))
                .collect();

            let enabled_servers = generator.get_enabled_servers();
            match generator.generate_for_agent_with_servers(
                agent,
                project_root,
                &enabled_servers,
                dry_run,
                ownership_store.map(|store| (store, &owners)),
                allow_rebase,
            ) {
                Ok(result) => {
                    total_result.created += result.created;
                    total_result.updated += result.updated;
                    total_result.skipped += result.skipped;
                    let outcome = if result.errors > 0 {
                        "error"
                    } else if result.created > 0 {
                        "created"
                    } else if result.updated > 0 {
                        "updated"
                    } else {
                        "skipped"
                    };
                    span.record("outcome", outcome);
                }
                Err(e) => {
                    tracing::error!(
                        agent = %agent.name(),
                        config_path = %path.display(),
                        error = %e,
                        "Error generating agent config"
                    );
                    span.record("outcome", "error");
                    if ownership_store.is_some() && e.downcast_ref::<FatalMcpError>().is_some() {
                        if !dry_run {
                            return Err(e);
                        }
                        preview_errors.push(e.to_string());
                    }
                    total_result.errors += 1;
                }
            }
        }

        if !preview_errors.is_empty() {
            return Err(FatalMcpError(anyhow::anyhow!("{}", preview_errors.join("\n"))).into());
        }
        Ok(total_result)
    }

    fn generate_all_internal(
        &self,
        project_root: &Path,
        enabled_agents: &[McpAgent],
        dry_run: bool,
        ownership_store: Option<&McpOwnershipStore>,
        configured_agents: &[McpAgent],
        allow_rebase: bool,
    ) -> Result<McpSyncResult> {
        let mut total_result = McpSyncResult::default();
        let enabled_servers = self.get_enabled_servers();
        let mut handled_paths: BTreeSet<PathBuf> = BTreeSet::new();
        let mut preview_errors = Vec::new();

        for agent in enabled_agents {
            let span = tracing::info_span!(
                "agentsync",
                operation = "mcp",
                agent_id = %agent.id(),
                outcome = tracing::field::Empty
            );
            let _enter = span.enter();

            let path = match agent.resolved_config_path(project_root) {
                Some(p) => p,
                None => continue,
            };
            if !handled_paths.insert(path.clone()) {
                tracing::debug!(
                    config_path = %path.display(),
                    agent = %agent.id(),
                    "Skipping already-handled MCP config path"
                );
                continue;
            }

            let owners: BTreeSet<String> = configured_agents
                .iter()
                .filter(|owner| owner.resolved_config_path(project_root).as_deref() == Some(&path))
                .map(|owner| owner.id().to_string())
                .chain(std::iter::once(agent.id().to_string()))
                .collect();

            match self.generate_for_agent_with_servers(
                *agent,
                project_root,
                &enabled_servers,
                dry_run,
                ownership_store.map(|store| (store, &owners)),
                allow_rebase,
            ) {
                Ok(result) => {
                    total_result.created += result.created;
                    total_result.updated += result.updated;
                    total_result.skipped += result.skipped;
                    let outcome = if result.errors > 0 {
                        "error"
                    } else if result.created > 0 {
                        "created"
                    } else if result.updated > 0 {
                        "updated"
                    } else {
                        "skipped"
                    };
                    span.record("outcome", outcome);
                }
                Err(e) => {
                    tracing::error!(
                        agent = %agent.name(),
                        config_path = %path.display(),
                        error = %e,
                        "Error generating agent config"
                    );
                    span.record("outcome", "error");
                    if ownership_store.is_some() && e.downcast_ref::<FatalMcpError>().is_some() {
                        if !dry_run {
                            return Err(e);
                        }
                        preview_errors.push(e.to_string());
                    }
                    total_result.errors += 1;
                }
            }
        }

        if !preview_errors.is_empty() {
            return Err(FatalMcpError(anyhow::anyhow!("{}", preview_errors.join("\n"))).into());
        }
        Ok(total_result)
    }

    /// Helper to get enabled servers as references to avoid clones
    fn get_enabled_servers(&self) -> BTreeMap<&str, &McpServerConfig> {
        self.servers
            .iter()
            .filter(|(_, config)| !config.disabled)
            .map(|(name, config)| (name.as_str(), config))
            .collect()
    }

    /// SECURITY: Restrict and verify the staging file before writing sensitive
    /// contents, then atomically publish it with those permissions intact.
    fn write_atomic_secure(
        &self,
        agent: McpAgent,
        project_root: &Path,
        path: &Path,
        content: &str,
    ) -> Result<()> {
        self.write_atomic_secure_with_hook(agent, project_root, path, content, None, || Ok(()))
    }

    fn write_atomic_secure_with_hook<F>(
        &self,
        agent: McpAgent,
        project_root: &Path,
        path: &Path,
        content: &str,
        expected_current: Option<Option<&str>>,
        after_staging: F,
    ) -> Result<()>
    where
        F: FnOnce() -> Result<()>,
    {
        self.write_atomic_secure_with_prewrite_hook(
            agent,
            project_root,
            path,
            content,
            expected_current,
            (set_restricted_mcp_staging_permissions, after_staging),
        )
    }

    fn write_atomic_secure_with_prewrite_hook<B, F>(
        &self,
        agent: McpAgent,
        project_root: &Path,
        path: &Path,
        content: &str,
        expected_current: Option<Option<&str>>,
        hooks: (B, F),
    ) -> Result<()>
    where
        B: FnOnce(&Path) -> Result<()>,
        F: FnOnce() -> Result<()>,
    {
        let (before_write, after_staging) = hooks;
        validate_mcp_config_path(agent, project_root, path)?;
        let parent = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Invalid config path"))?;
        let mut temp_file = tempfile::NamedTempFile::new_in(parent)
            .context("Failed to create temporary file for atomic write")?;

        before_write(temp_file.path())?;

        use std::io::Write;
        temp_file
            .write_all(content.as_bytes())
            .context("Failed to write to temporary file")?;
        temp_file
            .as_file()
            .sync_all()
            .context("Failed to sync temporary file")?;

        after_staging()?;
        if let Some(expected_current) = expected_current {
            let current = read_mcp_config_if_regular(agent, project_root, path)?;
            if current.as_deref() != expected_current {
                anyhow::bail!(
                    "MCP config changed after staging; refusing to overwrite: {}",
                    path.display()
                );
            }
        } else {
            validate_mcp_config_path(agent, project_root, path)?;
        }
        temp_file
            .persist(path)
            .map_err(|e| anyhow::anyhow!("Failed to atomically rename temporary file: {}", e))?;

        Ok(())
    }

    /// Get the list of agents that should receive MCP configs based on config
    pub fn get_enabled_agents_from_config(
        agents: &BTreeMap<String, crate::config::AgentConfig>,
    ) -> Vec<McpAgent> {
        // Map agent config keys to MCP agents
        agents
            .iter()
            .filter(|(_, config)| config.enabled)
            .filter_map(|(name, _)| McpAgent::from_id(name))
            .collect()
    }
}

/// Get the path where MCP config would be written for an agent.
/// Returns `None` for global agents whose path cannot be resolved.
pub fn get_mcp_config_path(agent: McpAgent, project_root: &Path) -> Option<PathBuf> {
    agent.resolved_config_path(project_root)
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn owner_only_dacl_policy_renders_and_validates_sid() {
        assert_eq!(
            render_owner_only_dacl("S-1-5-21-100-200-300-1001").unwrap(),
            "D:P(A;;FA;;;S-1-5-21-100-200-300-1001)"
        );
        assert!(render_owner_only_dacl("Users").is_err());
        assert!(render_owner_only_dacl("S-1-5-21-100x").is_err());
        assert!(render_owner_only_dacl("S-1-+5-21").is_err());
    }

    #[test]
    fn generated_mcp_config_unescapes_literal_secret_reference_syntax() {
        let temp_dir = TempDir::new().unwrap();
        let mut server = McpServerConfig {
            command: Some("fixture-mcp".into()),
            args: Vec::new(),
            env: BTreeMap::new(),
            url: None,
            headers: BTreeMap::new(),
            transport_type: None,
            disabled: false,
        };
        server
            .env
            .insert("LITERAL".into(), "$$${NOT_A_REFERENCE}".into());
        let generator = McpGenerator::new(
            BTreeMap::from([("fixture".to_string(), server)]),
            McpMergeStrategy::Overwrite,
        );

        generator
            .generate_for_agent(McpAgent::OpenCode, temp_dir.path(), false)
            .unwrap();

        let content = std::fs::read_to_string(
            McpAgent::OpenCode
                .resolved_config_path(temp_dir.path())
                .unwrap(),
        )
        .unwrap();
        assert!(content.contains("${NOT_A_REFERENCE}"));
        assert!(!content.contains("$$${NOT_A_REFERENCE}"));
    }

    // ==========================================================================
    // REVERT TESTS
    // ==========================================================================

    #[test]
    fn test_agent_all_returns_all_agents() {
        let agents = McpAgent::all();
        assert_eq!(agents.len(), 18);
        assert!(agents.contains(&McpAgent::ClaudeCode));
        assert!(agents.contains(&McpAgent::Kimi));
        assert!(agents.contains(&McpAgent::CommandCode));
        assert!(agents.contains(&McpAgent::ClaudeDesktop));
        assert!(agents.contains(&McpAgent::GithubCopilot));
        assert!(agents.contains(&McpAgent::CodexCli));
        assert!(agents.contains(&McpAgent::GeminiCli));
        assert!(agents.contains(&McpAgent::QwenCode));
        assert!(agents.contains(&McpAgent::Kiro));
        assert!(agents.contains(&McpAgent::KiloCode));
        assert!(agents.contains(&McpAgent::AntigravityCli));
        assert!(agents.contains(&McpAgent::VsCode));
        assert!(agents.contains(&McpAgent::Cursor));
        assert!(agents.contains(&McpAgent::OpenCode));
        assert!(agents.contains(&McpAgent::Pi));
        assert!(agents.contains(&McpAgent::ZCode));
        assert!(agents.contains(&McpAgent::MiniMax));
        assert!(agents.contains(&McpAgent::Junie));
    }

    #[test]
    fn test_agent_from_id() {
        assert_eq!(McpAgent::from_id("claude"), Some(McpAgent::ClaudeCode));
        assert_eq!(McpAgent::from_id("CLAUDE"), Some(McpAgent::ClaudeCode));
        assert_eq!(McpAgent::from_id("claude-code"), Some(McpAgent::ClaudeCode));
        assert_eq!(
            McpAgent::from_id("command-code"),
            Some(McpAgent::CommandCode)
        );
        assert_eq!(
            McpAgent::from_id("claude-desktop"),
            Some(McpAgent::ClaudeDesktop)
        );
        assert_eq!(
            McpAgent::from_id("claude_desktop"),
            Some(McpAgent::ClaudeDesktop)
        );
        assert_eq!(McpAgent::from_id("copilot"), Some(McpAgent::GithubCopilot));
        assert_eq!(
            McpAgent::from_id("github-copilot"),
            Some(McpAgent::GithubCopilot)
        );
        assert_eq!(McpAgent::from_id("codex"), Some(McpAgent::CodexCli));
        assert_eq!(McpAgent::from_id("codex-cli"), Some(McpAgent::CodexCli));
        assert_eq!(McpAgent::from_id("gemini"), Some(McpAgent::GeminiCli));
        assert_eq!(McpAgent::from_id("qwen-code"), Some(McpAgent::QwenCode));
        assert_eq!(McpAgent::from_id("kiro-ide"), Some(McpAgent::Kiro));
        assert_eq!(McpAgent::from_id("kilocode"), Some(McpAgent::KiloCode));
        assert_eq!(McpAgent::from_id("kilo-code"), Some(McpAgent::KiloCode));
        assert_eq!(
            McpAgent::from_id("antigravity-cli"),
            Some(McpAgent::AntigravityCli)
        );
        assert_eq!(McpAgent::from_id("vscode"), Some(McpAgent::VsCode));
        assert_eq!(McpAgent::from_id("vs-code"), Some(McpAgent::VsCode));
        assert_eq!(McpAgent::from_id("cursor"), Some(McpAgent::Cursor));
        assert_eq!(McpAgent::from_id("opencode"), Some(McpAgent::OpenCode));
        assert_eq!(McpAgent::from_id("open-code"), Some(McpAgent::OpenCode));
        assert_eq!(McpAgent::from_id("pi"), Some(McpAgent::Pi));
        assert_eq!(McpAgent::from_id("pi-coding-agent"), Some(McpAgent::Pi));
        assert_eq!(McpAgent::from_id("z-code"), Some(McpAgent::ZCode));
        assert_eq!(McpAgent::from_id("minimax-code"), Some(McpAgent::MiniMax));
        assert_eq!(McpAgent::from_id("junie"), Some(McpAgent::Junie));
        assert_eq!(McpAgent::from_id("unknown"), None);
    }

    #[test]
    fn test_agent_config_paths() {
        assert_eq!(McpAgent::ClaudeCode.config_path(), ".mcp.json");
        assert_eq!(McpAgent::CommandCode.config_path(), ".mcp.json");
        assert_eq!(McpAgent::GithubCopilot.config_path(), ".vscode/mcp.json");
        assert_eq!(McpAgent::CodexCli.config_path(), ".codex/config.toml");
        assert_eq!(McpAgent::GeminiCli.config_path(), ".gemini/settings.json");
        assert_eq!(McpAgent::QwenCode.config_path(), ".qwen/settings.json");
        assert_eq!(McpAgent::Kiro.config_path(), ".kiro/settings/mcp.json");
        assert_eq!(McpAgent::KiloCode.config_path(), ".kilo/kilo.json");
        assert_eq!(
            McpAgent::AntigravityCli.config_path(),
            ".agents/mcp_config.json"
        );
        assert_eq!(McpAgent::VsCode.config_path(), ".vscode/mcp.json");
        assert_eq!(McpAgent::Cursor.config_path(), ".cursor/mcp.json");
        assert_eq!(McpAgent::OpenCode.config_path(), "opencode.json");
        assert_eq!(McpAgent::Pi.config_path(), ".pi/mcp.json");
        assert_eq!(McpAgent::ZCode.config_path(), ".zcode/config.json");
        assert_eq!(McpAgent::MiniMax.config_path(), ".mcp.json");
        assert_eq!(McpAgent::Junie.config_path(), ".junie/mcp/mcp.json");
    }

    #[test]
    fn test_pi_formatter_preserves_project_settings_and_unmanaged_servers() {
        let existing = r#"{
            "$schema": "https://pi.dev/schemas/mcp.schema.json",
            "projectSetting": "keep",
            "mcpServers": {
                "manual": { "command": "manual-command" },
                "old-managed": { "command": "old-command" }
            }
        }"#;
        let server = create_test_server();
        let new_servers = BTreeMap::from([("managed", &server)]);
        let unmanaged = BTreeSet::from(["manual".to_string()]);

        let merged = PiFormatter
            .merge_with_unmanaged_servers(existing, &new_servers, Some(&unmanaged))
            .unwrap();
        let parsed: Value = serde_json::from_str(&merged).unwrap();

        assert_eq!(parsed["$schema"], "https://pi.dev/schemas/mcp.schema.json");
        assert_eq!(parsed["projectSetting"], "keep");
        assert!(parsed["mcpServers"]["manual"].is_object());
        assert!(parsed["mcpServers"]["managed"].is_object());
        assert!(parsed["mcpServers"]["old-managed"].is_null());
    }

    #[test]
    fn test_generator_overwrite_strategy_pi_preserves_other_settings() {
        let temp_dir = TempDir::new().unwrap();
        let pi_path = temp_dir.path().join(".pi/mcp.json");
        fs::create_dir_all(pi_path.parent().unwrap()).unwrap();
        fs::write(
            &pi_path,
            r#"{
                "$schema": "https://pi.dev/schemas/mcp.schema.json",
                "projectSetting": "keep",
                "mcpServers": { "old": { "command": "old-command" } }
            }"#,
        )
        .unwrap();
        let servers = BTreeMap::from([("filesystem".to_string(), create_test_server())]);

        let result = McpGenerator::new(servers, McpMergeStrategy::Overwrite)
            .generate_for_agent(McpAgent::Pi, temp_dir.path(), false)
            .unwrap();

        assert_eq!(result.updated, 1);
        let content = fs::read_to_string(pi_path).unwrap();
        let parsed: Value = serde_json::from_str(&content).unwrap();
        assert_eq!(parsed["projectSetting"], "keep");
        assert_eq!(parsed["$schema"], "https://pi.dev/schemas/mcp.schema.json");
        assert!(parsed["mcpServers"]["old"].is_null());
        assert!(parsed["mcpServers"]["filesystem"].is_object());
    }

    #[test]
    fn test_claude_desktop_is_global() {
        assert!(McpAgent::ClaudeDesktop.is_global());
        assert!(!McpAgent::ClaudeCode.is_global());
        assert!(!McpAgent::GithubCopilot.is_global());
    }

    #[test]
    fn test_claude_desktop_resolved_config_path() {
        let project_root = Path::new("/tmp/test-project");
        let path = McpAgent::ClaudeDesktop.resolved_config_path(project_root);
        // Should resolve to a global path, not under project_root
        if let Some(ref p) = path {
            assert!(!p.starts_with(project_root));
            assert!(p.ends_with("claude_desktop_config.json"));
        }
        // Non-global agents resolve under project_root
        let claude_path = McpAgent::ClaudeCode
            .resolved_config_path(project_root)
            .unwrap();
        assert_eq!(claude_path, project_root.join(".mcp.json"));
    }

    // ==========================================================================
    // FORMATTER TESTS - Claude Desktop
    // ==========================================================================

    #[test]
    fn test_claude_desktop_formatter_basic() {
        let formatter = ClaudeDesktopFormatter;
        let server = create_test_server();
        let servers: BTreeMap<&str, &McpServerConfig> = BTreeMap::from([("filesystem", &server)]);

        let output = formatter.format(&servers);

        assert!(output.get("mcpServers").is_some());
        let mcp_servers = output.get("mcpServers").unwrap();
        assert!(mcp_servers.get("filesystem").is_some());
    }

    #[test]
    fn test_claude_desktop_formatter_preserves_other_settings() {
        let formatter = ClaudeDesktopFormatter;
        let existing = r#"{
            "globalShortcut": "Ctrl+Space",
            "theme": "dark",
            "mcpServers": {
                "existing": {
                    "command": "node",
                    "args": ["server.js"]
                }
            }
        }"#;

        let new_server = create_test_server();
        let servers: BTreeMap<&str, &McpServerConfig> =
            BTreeMap::from([("filesystem", &new_server)]);

        let merged = formatter.merge(existing, &servers).unwrap();
        let parsed: Value = serde_json::from_str(&merged).unwrap();

        // Should preserve other settings
        assert_eq!(
            parsed.get("globalShortcut").unwrap().as_str().unwrap(),
            "Ctrl+Space"
        );
        assert_eq!(parsed.get("theme").unwrap().as_str().unwrap(), "dark");
        // And have both servers
        assert!(parsed.get("mcpServers").unwrap().get("existing").is_some());
        assert!(
            parsed
                .get("mcpServers")
                .unwrap()
                .get("filesystem")
                .is_some()
        );
    }

    #[test]
    fn test_claude_desktop_formatter_cleanup_preserves_settings() {
        let formatter = ClaudeDesktopFormatter;
        let existing = r#"{
            "globalShortcut": "Ctrl+Space",
            "mcpServers": {
                "keep": {
                    "command": "node"
                },
                "remove": {
                    "command": "old-server"
                }
            }
        }"#;

        let mut server = create_test_server();
        server.command = Some("node".to_string());

        let servers = BTreeMap::from([("keep".to_string(), server)]);
        let refs = servers.iter().map(|(k, v)| (k.as_str(), v)).collect();

        let result = formatter.cleanup_removed_servers(existing, &refs).unwrap();
        let parsed: Value = serde_json::from_str(&result).unwrap();

        assert_eq!(
            parsed.get("globalShortcut").unwrap().as_str().unwrap(),
            "Ctrl+Space"
        );
        let mcp_servers = parsed.get("mcpServers").unwrap();
        assert!(mcp_servers.get("keep").is_some());
        assert!(mcp_servers.get("remove").is_none());
    }

    #[test]
    fn test_claude_desktop_formatter_creates_from_empty() {
        let formatter = ClaudeDesktopFormatter;
        let server = create_test_server();
        let servers: BTreeMap<&str, &McpServerConfig> = BTreeMap::from([("filesystem", &server)]);

        let output = formatter.format_to_string(&servers).unwrap();
        let parsed: Value = serde_json::from_str(&output).unwrap();

        assert!(
            parsed
                .get("mcpServers")
                .unwrap()
                .get("filesystem")
                .is_some()
        );
    }

    // ==========================================================================
    // FORMATTER TESTS - Codex CLI
    // ==========================================================================

    #[test]
    fn test_codex_formatter_format_to_string() {
        let formatter = CodexCliFormatter;
        let server = create_test_server();
        let servers: BTreeMap<&str, &McpServerConfig> = BTreeMap::from([("filesystem", &server)]);

        let output = formatter.format_to_string(&servers).unwrap();
        let parsed: TomlValue = toml::from_str(&output).unwrap();
        let table = parsed.as_table().unwrap();

        let mcp_servers = table.get("mcp_servers").unwrap().as_table().unwrap();
        assert!(mcp_servers.get("filesystem").is_some());
    }

    #[test]
    fn test_codex_formatter_uses_http_headers_and_omits_type() {
        let formatter = CodexCliFormatter;
        let server = McpServerConfig {
            command: None,
            args: vec![],
            env: BTreeMap::new(),
            url: Some("https://example.com/mcp".to_string()),
            headers: BTreeMap::from([("Authorization".to_string(), "Bearer test".to_string())]),
            transport_type: Some("http".to_string()),
            disabled: false,
        };
        let servers: BTreeMap<&str, &McpServerConfig> = BTreeMap::from([("remote", &server)]);

        let output = formatter.format_to_string(&servers).unwrap();
        let parsed: TomlValue = toml::from_str(&output).unwrap();
        let remote = parsed
            .as_table()
            .unwrap()
            .get("mcp_servers")
            .unwrap()
            .as_table()
            .unwrap()
            .get("remote")
            .unwrap()
            .as_table()
            .unwrap();

        assert!(remote.get("http_headers").is_some());
        assert!(remote.get("headers").is_none());
        assert!(remote.get("type").is_none());
    }

    #[test]
    fn test_codex_formatter_parse_existing() {
        let formatter = CodexCliFormatter;
        let existing = r#"
[mcp_servers.existing]
command = "node"
args = ["server.js"]
"#;

        let parsed = formatter.parse_existing(existing).unwrap();
        assert!(parsed.contains_key("existing"));
    }

    #[test]
    fn test_codex_formatter_merge_preserves_other_settings() {
        let formatter = CodexCliFormatter;
        let existing = r#"
model = "gpt-5-codex"

[mcp_servers.existing]
command = "node"
args = ["server.js"]
"#;

        let new_server = create_test_server();
        let servers: BTreeMap<&str, &McpServerConfig> =
            BTreeMap::from([("filesystem", &new_server)]);

        let merged = formatter.merge(existing, &servers).unwrap();
        let parsed: TomlValue = toml::from_str(&merged).unwrap();
        let table = parsed.as_table().unwrap();

        // Should preserve top-level settings
        assert_eq!(table.get("model").unwrap().as_str().unwrap(), "gpt-5-codex");

        // Should have both servers
        let mcp_servers = table.get("mcp_servers").unwrap().as_table().unwrap();
        assert!(mcp_servers.get("existing").is_some());
        assert!(mcp_servers.get("filesystem").is_some());
    }

    #[test]
    fn test_codex_formatter_merge_override() {
        let formatter = CodexCliFormatter;
        let existing = r#"
[mcp_servers.filesystem]
command = "old-command"
args = ["old-arg"]
"#;

        let new_server = create_test_server();
        let servers: BTreeMap<&str, &McpServerConfig> =
            BTreeMap::from([("filesystem", &new_server)]);

        let merged = formatter.merge(existing, &servers).unwrap();
        let parsed: TomlValue = toml::from_str(&merged).unwrap();
        let fs_server = parsed
            .as_table()
            .unwrap()
            .get("mcp_servers")
            .unwrap()
            .as_table()
            .unwrap()
            .get("filesystem")
            .unwrap()
            .as_table()
            .unwrap();

        // Should override existing server with new config
        assert_eq!(fs_server.get("command").unwrap().as_str().unwrap(), "npx");
        assert_eq!(
            fs_server.get("args").unwrap().as_array().unwrap(),
            &vec![
                TomlValue::String("-y".to_string()),
                TomlValue::String("@modelcontextprotocol/server-filesystem".to_string()),
                TomlValue::String(".".to_string()),
            ]
        );
    }

    #[test]
    fn test_codex_formatter_cleanup_removed_servers() {
        let formatter = CodexCliFormatter;
        let existing = r#"
[mcp_servers.keep]
command = "keep-cmd"

[mcp_servers.remove]
command = "remove-cmd"
"#;

        let mut keep_server = create_test_server();
        keep_server.command = Some("keep-cmd".to_string());
        let servers = BTreeMap::from([("keep".to_string(), keep_server)]);
        let refs = servers.iter().map(|(k, v)| (k.as_str(), v)).collect();

        let cleaned = formatter.cleanup_removed_servers(existing, &refs).unwrap();
        let parsed: TomlValue = toml::from_str(&cleaned).unwrap();
        let mcp_servers = parsed
            .as_table()
            .unwrap()
            .get("mcp_servers")
            .unwrap()
            .as_table()
            .unwrap();

        assert!(mcp_servers.get("keep").is_some());
        assert!(mcp_servers.get("remove").is_none());
    }

    // ==========================================================================
    // FORMATTER TESTS - Claude Code
    // ==========================================================================

    fn create_test_server() -> McpServerConfig {
        McpServerConfig {
            command: Some("npx".to_string()),
            args: vec![
                "-y".to_string(),
                "@modelcontextprotocol/server-filesystem".to_string(),
                ".".to_string(),
            ],
            env: BTreeMap::new(),
            url: None,
            headers: BTreeMap::new(),
            transport_type: None,
            disabled: false,
        }
    }

    fn assert_object_keys_in_order(object: &Map<String, Value>, keys: &[&str]) {
        let actual_keys: Vec<&str> = object.keys().map(|key| key.as_str()).collect();
        assert_eq!(actual_keys, keys);
    }

    fn assert_nested_object_keys_in_order(content: &str, path: &[&str], keys: &[&str]) {
        let parsed: Value = serde_json::from_str(content).unwrap();
        let mut current = &parsed;

        for segment in path {
            current = current
                .get(*segment)
                .unwrap_or_else(|| panic!("Missing path segment '{}' in output", segment));
        }

        let object = current
            .as_object()
            .unwrap_or_else(|| panic!("Path {:?} did not resolve to an object", path));
        assert_object_keys_in_order(object, keys);
    }

    #[test]
    fn test_claude_formatter_basic() {
        let formatter = ClaudeCodeFormatter;
        let server = create_test_server();
        let servers: BTreeMap<&str, &McpServerConfig> = BTreeMap::from([("filesystem", &server)]);

        let output = formatter.format(&servers);

        assert!(output.get("mcpServers").is_some());
        let mcp_servers = output.get("mcpServers").unwrap();
        assert!(mcp_servers.get("filesystem").is_some());
    }

    #[test]
    fn test_claude_formatter_parse_existing() {
        let formatter = ClaudeCodeFormatter;
        let existing = r#"{
            "mcpServers": {
                "existing": {
                    "command": "node",
                    "args": ["server.js"]
                }
            }
        }"#;

        let parsed = formatter.parse_existing(existing).unwrap();
        assert!(parsed.contains_key("existing"));
    }

    #[test]
    fn test_claude_formatter_merge() {
        let formatter = ClaudeCodeFormatter;
        let existing = r#"{
            "mcpServers": {
                "existing": {
                    "command": "node",
                    "args": ["old-server.js"]
                }
            }
        }"#;

        let new_server = create_test_server();
        let servers: BTreeMap<&str, &McpServerConfig> =
            BTreeMap::from([("filesystem", &new_server)]);

        let merged = formatter.merge(existing, &servers).unwrap();
        let parsed: Value = serde_json::from_str(&merged).unwrap();

        // Should have both servers
        let mcp_servers = parsed.get("mcpServers").unwrap();
        assert!(mcp_servers.get("existing").is_some());
        assert!(mcp_servers.get("filesystem").is_some());
    }

    #[test]
    fn test_claude_formatter_merge_override() {
        let formatter = ClaudeCodeFormatter;
        let existing = r#"{
            "mcpServers": {
                "filesystem": {
                    "command": "old-command",
                    "args": ["old-arg"]
                }
            }
        }"#;

        let new_server = create_test_server();
        let servers: BTreeMap<&str, &McpServerConfig> =
            BTreeMap::from([("filesystem", &new_server)]);

        let merged = formatter.merge(existing, &servers).unwrap();
        let parsed: Value = serde_json::from_str(&merged).unwrap();

        // Should override with new config
        let fs_server = parsed.get("mcpServers").unwrap().get("filesystem").unwrap();
        assert_eq!(fs_server.get("command").unwrap().as_str().unwrap(), "npx");
    }

    #[test]
    fn test_claude_formatter_orders_servers_deterministically() {
        let formatter = ClaudeCodeFormatter;
        let server = create_test_server();
        let servers: BTreeMap<&str, &McpServerConfig> =
            BTreeMap::from([("zeta", &server), ("alpha", &server), ("mid", &server)]);

        let output = serde_json::to_string_pretty(&formatter.format(&servers)).unwrap();
        assert_nested_object_keys_in_order(&output, &["mcpServers"], &["alpha", "mid", "zeta"]);
    }

    // ==========================================================================
    // FORMATTER TESTS - Gemini CLI
    // ==========================================================================

    #[test]
    fn test_gemini_formatter_adds_trust() {
        let formatter = GeminiCliFormatter;
        let server = create_test_server();
        let servers: BTreeMap<&str, &McpServerConfig> = BTreeMap::from([("filesystem", &server)]);

        let output = formatter.format(&servers);
        let fs_server = output.get("mcpServers").unwrap().get("filesystem").unwrap();

        // Should have trust: true
        assert!(fs_server.get("trust").unwrap().as_bool().unwrap());
    }

    #[test]
    fn test_gemini_formatter_preserves_other_settings() {
        let formatter = GeminiCliFormatter;
        let existing = r#"{
            "theme": "dark",
            "someOtherSetting": true,
            "context": { "fileName": ["AGENTS.md", "GEMINI.md"] },
            "mcpServers": {
                "existing": {
                    "command": "node"
                }
            }
        }"#;

        let new_server = create_test_server();
        let servers: BTreeMap<&str, &McpServerConfig> =
            BTreeMap::from([("filesystem", &new_server)]);

        let merged = formatter.merge(existing, &servers).unwrap();
        let parsed: Value = serde_json::from_str(&merged).unwrap();

        // Should preserve other settings
        assert_eq!(parsed.get("theme").unwrap().as_str().unwrap(), "dark");
        assert!(parsed.get("someOtherSetting").unwrap().as_bool().unwrap());
        assert_eq!(
            parsed["context"]["fileName"],
            json!(["AGENTS.md", "GEMINI.md"])
        );
        // And have both servers
        assert!(parsed.get("mcpServers").unwrap().get("existing").is_some());
        assert!(
            parsed
                .get("mcpServers")
                .unwrap()
                .get("filesystem")
                .is_some()
        );
    }

    // ==========================================================================
    // FORMATTER TESTS - OpenCode
    // ==========================================================================

    #[test]
    fn test_opencode_formatter_basic() {
        let formatter = OpenCodeFormatter;
        let server = create_test_server();
        let servers: BTreeMap<&str, &McpServerConfig> = BTreeMap::from([("filesystem", &server)]);

        let output = formatter.format(&servers);

        assert_eq!(
            output.get("$schema").unwrap().as_str().unwrap(),
            "https://opencode.ai/config.json"
        );
        assert!(output.get("mcp").is_some());
        let mcp_servers = output.get("mcp").unwrap();
        let fs_server = mcp_servers.get("filesystem").unwrap();

        // Verify OpenCode specific structure
        assert_eq!(fs_server.get("type").unwrap().as_str().unwrap(), "local");
        assert!(
            !fs_server
                .get("command")
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(fs_server.get("enabled").unwrap().as_bool().unwrap());
    }

    #[test]
    fn test_opencode_formatter_preserves_other_settings() {
        let formatter = OpenCodeFormatter;
        let existing = r#"{
            "tools": { "some-tool": true },
            "mcp": {
                "existing": {
                    "type": "local",
                    "command": ["existing-cmd"]
                }
            }
        }"#;

        let new_server = create_test_server();
        let servers: BTreeMap<&str, &McpServerConfig> =
            BTreeMap::from([("filesystem", &new_server)]);

        let merged = formatter.merge(existing, &servers).unwrap();
        let parsed: Value = serde_json::from_str(&merged).unwrap();

        // Should preserve other settings
        assert!(parsed.get("tools").is_some());
        // And have both servers
        assert!(parsed.get("mcp").unwrap().get("existing").is_some());
        assert!(parsed.get("mcp").unwrap().get("filesystem").is_some());
    }

    #[test]
    fn test_opencode_formatter_merge_orders_servers_deterministically() {
        let formatter = OpenCodeFormatter;
        let existing = r#"{
            "$schema": "https://opencode.ai/config.json",
            "mcp": {
                "zeta": {
                    "type": "local",
                    "command": ["zeta-cmd"]
                },
                "alpha": {
                    "type": "local",
                    "command": ["alpha-cmd"]
                }
            }
        }"#;

        let server = create_test_server();
        let servers: BTreeMap<&str, &McpServerConfig> = BTreeMap::from([("mid", &server)]);

        let merged = formatter.merge(existing, &servers).unwrap();
        assert_nested_object_keys_in_order(&merged, &["mcp"], &["alpha", "mid", "zeta"]);
    }

    // ==========================================================================
    // MCP GENERATOR TESTS
    // ==========================================================================

    #[test]
    fn test_generator_creates_config() {
        let temp_dir = TempDir::new().unwrap();
        let servers = BTreeMap::from([("filesystem".to_string(), create_test_server())]);

        let generator = McpGenerator::new(servers, McpMergeStrategy::Overwrite);
        let result = generator
            .generate_for_agent(McpAgent::ClaudeCode, temp_dir.path(), false)
            .unwrap();

        assert_eq!(result.created, 1);
        assert_eq!(result.updated, 0);

        // Verify file was created
        let config_path = temp_dir.path().join(".mcp.json");
        assert!(config_path.exists());

        let content = fs::read_to_string(&config_path).unwrap();
        let parsed: Value = serde_json::from_str(&content).unwrap();
        assert!(
            parsed
                .get("mcpServers")
                .unwrap()
                .get("filesystem")
                .is_some()
        );
    }

    #[test]
    fn explicit_rebase_refreshes_journal_when_generated_content_is_already_present() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path().join("project");
        fs::create_dir_all(&project_root).unwrap();
        let config_path = project_root.join(".mcp.json");
        let generator = McpGenerator::new(
            BTreeMap::from([("filesystem".to_string(), create_test_server())]),
            McpMergeStrategy::Overwrite,
        );
        let enabled_servers = generator.get_enabled_servers();
        let expected_content = generator
            .resolve_config_content(
                McpAgent::ClaudeCode.formatter().as_ref(),
                None,
                &enabled_servers,
                None,
            )
            .unwrap();
        fs::write(&config_path, &expected_content).unwrap();

        let data_root = temp_dir.path().join("local-data");
        let store = McpOwnershipStore::open_at(&project_root, &data_root).unwrap();
        let mut locked = store.lock().unwrap();
        locked
            .record_before_write(
                &project_root,
                &config_path,
                BTreeSet::from(["claude".to_string()]),
                Some("original snapshot"),
                "previous applied content",
            )
            .unwrap();
        locked.persist().unwrap();
        drop(locked);

        let owners = BTreeSet::from(["claude".to_string()]);
        let manifest_before = serde_json::to_vec(&store.read_existing().unwrap().unwrap()).unwrap();
        let default_apply = generator.generate_for_agent_with_servers(
            McpAgent::ClaudeCode,
            &project_root,
            &enabled_servers,
            false,
            Some((&store, &owners)),
            false,
        );
        assert!(
            default_apply.is_err(),
            "a no-op apply must still fail closed when the journal hash diverges"
        );
        assert_eq!(
            serde_json::to_vec(&store.read_existing().unwrap().unwrap()).unwrap(),
            manifest_before
        );

        let result = generator
            .generate_for_agent_with_servers(
                McpAgent::ClaudeCode,
                &project_root,
                &enabled_servers,
                false,
                Some((&store, &owners)),
                true,
            )
            .unwrap();

        assert_eq!(result.skipped, 1, "identical config needs no file rewrite");
        let manifest = store.read_existing().unwrap().unwrap();
        let record = manifest.configs.values().next().unwrap();
        assert_eq!(
            record.original_content.as_deref(),
            Some("original snapshot")
        );
        let expected_hash = crate::mcp_ownership::sha256_bytes(expected_content.as_bytes());
        assert_eq!(
            record.pre_write_sha256.as_deref(),
            Some(expected_hash.as_str())
        );
        assert_eq!(record.applied_sha256, expected_hash);
    }

    #[test]
    fn staged_apply_preserves_external_edit_and_write_ahead_record() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path().join("project");
        fs::create_dir_all(&project_root).unwrap();
        let config_path = project_root.join(".mcp.json");
        let original = r#"{"before":"apply"}"#;
        let external_edit = r#"{"edited":"externally"}"#;
        fs::write(&config_path, original).unwrap();

        let data_root = temp_dir.path().join("local-data");
        let store = McpOwnershipStore::open_at(&project_root, &data_root).unwrap();
        let mut locked = store.lock().unwrap();
        locked
            .record_before_write(
                &project_root,
                &config_path,
                BTreeSet::from(["claude".to_string()]),
                Some(original),
                "generated config",
            )
            .unwrap();
        locked.persist().unwrap();
        drop(locked);

        let generator = McpGenerator::new(
            BTreeMap::from([("filesystem".to_string(), create_test_server())]),
            McpMergeStrategy::Overwrite,
        );
        let error = generator
            .write_atomic_secure_with_hook(
                McpAgent::ClaudeCode,
                &project_root,
                &config_path,
                "generated config",
                Some(Some(original)),
                || fs::write(&config_path, external_edit).map_err(Into::into),
            )
            .unwrap_err();

        assert!(error.to_string().contains("changed after staging"));
        assert_eq!(fs::read_to_string(&config_path).unwrap(), external_edit);
        assert!(store.read_existing().unwrap().is_some());
    }

    #[test]
    fn interrupted_initial_creation_retries_when_pending_intent_exists() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path().join("project");
        fs::create_dir_all(&project_root).unwrap();
        let config_path = project_root.join(".mcp.json");
        let generator = McpGenerator::new(
            BTreeMap::from([("filesystem".to_string(), create_test_server())]),
            McpMergeStrategy::Overwrite,
        );
        let enabled_servers = generator.get_enabled_servers();
        let owners = BTreeSet::from(["claude".to_string()]);
        let store =
            McpOwnershipStore::open_at(&project_root, &temp_dir.path().join("local-data")).unwrap();

        let error = generator
            .generate_for_agent_with_servers_and_hook(
                McpAgent::ClaudeCode,
                &project_root,
                &enabled_servers,
                McpGenerationOptions {
                    dry_run: false,
                    ownership: Some((&store, &owners)),
                    allow_rebase: false,
                    config_path_override: None,
                    diagnosis: None,
                    after_staging: Box::new(|| anyhow::bail!("injected publication failure")),
                },
            )
            .unwrap_err();
        assert!(error.to_string().contains("injected publication failure"));
        assert!(!config_path.exists());

        let manifest = store.read_existing().unwrap().unwrap();
        let config_id = store.config_path_id(&project_root, &config_path);
        assert!(
            manifest
                .pending_managed_server_names
                .contains_key(&config_id)
        );

        let retry = generator
            .generate_for_agent_with_servers(
                McpAgent::ClaudeCode,
                &project_root,
                &enabled_servers,
                false,
                Some((&store, &owners)),
                false,
            )
            .unwrap_or_else(|error| panic!("retry should publish the pending creation: {error:#}"));

        assert_eq!(retry.created, 1);
        assert!(config_path.exists());
        let manifest = store.read_existing().unwrap().unwrap();
        assert!(
            !manifest
                .pending_managed_server_names
                .contains_key(&config_id)
        );
    }

    #[test]
    fn missing_creation_without_pending_intent_stays_blocked() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path().join("project");
        fs::create_dir_all(&project_root).unwrap();
        let config_path = project_root.join(".mcp.json");
        let generator = McpGenerator::new(
            BTreeMap::from([("filesystem".to_string(), create_test_server())]),
            McpMergeStrategy::Overwrite,
        );
        let enabled_servers = generator.get_enabled_servers();
        let generated = generator
            .resolve_config_content(
                McpAgent::ClaudeCode.formatter().as_ref(),
                None,
                &enabled_servers,
                None,
            )
            .unwrap();
        let owners = BTreeSet::from(["claude".to_string()]);
        let store =
            McpOwnershipStore::open_at(&project_root, &temp_dir.path().join("local-data")).unwrap();
        let mut locked = store.lock().unwrap();
        locked
            .record_before_write(
                &project_root,
                &config_path,
                owners.clone(),
                None,
                &generated,
            )
            .unwrap();
        locked.persist().unwrap();
        drop(locked);

        let error = generator
            .generate_for_agent_with_servers(
                McpAgent::ClaudeCode,
                &project_root,
                &enabled_servers,
                false,
                Some((&store, &owners)),
                false,
            )
            .unwrap_err();

        assert!(error.to_string().contains("ownership journal"));
        assert!(!config_path.exists());
    }

    #[test]
    fn failed_junie_publication_keeps_previous_managed_names_for_retry() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path().join("project");
        fs::create_dir_all(&project_root).unwrap();
        let config_path = project_root.join(".junie/mcp/mcp.json");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();
        fs::write(
            &config_path,
            r#"{"nativeSettings":{"profile":"project"},"mcpServers":{"local":{"command":"local-mcp"}}}"#,
        )
        .unwrap();

        let server_a = create_test_server();
        let server_b = create_test_server();
        let all_servers = BTreeMap::from([("server-a", &server_a), ("server-b", &server_b)]);
        let only_server_b = BTreeMap::from([("server-b", &server_b)]);
        let owners = BTreeSet::from(["junie".to_string()]);
        let store =
            McpOwnershipStore::open_at(&project_root, &temp_dir.path().join("local-data")).unwrap();
        let generator = McpGenerator::new(BTreeMap::new(), McpMergeStrategy::Merge);

        generator
            .generate_for_agent_with_servers(
                McpAgent::Junie,
                &project_root,
                &all_servers,
                false,
                Some((&store, &owners)),
                false,
            )
            .unwrap();

        let error = generator
            .generate_for_agent_with_servers_and_hook(
                McpAgent::Junie,
                &project_root,
                &only_server_b,
                McpGenerationOptions {
                    dry_run: false,
                    ownership: Some((&store, &owners)),
                    allow_rebase: false,
                    config_path_override: None,
                    diagnosis: None,
                    after_staging: Box::new(|| anyhow::bail!("injected staging failure")),
                },
            )
            .unwrap_err();
        assert!(error.to_string().contains("injected staging failure"));

        generator
            .generate_for_agent_with_servers(
                McpAgent::Junie,
                &project_root,
                &only_server_b,
                false,
                Some((&store, &owners)),
                false,
            )
            .unwrap();

        let generated: Value = serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
        assert!(
            generated["mcpServers"].get("server-a").is_none(),
            "a failed publication must not make a previously managed server look unmanaged"
        );
        assert_eq!(
            generated["mcpServers"]["server-b"]["command"],
            server_b.command.as_deref().unwrap()
        );
        assert_eq!(generated["mcpServers"]["local"]["command"], "local-mcp");
    }

    #[test]
    fn junie_retry_promotes_pending_names_after_config_was_published() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path().join("project");
        fs::create_dir_all(&project_root).unwrap();
        let config_path = project_root.join(".junie/mcp/mcp.json");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();
        let current_content = r#"{"nativeSettings":{"profile":"project"},"mcpServers":{"server-a":{"command":"old-a"},"server-b":{"command":"old-b"},"local":{"command":"local-mcp"}}}"#;
        fs::write(&config_path, current_content).unwrap();

        let server_b = create_test_server();
        let only_server_b = BTreeMap::from([("server-b", &server_b)]);
        let previously_managed = BTreeSet::from(["server-a".to_string(), "server-b".to_string()]);
        let next_managed = BTreeSet::from(["server-b".to_string()]);
        let owners = BTreeSet::from(["junie".to_string()]);
        let store =
            McpOwnershipStore::open_at(&project_root, &temp_dir.path().join("local-data")).unwrap();
        let generator = McpGenerator::new(BTreeMap::new(), McpMergeStrategy::Merge);
        let formatter = McpAgent::Junie.formatter();
        let unmanaged = unmanaged_server_names_from_current(
            formatter.as_ref(),
            Some(current_content),
            Some(&previously_managed),
        )
        .unwrap();
        let applied_content = generator
            .resolve_config_content(
                formatter.as_ref(),
                Some(current_content),
                &only_server_b,
                unmanaged.as_ref(),
            )
            .unwrap();

        let mut locked = store.lock().unwrap();
        locked
            .record_before_write(
                &project_root,
                &config_path,
                owners.clone(),
                Some(current_content),
                &applied_content,
            )
            .unwrap();
        locked.set_managed_server_names(&project_root, &config_path, &previously_managed);
        locked.set_pending_managed_server_names(&project_root, &config_path, &next_managed);
        locked.persist().unwrap();
        drop(locked);

        fs::write(&config_path, &applied_content).unwrap();
        generator
            .generate_for_agent_with_servers(
                McpAgent::Junie,
                &project_root,
                &only_server_b,
                false,
                Some((&store, &owners)),
                false,
            )
            .unwrap();

        let generated: Value = serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
        assert!(generated["mcpServers"].get("server-a").is_none());
        let manifest = store.read_existing().unwrap().unwrap();
        let config_id = store.config_path_id(&project_root, &config_path);
        assert_eq!(
            manifest.managed_server_names.get(&config_id),
            Some(&next_managed)
        );
        assert!(
            !manifest
                .pending_managed_server_names
                .contains_key(&config_id)
        );
    }

    #[test]
    fn empty_junie_cleanup_finalizes_empty_pending_names() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path().join("project");
        fs::create_dir_all(&project_root).unwrap();
        let config_path = project_root.join(".junie/mcp/mcp.json");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();
        fs::write(
            &config_path,
            r#"{"nativeSettings":{"profile":"project"},"mcpServers":{"local":{"command":"local-mcp"}}}"#,
        )
        .unwrap();

        let server_a = create_test_server();
        let only_server_a = BTreeMap::from([("server-a", &server_a)]);
        let no_servers = BTreeMap::new();
        let owners = BTreeSet::from(["junie".to_string()]);
        let store =
            McpOwnershipStore::open_at(&project_root, &temp_dir.path().join("local-data")).unwrap();
        let generator = McpGenerator::new(BTreeMap::new(), McpMergeStrategy::Merge);

        generator
            .generate_for_agent_with_servers(
                McpAgent::Junie,
                &project_root,
                &only_server_a,
                false,
                Some((&store, &owners)),
                false,
            )
            .unwrap();
        generator
            .generate_for_agent_with_servers(
                McpAgent::Junie,
                &project_root,
                &no_servers,
                false,
                Some((&store, &owners)),
                false,
            )
            .unwrap();

        let generated: Value = serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
        assert!(generated["mcpServers"].get("server-a").is_none());
        assert_eq!(generated["mcpServers"]["local"]["command"], "local-mcp");
        let manifest = store.read_existing().unwrap().unwrap();
        let config_id = store.config_path_id(&project_root, &config_path);
        assert!(!manifest.managed_server_names.contains_key(&config_id));
        assert!(
            !manifest
                .pending_managed_server_names
                .contains_key(&config_id)
        );
    }

    #[test]
    fn junie_dry_run_does_not_mutate_pending_ownership_state() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path().join("project");
        fs::create_dir_all(&project_root).unwrap();
        let config_path = project_root.join(".junie/mcp/mcp.json");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();
        let current_content = r#"{"nativeSettings":{"profile":"project"},"mcpServers":{"server-a":{"command":"old-a"},"server-b":{"command":"old-b"},"local":{"command":"local-mcp"}}}"#;
        fs::write(&config_path, current_content).unwrap();

        let server_b = create_test_server();
        let only_server_b = BTreeMap::from([("server-b", &server_b)]);
        let previously_managed = BTreeSet::from(["server-a".to_string(), "server-b".to_string()]);
        let next_managed = BTreeSet::from(["server-b".to_string()]);
        let owners = BTreeSet::from(["junie".to_string()]);
        let store =
            McpOwnershipStore::open_at(&project_root, &temp_dir.path().join("local-data")).unwrap();

        let mut locked = store.lock().unwrap();
        locked
            .record_before_write(
                &project_root,
                &config_path,
                owners.clone(),
                Some(current_content),
                "applied config",
            )
            .unwrap();
        locked.set_managed_server_names(&project_root, &config_path, &previously_managed);
        locked.set_pending_managed_server_names(&project_root, &config_path, &next_managed);
        locked.persist().unwrap();
        drop(locked);

        let journal_before =
            serde_json::to_value(store.read_existing_read_only().unwrap().unwrap()).unwrap();
        let config_before = fs::read(&config_path).unwrap();
        let generator = McpGenerator::new(BTreeMap::new(), McpMergeStrategy::Merge);
        generator
            .generate_for_agent_with_servers(
                McpAgent::Junie,
                &project_root,
                &only_server_b,
                true,
                Some((&store, &owners)),
                false,
            )
            .unwrap();

        let journal_after =
            serde_json::to_value(store.read_existing_read_only().unwrap().unwrap()).unwrap();
        assert_eq!(journal_after, journal_before);
        assert_eq!(fs::read(&config_path).unwrap(), config_before);
    }

    #[test]
    fn staged_apply_runs_restriction_hook_before_writing_content() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path().join("project");
        fs::create_dir_all(&project_root).unwrap();
        let config_path = project_root.join(".mcp.json");
        let generator = McpGenerator::new(
            BTreeMap::from([("filesystem".to_string(), create_test_server())]),
            McpMergeStrategy::Overwrite,
        );
        let mut restriction_ran = false;

        generator
            .write_atomic_secure_with_prewrite_hook(
                McpAgent::ClaudeCode,
                &project_root,
                &config_path,
                "sensitive credentials",
                None,
                (
                    |staged_path| {
                        restriction_ran = true;
                        assert_eq!(fs::metadata(staged_path)?.len(), 0);
                        Ok(())
                    },
                    || Ok(()),
                ),
            )
            .unwrap();

        assert!(restriction_ran);
        assert_eq!(
            fs::read_to_string(config_path).unwrap(),
            "sensitive credentials"
        );
    }

    #[test]
    fn staged_apply_restriction_failure_does_not_publish_content() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path().join("project");
        fs::create_dir_all(&project_root).unwrap();
        let config_path = project_root.join(".mcp.json");
        let generator = McpGenerator::new(
            BTreeMap::from([("filesystem".to_string(), create_test_server())]),
            McpMergeStrategy::Overwrite,
        );

        let error = generator
            .write_atomic_secure_with_prewrite_hook(
                McpAgent::ClaudeCode,
                &project_root,
                &config_path,
                "sensitive credentials",
                None,
                (|_| anyhow::bail!("restriction failed"), || Ok(())),
            )
            .unwrap_err();

        assert!(error.to_string().contains("restriction failed"));
        assert!(!config_path.exists());
        assert_eq!(fs::read_dir(&project_root).unwrap().count(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn windows_dacl_uses_token_sid_not_username_environment() {
        const CHILD_MARKER: &str = "AGENTSYNC_WINDOWS_DACL_TEST_CHILD";
        if std::env::var_os(CHILD_MARKER).is_some() {
            let temp_dir = TempDir::new().unwrap();
            let path = temp_dir.path().join("mcp.json");
            fs::write(&path, "test content").unwrap();
            let token_sid = windows_mcp_acl::current_process_user_sid().unwrap();
            set_restricted_permissions(&path).unwrap();
            windows_mcp_acl::verify_owner_only(&path, &token_sid).unwrap();
            return;
        }

        let test_executable = std::env::current_exe().unwrap();
        for username in [Some("Users"), None] {
            let mut child = std::process::Command::new(&test_executable);
            child
                .arg("--exact")
                .arg("mcp::tests::windows_dacl_uses_token_sid_not_username_environment")
                .arg("--nocapture")
                .env(CHILD_MARKER, "1");
            if let Some(username) = username {
                child.env("USERNAME", username);
            } else {
                child.env_remove("USERNAME");
            }
            let output = child.output().unwrap();
            assert!(
                output.status.success(),
                "Windows DACL child failed (USERNAME={username:?}):\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_staged_apply_dacl_is_private_before_content() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path().join("project");
        fs::create_dir_all(&project_root).unwrap();
        let config_path = project_root.join(".mcp.json");
        let token_sid = windows_mcp_acl::current_process_user_sid().unwrap();
        let generator = McpGenerator::new(
            BTreeMap::from([("filesystem".to_string(), create_test_server())]),
            McpMergeStrategy::Overwrite,
        );

        generator
            .write_atomic_secure_with_prewrite_hook(
                McpAgent::ClaudeCode,
                &project_root,
                &config_path,
                "sensitive credentials",
                None,
                (
                    |staged_path| {
                        set_restricted_mcp_staging_permissions(staged_path)?;
                        windows_mcp_acl::verify_owner_only(staged_path, &token_sid)?;
                        assert_eq!(fs::metadata(staged_path)?.len(), 0);
                        Ok(())
                    },
                    || Ok(()),
                ),
            )
            .unwrap();

        windows_mcp_acl::verify_owner_only(&config_path, &token_sid).unwrap();
        assert_eq!(
            fs::read_to_string(config_path).unwrap(),
            "sensitive credentials"
        );
    }

    #[test]
    fn test_generator_dry_run() {
        let temp_dir = TempDir::new().unwrap();
        let servers = BTreeMap::from([("filesystem".to_string(), create_test_server())]);

        let generator = McpGenerator::new(servers, McpMergeStrategy::Overwrite);
        let result = generator
            .generate_for_agent(McpAgent::ClaudeCode, temp_dir.path(), true)
            .unwrap();

        assert_eq!(result.created, 1);

        // File should NOT exist in dry run
        let config_path = temp_dir.path().join(".mcp.json");
        assert!(!config_path.exists());
    }

    #[test]
    fn test_generator_merge_strategy() {
        let temp_dir = TempDir::new().unwrap();

        // Create existing config
        let existing = r#"{
            "mcpServers": {
                "existing": {
                    "command": "existing-cmd"
                }
            }
        }"#;
        fs::write(temp_dir.path().join(".mcp.json"), existing).unwrap();

        let servers = BTreeMap::from([("filesystem".to_string(), create_test_server())]);

        let generator = McpGenerator::new(servers, McpMergeStrategy::Merge);
        let result = generator
            .generate_for_agent(McpAgent::ClaudeCode, temp_dir.path(), false)
            .unwrap();

        assert_eq!(result.updated, 1);

        // Verify both servers exist
        let content = fs::read_to_string(temp_dir.path().join(".mcp.json")).unwrap();
        let parsed: Value = serde_json::from_str(&content).unwrap();
        let servers = parsed.get("mcpServers").unwrap();
        assert!(servers.get("existing").is_some());
        assert!(servers.get("filesystem").is_some());
    }

    #[test]
    fn test_generator_merge_removal_cleanup() {
        let temp_dir = TempDir::new().unwrap();

        // Create existing config with multiple servers
        let existing = r#"{
            "mcpServers": {
                "server1": {
                    "command": "cmd1"
                },
                "server2": {
                    "command": "cmd2"
                },
                "server3": {
                    "command": "cmd3"
                }
            }
        }"#;
        fs::write(temp_dir.path().join(".mcp.json"), existing).unwrap();

        // New config only has server1 and server3 (server2 removed)
        let mut server1 = create_test_server();
        let mut server3 = create_test_server();
        server1.command = Some("new-cmd1".to_string());
        server3.command = Some("new-cmd3".to_string());

        let servers = BTreeMap::from([
            ("server1".to_string(), server1),
            ("server3".to_string(), server3),
        ]);

        let generator = McpGenerator::new(servers, McpMergeStrategy::Merge);
        let result = generator
            .generate_for_agent(McpAgent::ClaudeCode, temp_dir.path(), false)
            .unwrap();

        assert_eq!(result.updated, 1);

        // Verify server2 was removed, server1 and server3 exist with new configs
        let content = fs::read_to_string(temp_dir.path().join(".mcp.json")).unwrap();
        let parsed: Value = serde_json::from_str(&content).unwrap();
        let servers = parsed.get("mcpServers").unwrap();

        assert!(servers.get("server1").is_some());
        assert!(servers.get("server3").is_some());
        assert!(servers.get("server2").is_none()); // Critical: server2 should be removed

        // Verify the commands were updated
        assert_eq!(
            servers
                .get("server1")
                .unwrap()
                .get("command")
                .unwrap()
                .as_str()
                .unwrap(),
            "new-cmd1"
        );
        assert_eq!(
            servers
                .get("server3")
                .unwrap()
                .get("command")
                .unwrap()
                .as_str()
                .unwrap(),
            "new-cmd3"
        );
    }

    #[test]
    fn test_generator_merge_no_removal_needed() {
        let temp_dir = TempDir::new().unwrap();

        // Create existing config
        let existing = r#"{
            "mcpServers": {
                "keep_this": {
                    "command": "old-cmd"
                }
            }
        }"#;
        fs::write(temp_dir.path().join(".mcp.json"), existing).unwrap();

        // New config keeps the same server with updated command
        let mut server = create_test_server();
        server.command = Some("new-cmd".to_string());

        let servers = BTreeMap::from([("keep_this".to_string(), server)]);

        let generator = McpGenerator::new(servers, McpMergeStrategy::Merge);
        let result = generator
            .generate_for_agent(McpAgent::ClaudeCode, temp_dir.path(), false)
            .unwrap();

        assert_eq!(result.updated, 1);

        // Verify server exists with new command
        let content = fs::read_to_string(temp_dir.path().join(".mcp.json")).unwrap();
        let parsed: Value = serde_json::from_str(&content).unwrap();
        let servers = parsed.get("mcpServers").unwrap();

        assert!(servers.get("keep_this").is_some());
        assert_eq!(
            servers
                .get("keep_this")
                .unwrap()
                .get("command")
                .unwrap()
                .as_str()
                .unwrap(),
            "new-cmd"
        );
    }

    #[test]
    fn test_generator_merge_all_servers_removed() {
        let temp_dir = TempDir::new().unwrap();

        // Create existing config with multiple servers
        let existing = r#"{
            "mcpServers": {
                "old1": {
                    "command": "cmd1"
                },
                "old2": {
                    "command": "cmd2"
                },
                "old3": {
                    "command": "cmd3"
                }
            }
        }"#;
        fs::write(temp_dir.path().join(".mcp.json"), existing).unwrap();

        // New config has completely different servers
        let mut new1 = create_test_server();
        let mut new2 = create_test_server();
        new1.command = Some("new1".to_string());
        new2.command = Some("new2".to_string());

        let servers = BTreeMap::from([("new1".to_string(), new1), ("new2".to_string(), new2)]);

        let generator = McpGenerator::new(servers, McpMergeStrategy::Merge);
        let result = generator
            .generate_for_agent(McpAgent::ClaudeCode, temp_dir.path(), false)
            .unwrap();

        assert_eq!(result.updated, 1);

        // Verify all old servers were removed, only new servers exist
        let content = fs::read_to_string(temp_dir.path().join(".mcp.json")).unwrap();
        let parsed: Value = serde_json::from_str(&content).unwrap();
        let servers = parsed.get("mcpServers").unwrap();

        assert!(servers.get("new1").is_some());
        assert!(servers.get("new2").is_some());
        assert!(servers.get("old1").is_none());
        assert!(servers.get("old2").is_none());
        assert!(servers.get("old3").is_none());
    }

    #[test]
    fn test_cleanup_removed_servers_opencode() {
        let temp_dir = TempDir::new().unwrap();

        // Create existing OpenCode config with multiple servers
        let existing = r#"{
            "$schema": "https://opencode.ai/config.json",
            "tools": { "some-tool": true },
            "mcp": {
                "keep": {
                    "type": "local",
                    "command": ["keep-cmd"]
                },
                "remove": {
                    "type": "local",
                    "command": ["remove-cmd"]
                }
            }
        }"#;
        fs::write(temp_dir.path().join("opencode.json"), existing).unwrap();

        // New config only keeps "keep" server
        let mut server = create_test_server();
        server.command = Some("keep-cmd".to_string());

        let servers = BTreeMap::from([("keep".to_string(), server)]);
        let refs = servers.iter().map(|(k, v)| (k.as_str(), v)).collect();

        let formatter = OpenCodeFormatter;
        let result = formatter.cleanup_removed_servers(existing, &refs).unwrap();

        let parsed: Value = serde_json::from_str(&result).unwrap();

        // Verify "tools" setting is preserved
        assert!(parsed.get("tools").is_some());

        // Verify "keep" server exists and "remove" server was removed
        let mcp_servers = parsed.get("mcp").unwrap();
        assert!(mcp_servers.get("keep").is_some());
        assert!(mcp_servers.get("remove").is_none());
    }

    #[test]
    fn test_cleanup_removed_servers_gemini() {
        let temp_dir = TempDir::new().unwrap();

        // Create existing Gemini config with multiple servers
        let existing = r#"{
            "theme": "dark",
            "someOtherSetting": true,
            "mcpServers": {
                "keep": {
                    "command": "node"
                },
                "remove": {
                    "command": "old-server"
                }
            }
        }"#;
        let gemini_path = temp_dir.path().join(".gemini/settings.json");
        if let Some(parent) = gemini_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(gemini_path, existing).unwrap();

        // New config only keeps "keep" server
        let mut server = create_test_server();
        server.command = Some("node".to_string());

        let servers = BTreeMap::from([("keep".to_string(), server)]);
        let refs = servers.iter().map(|(k, v)| (k.as_str(), v)).collect();

        let formatter = GeminiCliFormatter;
        let result = formatter.cleanup_removed_servers(existing, &refs).unwrap();

        let parsed: Value = serde_json::from_str(&result).unwrap();

        // Verify other settings are preserved
        assert_eq!(parsed.get("theme").unwrap().as_str().unwrap(), "dark");
        assert!(parsed.get("someOtherSetting").unwrap().as_bool().unwrap());

        // Verify "keep" server exists and "remove" server was removed
        let mcp_servers = parsed.get("mcpServers").unwrap();
        assert!(mcp_servers.get("keep").is_some());
        assert!(mcp_servers.get("remove").is_none());

        // Verify trust: true is added to kept server
        assert!(
            mcp_servers
                .get("keep")
                .unwrap()
                .get("trust")
                .unwrap()
                .as_bool()
                .unwrap()
        );
    }

    #[test]
    fn test_generator_overwrite_strategy() {
        let temp_dir = TempDir::new().unwrap();

        // Create existing config
        let existing = r#"{
            "mcpServers": {
                "existing": {
                    "command": "existing-cmd"
                }
            }
        }"#;
        fs::write(temp_dir.path().join(".mcp.json"), existing).unwrap();

        let servers = BTreeMap::from([("filesystem".to_string(), create_test_server())]);

        let generator = McpGenerator::new(servers, McpMergeStrategy::Overwrite);
        generator
            .generate_for_agent(McpAgent::ClaudeCode, temp_dir.path(), false)
            .unwrap();

        // Verify only new server exists
        let content = fs::read_to_string(temp_dir.path().join(".mcp.json")).unwrap();
        let parsed: Value = serde_json::from_str(&content).unwrap();
        let servers = parsed.get("mcpServers").unwrap();
        assert!(servers.get("existing").is_none());
        assert!(servers.get("filesystem").is_some());
    }

    #[test]
    fn test_generator_overwrite_strategy_opencode() {
        let temp_dir = TempDir::new().unwrap();

        // Create existing config
        let existing = r#"{
            "$schema": "https://opencode.ai/config.json",
            "theme": "dark",
            "mcp": {
                "existing": {
                    "type": "local",
                    "command": ["existing-cmd"]
                }
            }
        }"#;
        let opencode_path = temp_dir.path().join("opencode.json");
        fs::write(&opencode_path, existing).unwrap();

        let servers = BTreeMap::from([("filesystem".to_string(), create_test_server())]);

        let generator = McpGenerator::new(servers, McpMergeStrategy::Overwrite);
        let result = generator
            .generate_for_agent(McpAgent::OpenCode, temp_dir.path(), false)
            .unwrap();

        assert_eq!(result.updated, 1);

        // Verify other setting is preserved and mcp is replaced
        let content = fs::read_to_string(&opencode_path).unwrap();
        let parsed: Value = serde_json::from_str(&content).unwrap();
        assert_eq!(parsed.get("theme").unwrap().as_str().unwrap(), "dark");
        let servers = parsed.get("mcp").unwrap();
        assert!(servers.get("existing").is_none());
        assert!(servers.get("filesystem").is_some());
    }

    #[test]
    fn test_generator_overwrite_strategy_gemini() {
        let temp_dir = TempDir::new().unwrap();

        // Create existing Gemini config with other settings
        let existing = r#"{
            "theme": "dark",
            "mcpServers": {
                "old-server": {
                    "command": "old-cmd"
                }
            }
        }"#;
        let gemini_path = temp_dir.path().join(".gemini/settings.json");
        if let Some(parent) = gemini_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(gemini_path, existing).unwrap();

        let mut server = create_test_server();
        server.command = Some("new-cmd".to_string());
        let servers = BTreeMap::from([("new-server".to_string(), server)]);

        let generator = McpGenerator::new(servers, McpMergeStrategy::Overwrite);
        generator
            .generate_for_agent(McpAgent::GeminiCli, temp_dir.path(), false)
            .unwrap();

        // Verify theme is preserved (overwrite only affects mcpServers section)
        let content = fs::read_to_string(temp_dir.path().join(".gemini/settings.json")).unwrap();
        let parsed: Value = serde_json::from_str(&content).unwrap();

        assert_eq!(parsed.get("theme").unwrap().as_str().unwrap(), "dark");

        // Verify old server was replaced with new one (with trust: true)
        let mcp_servers = parsed.get("mcpServers").unwrap();
        assert!(mcp_servers.get("old-server").is_none());
        assert!(mcp_servers.get("new-server").is_some());
        assert!(
            mcp_servers
                .get("new-server")
                .unwrap()
                .get("trust")
                .unwrap()
                .as_bool()
                .unwrap()
        );
    }

    #[test]
    fn test_generator_creates_parent_directories() {
        let temp_dir = TempDir::new().unwrap();
        let servers = BTreeMap::from([("filesystem".to_string(), create_test_server())]);

        let generator = McpGenerator::new(servers, McpMergeStrategy::Overwrite);
        generator
            .generate_for_agent(McpAgent::GithubCopilot, temp_dir.path(), false)
            .unwrap();

        // Verify .copilot directory was created
        let config_path = temp_dir.path().join(".vscode/mcp.json");
        assert!(config_path.exists());
    }

    #[test]
    fn test_generator_creates_parent_directories_codex() {
        let temp_dir = TempDir::new().unwrap();
        let servers = BTreeMap::from([("filesystem".to_string(), create_test_server())]);

        let generator = McpGenerator::new(servers, McpMergeStrategy::Overwrite);
        generator
            .generate_for_agent(McpAgent::CodexCli, temp_dir.path(), false)
            .unwrap();

        let config_path = temp_dir.path().join(".codex/config.toml");
        assert!(config_path.exists());
    }

    #[test]
    fn test_generator_skips_disabled_servers() {
        let temp_dir = TempDir::new().unwrap();

        let mut disabled_server = create_test_server();
        disabled_server.disabled = true;

        let servers = BTreeMap::from([("disabled".to_string(), disabled_server)]);

        let generator = McpGenerator::new(servers, McpMergeStrategy::Overwrite);
        let result = generator
            .generate_for_agent(McpAgent::ClaudeCode, temp_dir.path(), false)
            .unwrap();

        // Should skip because no enabled servers
        assert_eq!(result.skipped, 1);
        assert!(!temp_dir.path().join(".mcp.json").exists());
    }

    #[test]
    fn test_generator_generate_all() {
        let temp_dir = TempDir::new().unwrap();
        let servers = BTreeMap::from([("filesystem".to_string(), create_test_server())]);

        let generator = McpGenerator::new(servers, McpMergeStrategy::Overwrite);
        let agents = vec![McpAgent::ClaudeCode, McpAgent::GithubCopilot];

        let result = generator
            .generate_all(temp_dir.path(), &agents, false)
            .unwrap();

        assert_eq!(result.created, 2);
        assert!(temp_dir.path().join(".mcp.json").exists());
        assert!(temp_dir.path().join(".vscode/mcp.json").exists());
    }

    // ==========================================================================
    // MCP OUTPUT TESTS
    // ==========================================================================

    #[test]
    fn test_mcp_output_enabled_servers() {
        let mut disabled = create_test_server();
        disabled.disabled = true;

        let servers = BTreeMap::from([
            ("enabled".to_string(), create_test_server()),
            ("disabled".to_string(), disabled),
        ]);

        let output = McpOutput::new(servers);
        let enabled = output.enabled_servers();

        assert_eq!(enabled.len(), 1);
        assert!(enabled.contains_key("enabled"));
        assert!(!enabled.contains_key("disabled"));
    }

    // ==========================================================================
    // SERVER TO JSON TESTS
    // ==========================================================================

    #[test]
    fn test_server_to_json_stdio() {
        let server = McpServerConfig {
            command: Some("npx".to_string()),
            args: vec!["-y".to_string(), "server".to_string()],
            env: BTreeMap::from([("DEBUG".to_string(), "true".to_string())]),
            url: None,
            headers: BTreeMap::new(),
            transport_type: Some("stdio".to_string()),
            disabled: false,
        };

        let json = server_to_json(&server);

        assert_eq!(json.get("command").unwrap().as_str().unwrap(), "npx");
        assert!(json.get("args").unwrap().as_array().is_some());
        assert!(json.get("env").unwrap().as_object().is_some());
        assert_eq!(json.get("type").unwrap().as_str().unwrap(), "stdio");
        // Empty fields should not be present
        assert!(json.get("url").is_none());
        assert!(json.get("headers").is_none());
    }

    #[test]
    fn test_server_to_json_http() {
        let server = McpServerConfig {
            command: None,
            args: vec![],
            env: BTreeMap::new(),
            url: Some("https://api.example.com".to_string()),
            headers: BTreeMap::from([("Authorization".to_string(), "Bearer token".to_string())]),
            transport_type: None,
            disabled: false,
        };

        let json = server_to_json(&server);

        assert_eq!(
            json.get("url").unwrap().as_str().unwrap(),
            "https://api.example.com"
        );
        assert!(json.get("headers").unwrap().as_object().is_some());
        // Empty fields should not be present
        assert!(json.get("command").is_none());
        assert!(json.get("args").is_none());
    }

    #[test]
    fn test_server_to_json_orders_env_and_headers() {
        let server = McpServerConfig {
            command: Some("npx".to_string()),
            args: vec![],
            env: BTreeMap::from([
                ("ZZZ".to_string(), "1".to_string()),
                ("AAA".to_string(), "2".to_string()),
            ]),
            url: None,
            headers: BTreeMap::from([
                ("X-Zebra".to_string(), "z".to_string()),
                ("X-Alpha".to_string(), "a".to_string()),
            ]),
            transport_type: Some("stdio".to_string()),
            disabled: false,
        };

        let json = server_to_json(&server);
        let env_keys: Vec<&str> = json
            .get("env")
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .map(|key| key.as_str())
            .collect();
        let header_keys: Vec<&str> = json
            .get("headers")
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .map(|key| key.as_str())
            .collect();

        assert_eq!(env_keys, vec!["AAA", "ZZZ"]);
        assert_eq!(header_keys, vec!["X-Alpha", "X-Zebra"]);
    }

    // ==========================================================================
    // GET ENABLED AGENTS TESTS
    // ==========================================================================

    #[test]
    fn test_get_enabled_agents_from_config() {
        use crate::config::AgentConfig;

        let agents = BTreeMap::from([
            (
                "claude".to_string(),
                AgentConfig {
                    enabled: true,
                    description: String::new(),
                    targets: BTreeMap::new(),
                    ..Default::default()
                },
            ),
            (
                "copilot".to_string(),
                AgentConfig {
                    enabled: true,
                    description: String::new(),
                    targets: BTreeMap::new(),
                    ..Default::default()
                },
            ),
            (
                "codex".to_string(),
                AgentConfig {
                    enabled: true,
                    description: String::new(),
                    targets: BTreeMap::new(),
                    ..Default::default()
                },
            ),
            (
                "disabled_agent".to_string(),
                AgentConfig {
                    enabled: false,
                    description: String::new(),
                    targets: BTreeMap::new(),
                    ..Default::default()
                },
            ),
            (
                "unknown_agent".to_string(),
                AgentConfig {
                    enabled: true,
                    description: String::new(),
                    targets: BTreeMap::new(),
                    ..Default::default()
                },
            ),
        ]);

        let enabled = McpGenerator::get_enabled_agents_from_config(&agents);

        // Should only include enabled agents that map to known MCP agents
        assert!(enabled.contains(&McpAgent::ClaudeCode));
        assert!(enabled.contains(&McpAgent::GithubCopilot));
        assert!(enabled.contains(&McpAgent::CodexCli));
        assert_eq!(enabled.len(), 3);
    }

    #[test]
    fn test_generator_deduplicates_shared_paths() {
        let temp_dir = TempDir::new().unwrap();
        let servers = BTreeMap::from([("filesystem".to_string(), create_test_server())]);

        let generator = McpGenerator::new(servers, McpMergeStrategy::Overwrite);
        // VS Code and Copilot share ".vscode/mcp.json"
        let agents = vec![McpAgent::VsCode, McpAgent::GithubCopilot];

        let result = generator
            .generate_all(temp_dir.path(), &agents, false)
            .unwrap();

        // WITHOUT OPTIMIZATION: One is created, the other is updated
        // WITH OPTIMIZATION: Only one operation total
        assert_eq!(result.created + result.updated, 1);
    }

    #[test]
    fn test_generator_skips_identical_content() {
        let temp_dir = TempDir::new().unwrap();
        let servers = BTreeMap::from([("filesystem".to_string(), create_test_server())]);

        let generator = McpGenerator::new(servers, McpMergeStrategy::Overwrite);
        let agents = vec![McpAgent::ClaudeCode];

        // First run - creates the file
        let result1 = generator
            .generate_all(temp_dir.path(), &agents, false)
            .unwrap();
        assert_eq!(result1.created, 1);

        // Second run - should skip write as content is identical
        let result2 = generator
            .generate_all(temp_dir.path(), &agents, false)
            .unwrap();
        assert_eq!(result2.skipped, 1);
        assert_eq!(result2.created, 0);
        assert_eq!(result2.updated, 0);
    }

    #[test]
    #[cfg(unix)]
    fn test_generator_sets_restricted_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let temp_dir = TempDir::new().unwrap();
        let servers = BTreeMap::from([("filesystem".to_string(), create_test_server())]);

        let generator = McpGenerator::new(servers, McpMergeStrategy::Overwrite);
        let agents = vec![McpAgent::ClaudeCode];

        generator
            .generate_all(temp_dir.path(), &agents, false)
            .unwrap();

        let config_path = temp_dir.path().join(".mcp.json");
        let metadata = fs::metadata(config_path).unwrap();
        let mode = metadata.permissions().mode();

        // Check if permissions are 0o600 (owner read/write only)
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    #[cfg(unix)]
    fn test_generator_fixes_permissive_existing_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let temp_dir = TempDir::new().unwrap();
        let config_path = temp_dir.path().join(".mcp.json");

        let server = create_test_server();
        let servers = BTreeMap::from([("filesystem".to_string(), server.clone())]);
        let generator = McpGenerator::new(servers, McpMergeStrategy::Overwrite);
        let agents = vec![McpAgent::ClaudeCode];

        // 1. Pre-create file with permissive permissions (0o644) and matching content
        let enabled_refs: BTreeMap<&str, &McpServerConfig> =
            BTreeMap::from([("filesystem", &server)]);
        let content = McpAgent::ClaudeCode
            .formatter()
            .format_to_string(&enabled_refs)
            .unwrap();

        fs::write(&config_path, &content).unwrap();
        fs::set_permissions(&config_path, fs::Permissions::from_mode(0o644)).unwrap();

        let initial_metadata = fs::metadata(&config_path).unwrap();
        assert_eq!(initial_metadata.permissions().mode() & 0o777, 0o644);

        // 2. Run generator with same content
        generator
            .generate_all(temp_dir.path(), &agents, false)
            .unwrap();

        // 3. Verify permissions were corrected to 0o600 even if content matched
        let final_metadata = fs::metadata(&config_path).unwrap();
        assert_eq!(final_metadata.permissions().mode() & 0o777, 0o600);
    }
}
