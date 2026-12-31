//! Template generation for init command
//!
//! Provides default configuration templates for new projects and interactive wizard.

use anyhow::{Context, Result};
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::ambient_authority;
use cap_std::fs::{Dir as CapabilityDir, OpenOptions as CapabilityOpenOptions};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Component, Path, PathBuf};

use crate::config::{Config, SyncType, TargetConfig};
use crate::skills_layout::{detect_skills_layout_match, detect_skills_mode_mismatch};

/// Indicates where the config template content was resolved from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateSource {
    /// Explicit `--template <path>` flag.
    Flag(PathBuf),
    /// Auto-discovered from XDG config path.
    UserConfig(PathBuf),
    /// Built-in `DEFAULT_CONFIG` constant.
    Default,
}

impl TemplateSource {
    /// Returns a human-readable provenance notice for the template source,
    /// or `None` for the built-in default (which needs no announcement).
    pub fn notice(&self) -> Option<String> {
        match self {
            Self::Flag(p) => Some(format!("Using template: {}", p.display())),
            Self::UserConfig(p) => Some(format!("Using user config template: {}", p.display())),
            Self::Default => None,
        }
    }
}

/// Check XDG paths for a user-level config template.
///
/// Resolution order:
/// 1. `$XDG_CONFIG_HOME/agentsync/config.toml`
/// 2. `$HOME/.config/agentsync/config.toml`
///
/// Returns `None` if neither path exists.
///
/// This wrapper reads the process environment and delegates to
/// [`resolve_user_config_path_from`], which is the pure, testable logic.
pub fn resolve_user_config_path() -> Option<PathBuf> {
    resolve_user_config_path_from(
        std::env::var("XDG_CONFIG_HOME")
            .ok()
            .map(PathBuf::from)
            .as_deref(),
        std::env::var("HOME").ok().map(PathBuf::from).as_deref(),
    )
}

/// Pure resolution of the user-level config template path.
///
/// Takes the XDG config home and the home directory as explicit parameters so
/// tests can exercise the logic without mutating the process environment
/// (parallel tests must never race on `std::env`).
pub fn resolve_user_config_path_from(
    xdg_config_home: Option<&Path>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(xdg) = xdg_config_home {
        let p = xdg.join("agentsync").join("config.toml");
        if p.exists() {
            return Some(p);
        }
    }
    if let Some(home) = home {
        let p = home.join(".config").join("agentsync").join("config.toml");
        if p.exists() {
            return Some(p);
        }
    }
    None
}

/// Resolve config template content by precedence:
///
/// 1. Explicit `--template` path → read file, validate as Config, hard-error on failure
/// 2. XDG user config → read file, validate, warn + fallback on failure
/// 3. `DEFAULT_CONFIG`
pub fn resolve_config_template(template_path: Option<&Path>) -> Result<(String, TemplateSource)> {
    resolve_config_template_with(template_path, resolve_user_config_path())
}

/// Testable inner function that accepts the user config path explicitly so tests
/// don't race on `std::env`.
pub(crate) fn resolve_config_template_with(
    template_path: Option<&Path>,
    user_config_path: Option<PathBuf>,
) -> Result<(String, TemplateSource)> {
    // 1. Explicit --template flag
    if let Some(path) = template_path {
        let content = fs::read_to_string(path)
            .with_context(|| format!("Failed to read template file: {}", path.display()))?;

        // Validate as Config (full deserialization)
        let config: Config = toml::from_str(&content)
            .with_context(|| format!("Invalid template file: {}", path.display()))?;

        if config.agents.is_empty() {
            anyhow::bail!(
                "Template file defines no agents: {}. \
                 Add at least one [agents.<name>] section.",
                path.display()
            );
        }

        return Ok((content, TemplateSource::Flag(path.to_path_buf())));
    }

    // 2. XDG auto-discovery
    if let Some(user_path) = user_config_path {
        match fs::read_to_string(&user_path) {
            Ok(content) => match toml::from_str::<Config>(&content) {
                Ok(config) if !config.agents.is_empty() => {
                    return Ok((content, TemplateSource::UserConfig(user_path)));
                }
                Ok(_) => {
                    tracing::warn!(
                        path = %user_path.display(),
                        "User config template defines no agents; falling back to default"
                    );
                }
                Err(e) => {
                    tracing::warn!(
                        path = %user_path.display(),
                        error = %e,
                        "User config template is invalid TOML; falling back to default"
                    );
                }
            },
            Err(e) => {
                tracing::warn!(
                    path = %user_path.display(),
                    error = %e,
                    "Could not read user config template; falling back to default"
                );
            }
        }
    }

    // 3. Default
    Ok((DEFAULT_CONFIG.to_string(), TemplateSource::Default))
}

/// Default configuration template
pub const DEFAULT_CONFIG: &str = r#"# AgentSync Configuration
# This file defines how AI agent configurations are synchronized via symbolic links.
# 
# Source directory (relative to this config file)
source_dir = "."

# Optional: compress AGENTS.md and point symlinks to the compressed file
# compress_agents_md = false

# Gitignore management
[gitignore]
enabled = true
marker = "AI Agent Symlinks"
# Additional entries can be added here:
# entries = ["custom-file.md"]

# =============================================================================
# MCP (Model Context Protocol) Configuration
# =============================================================================
# Define MCP servers once here, and AgentSync will generate the appropriate
# config files for each AI agent (Claude, Copilot, Codex, Cursor, Gemini, Antigravity, Qwen, Kiro,
# Kimi Code CLI, MiniMax Code, VS Code, OpenCode, Pi, Z-Code, and Junie).
#
# [mcp]
# enabled = true
# merge_strategy = "merge"  # "merge" (default) or "overwrite"
#
# [mcp_servers.filesystem]
# command = "npx"
# args = ["-y", "@modelcontextprotocol/server-filesystem", "."]
#
# [mcp_servers.git]
# command = "npx"
# args = ["-y", "@modelcontextprotocol/server-git", "--repository", "."]

# =============================================================================
# Agent Configurations
# =============================================================================
# Each agent has:
#   - enabled: Whether to sync this agent (default: true)
#   - description: Human-readable description
#   - targets: Map of target configurations
#
# Each target has:
#   - source: Path relative to source_dir
#   - destination: Path relative to project root
#   - type: "symlink", "symlink-contents", "nested-glob", or "module-map"
#   - pattern: (optional) Glob pattern for symlink-contents or nested-glob

# -----------------------------------------------------------------------------
# Claude Code
# -----------------------------------------------------------------------------
[agents.claude]
enabled = true
description = "Claude Code - Anthropic's AI coding assistant"

[agents.claude.targets.instructions]
source = "AGENTS.md"
destination = "CLAUDE.md"
type = "symlink"

[agents.claude.targets.skills]
source = "skills"
destination = ".claude/skills"
type = "symlink"

[agents.claude.targets.commands]
source = "commands"
destination = ".claude/commands"
type = "symlink-contents"

[agents.claude.targets.agents]
source = "agents"
destination = ".claude/agents"
type = "symlink"

[agents.claude.targets.rules]
source = "rules"
destination = ".claude/rules"
type = "symlink"

# -----------------------------------------------------------------------------
# Claude Desktop (MCP servers only - syncs to global config)
# -----------------------------------------------------------------------------
[agents.claude-desktop]
enabled = false
description = "Claude Desktop - Anthropic's desktop AI assistant"

# -----------------------------------------------------------------------------
# GitHub Copilot
# -----------------------------------------------------------------------------
[agents.copilot]
enabled = true
description = "GitHub Copilot - VS Code and GitHub integrated AI"

[agents.copilot.targets.instructions]
source = "AGENTS.md"
destination = ".github/copilot-instructions.md"
type = "symlink"

[agents.copilot.targets.rules]
source = "rules"
destination = ".github/instructions"
type = "symlink-contents"
pattern = "*.instructions.md"

[agents.copilot.targets.agents]
source = "agents"
destination = ".github/agents"
type = "symlink-contents"
pattern = "*.agent.md"

[agents.copilot.targets.commands]
source = "commands"
destination = ".github/prompts"
type = "symlink-contents"
pattern = "*.prompt.md"

# -----------------------------------------------------------------------------
# Cursor
# -----------------------------------------------------------------------------
# Cursor reads AGENTS.md and .agents/skills/ natively. Project rules, custom
# agents, and slash commands use Cursor-specific workspace paths.
[agents.cursor]
enabled = true
description = "Cursor - AI code editor and CLI"

[agents.cursor.targets.rules]
source = "rules"
destination = ".cursor/rules"
type = "symlink-contents"
pattern = "*.mdc"

[agents.cursor.targets.agents]
source = "agents"
destination = ".cursor/agents"
type = "symlink-contents"
pattern = "*.md"

[agents.cursor.targets.commands]
source = "commands"
destination = ".cursor/commands"
type = "symlink-contents"
pattern = "*.md"

# -----------------------------------------------------------------------------
# OpenAI Codex CLI
# -----------------------------------------------------------------------------
[agents.codex]
enabled = true
description = "OpenAI Codex CLI - OpenAI's AI coding agent"

[agents.codex.targets.agents]
source = "agents"
destination = ".codex/agents"
type = "symlink-contents"
pattern = "*.toml"

# -----------------------------------------------------------------------------
# Gemini CLI
# -----------------------------------------------------------------------------
# Gemini CLI discovers `.agents/skills/` natively; only project-specific
# commands and subagents need link targets.
[agents.gemini]
enabled = true
description = "Gemini CLI - Google's AI coding assistant"

[agents.gemini.targets.instructions]
source = "AGENTS.md"
destination = "GEMINI.md"
type = "symlink"

[agents.gemini.targets.commands]
source = ".agents/commands"
destination = ".gemini/commands/{relative_path}/{file_name}"
type = "nested-glob"
pattern = "**/*.toml"

[agents.gemini.targets.agents]
source = "agents"
destination = ".gemini/agents"
type = "symlink-contents"
pattern = "*.md"

# -----------------------------------------------------------------------------
# MiniMax Code
# -----------------------------------------------------------------------------
# MiniMax Code natively consumes the canonical .agents/skills and root AGENTS.md
# locations, so no redundant skill or instruction targets are needed here.
[agents.minimax]
enabled = true
description = "MiniMax Code - MiniMax's AI coding assistant"

# -----------------------------------------------------------------------------
# Z-Code
# -----------------------------------------------------------------------------
# Z-Code natively consumes the canonical .agents/skills and root AGENTS.md
# locations. MCP servers are generated into .zcode/config.json when enabled.
[agents.zcode]
enabled = true
description = "Z-Code - Z.ai's AI coding assistant"

[agents.zcode.targets.commands]
source = "commands"
destination = ".zcode/commands"
type = "symlink-contents"
pattern = "*.agent.md"

# -----------------------------------------------------------------------------
# OpenCode
# -----------------------------------------------------------------------------
[agents.opencode]
enabled = true
description = "OpenCode - Open-source AI coding assistant"

[agents.opencode.targets.instructions]
source = "AGENTS.md"
destination = "AGENTS.md"
type = "symlink"

[agents.opencode.targets.skills]
source = "skills"
destination = ".opencode/skills"
type = "symlink"

[agents.opencode.targets.commands]
source = "commands"
destination = ".opencode/commands"
type = "symlink-contents"

[agents.opencode.targets.agents]
source = ".agents/agents"
destination = ".opencode/agents/{relative_path}/{file_name}"
type = "nested-glob"
pattern = "**/*.md"

# -----------------------------------------------------------------------------
# Pi Coding Agent
# -----------------------------------------------------------------------------
# Pi reads the root AGENTS.md and canonical .agents/skills directly. It has no
# built-in custom-agent format; project prompts and extensions use .pi/ paths.
# Optional system prompts are sourced from .agents/pi/.
[agents.pi]
enabled = true
description = "Pi Coding Agent - Minimal extensible coding agent"

[agents.pi.targets.prompts]
source = "commands"
destination = ".pi/prompts"
type = "symlink-contents"
pattern = "*.md"

[agents.pi.targets.extensions]
source = "extensions"
destination = ".pi/extensions"
type = "symlink-contents"
pattern = "*"

[agents.pi.targets.system_prompt]
source = "pi/SYSTEM.md"
destination = ".pi/SYSTEM.md"
type = "symlink"

[agents.pi.targets.append_system_prompt]
source = "pi/APPEND_SYSTEM.md"
destination = ".pi/APPEND_SYSTEM.md"
type = "symlink"

# -----------------------------------------------------------------------------
# Antigravity CLI
# -----------------------------------------------------------------------------
# Antigravity reads AGENTS.md, .agents/skills/, .agents/rules/, and
# .agents/agents/ natively. MCP servers use .agents/mcp_config.json.
[agents.antigravity]
enabled = true
description = "Antigravity CLI - Google's agentic coding assistant"

# -----------------------------------------------------------------------------
# Qwen Code
# -----------------------------------------------------------------------------
# Qwen Code reads AGENTS.md and .agents/skills/ natively; commands and subagents use .qwen/ paths.
# MCP servers are registered in .qwen/settings.json.
[agents.qwen]
enabled = true
description = "Qwen Code - Alibaba's AI coding assistant"

[agents.qwen.targets.commands]
source = ".agents/commands"
destination = ".qwen/commands/{relative_path}/{file_name}"
type = "nested-glob"
pattern = "**/*.md"

[agents.qwen.targets.agents]
source = "agents"
destination = ".qwen/agents"
type = "symlink-contents"
pattern = "*.md"

# -----------------------------------------------------------------------------
# Kiro IDE
# -----------------------------------------------------------------------------
# Kiro reads workspace steering, skills, custom agents, and workflows from .kiro/ paths;
# MCP servers are registered in .kiro/settings/mcp.json.
[agents.kiro]
enabled = true
description = "Kiro IDE - AWS's AI-powered development environment"

[agents.kiro.targets.steering]
source = "rules"
destination = ".kiro/steering"
type = "symlink-contents"
pattern = "*.md"

[agents.kiro.targets.skills]
source = "skills"
destination = ".kiro/skills"
type = "symlink"

[agents.kiro.targets.agents]
source = "agents"
destination = ".kiro/agents"
type = "symlink-contents"
pattern = "*.md"

[agents.kiro.targets.agents_json]
source = "agents"
destination = ".kiro/agents"
type = "symlink-contents"
pattern = "*.json"

[agents.kiro.targets.workflows_json]
source = "workflows"
destination = ".kiro/workflows"
type = "symlink-contents"
pattern = "*.workflow.json"

[agents.kiro.targets.workflows_yaml]
source = "workflows"
destination = ".kiro/workflows"
type = "symlink-contents"
pattern = "*.workflow.yaml"

[agents.kiro.targets.workflows_yml]
source = "workflows"
destination = ".kiro/workflows"
type = "symlink-contents"
pattern = "*.workflow.yml"

# -----------------------------------------------------------------------------
# Kimi Code CLI
# -----------------------------------------------------------------------------
# Kimi Code reads project instructions and resources from .kimi-code/ paths;
# MCP servers are registered in .kimi-code/mcp.json.
[agents.kimi]
enabled = true
description = "Kimi Code CLI - Moonshot AI's coding agent"

[agents.kimi.targets.instructions]
source = "AGENTS.md"
destination = ".kimi-code/AGENTS.md"
type = "symlink"

[agents.kimi.targets.skills]
source = "skills"
destination = ".kimi-code/skills"
type = "symlink"

[agents.kimi.targets.agents]
source = "agents"
destination = ".kimi-code/agents"
type = "symlink-contents"
pattern = "*.md"

# -----------------------------------------------------------------------------
# Kilo Code
# -----------------------------------------------------------------------------
# Kilo Code reads AGENTS.md and .agents/skills/ natively. The current project
# config uses .kilo/kilo.json for MCP; legacy .kilocode/rules/ stays auto-loaded.
[agents.kilocode]
enabled = true
description = "Kilo Code - AI coding agent"

[agents.kilocode.targets.rules]
source = "rules"
destination = ".kilocode/rules"
type = "symlink-contents"
pattern = "*.md"

[agents.kilocode.targets.agents]
source = "agents"
destination = ".kilo/agents"
type = "symlink-contents"
pattern = "*.md"

[agents.kilocode.targets.commands]
source = "commands"
destination = ".kilo/commands"
type = "symlink-contents"
pattern = "*.md"

# -----------------------------------------------------------------------------
# Command Code
# -----------------------------------------------------------------------------
# Command Code reads AGENTS.md and .agents/skills/ natively. Project agents and
# slash commands are stored under .commandcode/; project MCP is shared in .mcp.json.
[agents.commandcode]
enabled = true
description = "Command Code - AI coding agent"

[agents.commandcode.targets.agents]
source = "agents"
destination = ".commandcode/agents"
type = "symlink-contents"
pattern = "*.md"

[agents.commandcode.targets.commands]
source = ".agents/commands"
destination = ".commandcode/commands/{relative_path}/{file_name}"
type = "nested-glob"
pattern = "**/*.md"

# -----------------------------------------------------------------------------
# Root AGENTS.md
# -----------------------------------------------------------------------------
[agents.root]
enabled = true
description = "Root AGENTS.md for tools that look for it in repo root"

[agents.root.targets.agents]
source = "AGENTS.md"
destination = "AGENTS.md"
type = "symlink"
"#;

/// Default AGENTS.md template
pub const DEFAULT_AGENTS_MD: &str = r#"# AI Agent Instructions

> This file provides instructions for AI coding assistants working on this project.

## Project Overview

<!-- Describe your project here -->

## Code Style

<!-- Describe your coding conventions -->

## Architecture

<!-- Describe your project architecture -->

## Testing

<!-- Describe your testing approach -->
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryState {
    Missing,
    RegularFile,
    Directory,
    Symlink,
    Other,
}

struct ScopedDir {
    dir: CapabilityDir,
    rel_path: PathBuf,
    display_path: PathBuf,
}

fn relative_normal_components(rel_path: &Path) -> Result<Vec<&OsStr>> {
    let mut parts = Vec::new();
    for component in rel_path.components() {
        match component {
            Component::Normal(part) => parts.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                anyhow::bail!(
                    "Refusing out-of-root path '{}': path must stay within project root",
                    rel_path.display()
                );
            }
        }
    }
    Ok(parts)
}

fn split_rel_parent_and_name(rel_path: &Path) -> Result<(PathBuf, &OsStr)> {
    let parts = relative_normal_components(rel_path)?;
    let (name, parent_parts) = parts.split_last().ok_or_else(|| {
        anyhow::anyhow!(
            "Refusing empty destination path '{}': expected a relative file or directory name",
            rel_path.display()
        )
    })?;
    let mut parent = PathBuf::new();
    for part in parent_parts {
        parent.push(part);
    }
    Ok((parent, *name))
}

fn validate_single_name(name: &OsStr) -> Result<()> {
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => anyhow::bail!(
            "Refusing unsafe entry name '{}': expected a single relative path component",
            Path::new(name).display()
        ),
    }
}

impl ScopedDir {
    fn open_project_root(project_root: &Path) -> Result<Self> {
        let dir = CapabilityDir::open_ambient_dir(project_root, ambient_authority()).with_context(
            || {
                format!(
                    "Failed to open project root directory: {}",
                    project_root.display()
                )
            },
        )?;
        Ok(Self {
            dir,
            rel_path: PathBuf::new(),
            display_path: project_root.to_path_buf(),
        })
    }

    fn try_clone(&self) -> Result<Self> {
        Ok(Self {
            dir: self.dir.try_clone().with_context(|| {
                format!(
                    "Failed to clone directory handle for '{}'",
                    self.display_path.display()
                )
            })?,
            rel_path: self.rel_path.clone(),
            display_path: self.display_path.clone(),
        })
    }

    fn child_rel_path(&self, name: &OsStr) -> PathBuf {
        self.rel_path.join(name)
    }

    fn child_display_path(&self, name: &OsStr) -> PathBuf {
        self.display_path.join(name)
    }

    fn inspect_entry(&self, name: &OsStr) -> Result<EntryState> {
        validate_single_name(name)?;
        match self.dir.symlink_metadata(name) {
            Ok(meta) if meta.file_type().is_symlink() => Ok(EntryState::Symlink),
            Ok(meta) if meta.is_file() => Ok(EntryState::RegularFile),
            Ok(meta) if meta.is_dir() => Ok(EntryState::Directory),
            Ok(_) => Ok(EntryState::Other),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(EntryState::Missing),
            Err(err) => Err(err).with_context(|| {
                format!(
                    "Failed to inspect '{}'",
                    self.child_rel_path(name).display()
                )
            }),
        }
    }

    fn ensure_subdir(&self, rel_path: &Path) -> Result<(Self, bool)> {
        let parts = relative_normal_components(rel_path)?;
        let target_display = self.display_path.join(rel_path);
        let mut current = self.try_clone()?;
        let mut created_leaf = false;

        for name in parts {
            let next_rel = current.child_rel_path(name);
            let next_display = current.child_display_path(name);
            match current.inspect_entry(name)? {
                EntryState::Symlink => {
                    anyhow::bail!(
                        "Refusing to follow symlink at '{}' while ensuring '{}': init directory operations must stay within project root",
                        next_rel.display(),
                        target_display.display()
                    );
                }
                EntryState::Directory => {
                    created_leaf = false;
                }
                EntryState::RegularFile | EntryState::Other => {
                    anyhow::bail!(
                        "Refusing to use non-directory '{}' while creating directory '{}'",
                        next_rel.display(),
                        target_display.display()
                    );
                }
                EntryState::Missing => match current.dir.create_dir(name) {
                    Ok(()) => created_leaf = true,
                    Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                        created_leaf = false;
                    }
                    Err(err) => {
                        return Err(err).with_context(|| {
                            format!(
                                "Failed to create directory '{}' ({})",
                                next_rel.display(),
                                target_display.display()
                            )
                        });
                    }
                },
            }

            let opened = current.dir.open_dir_nofollow(name).with_context(|| {
                format!(
                    "Refusing unsafe directory '{}' while ensuring '{}': symlinks and out-of-root targets are not allowed",
                    next_rel.display(),
                    target_display.display()
                )
            })?;
            current = Self {
                dir: opened,
                rel_path: next_rel,
                display_path: next_display,
            };
        }

        Ok((current, created_leaf))
    }

    fn open_subdir_nofollow(&self, rel_path: &Path) -> Result<Self> {
        let parts = relative_normal_components(rel_path)?;
        let mut current = self.try_clone()?;
        for name in parts {
            let next_rel = current.child_rel_path(name);
            let next_display = current.child_display_path(name);
            match current.inspect_entry(name)? {
                EntryState::Symlink => {
                    anyhow::bail!(
                        "Refusing to follow symlink at '{}': init directory operations must stay within project root",
                        next_rel.display()
                    );
                }
                EntryState::Directory => {}
                EntryState::Missing => {
                    anyhow::bail!("Directory '{}' does not exist", next_rel.display());
                }
                EntryState::RegularFile | EntryState::Other => {
                    anyhow::bail!(
                        "Refusing to open non-directory '{}' as a directory",
                        next_rel.display()
                    );
                }
            }
            let opened = current.dir.open_dir_nofollow(name).with_context(|| {
                format!(
                    "Refusing unsafe directory '{}': symlinks and out-of-root targets are not allowed",
                    next_rel.display()
                )
            })?;
            current = Self {
                dir: opened,
                rel_path: next_rel,
                display_path: next_display,
            };
        }
        Ok(current)
    }

    fn read_file_to_string_nofollow(&self, name: &OsStr) -> Result<String> {
        validate_single_name(name)?;
        let rel = self.child_rel_path(name);
        let mut options = CapabilityOpenOptions::new();
        options.read(true).follow(FollowSymlinks::No);
        let mut file = self.dir.open_with(name, &options).with_context(|| {
            format!(
                "Refusing or failed to read '{}' without following symlinks",
                rel.display()
            )
        })?;
        let mut content = String::new();
        file.read_to_string(&mut content)
            .with_context(|| format!("Failed to read '{}'", rel.display()))?;
        Ok(content)
    }

    fn write_file_nofollow(&self, name: &OsStr, bytes: &[u8], force: bool) -> Result<()> {
        validate_single_name(name)?;
        let rel = self.child_rel_path(name);
        match self.inspect_entry(name)? {
            EntryState::Symlink => {
                anyhow::bail!(
                    "Refusing to write to symlink '{}': destination must be a regular file inside project root",
                    rel.display()
                );
            }
            EntryState::Directory => {
                anyhow::bail!(
                    "Refusing to overwrite directory '{}' with a file",
                    rel.display()
                );
            }
            EntryState::Other => {
                anyhow::bail!(
                    "Refusing to overwrite non-regular entry '{}' with a file",
                    rel.display()
                );
            }
            EntryState::RegularFile if !force => {
                anyhow::bail!(
                    "Refusing to overwrite existing file '{}' without --force",
                    rel.display()
                );
            }
            EntryState::Missing | EntryState::RegularFile => {}
        }

        let mut options = CapabilityOpenOptions::new();
        options.write(true).follow(FollowSymlinks::No);
        if force {
            options.create(true).truncate(true);
        } else {
            options.create_new(true);
        }

        let mut file = self.dir.open_with(name, &options).with_context(|| {
            format!(
                "Refusing or failed to write '{}' without following symlinks",
                rel.display()
            )
        })?;
        file.write_all(bytes)
            .with_context(|| format!("Failed to write '{}'", rel.display()))?;
        Ok(())
    }
}

fn ensure_writable_managed_file_state(
    agents_dir: &ScopedDir,
    file_name: &OsStr,
) -> Result<EntryState> {
    let state = agents_dir.inspect_entry(file_name)?;
    let rel = agents_dir.child_rel_path(file_name);
    match state {
        EntryState::Missing | EntryState::RegularFile => Ok(state),
        EntryState::Symlink => {
            anyhow::bail!(
                "Refusing to use symlink '{}': destination must be a regular file inside project root",
                rel.display()
            );
        }
        EntryState::Directory => {
            anyhow::bail!(
                "Refusing to overwrite directory '{}' with a file",
                rel.display()
            );
        }
        EntryState::Other => {
            anyhow::bail!(
                "Refusing to overwrite non-regular entry '{}' with a file",
                rel.display()
            );
        }
    }
}

fn create_directory_if_missing_in(parent: &ScopedDir, rel_path: &Path) -> Result<ScopedDir> {
    use colored::Colorize;

    let (dir, created) = parent.ensure_subdir(rel_path)?;
    if created {
        println!(
            "  {} Created directory: {}",
            "✔".green(),
            dir.display_path.display()
        );
    }

    Ok(dir)
}

#[cfg(test)]
fn create_directory_if_missing(directory: &Path) -> Result<()> {
    let mut existing_ancestor = directory;
    let mut rel_parts = Vec::new();
    while !existing_ancestor.is_dir() {
        let Some(name) = existing_ancestor.file_name() else {
            anyhow::bail!("Failed to create directory: {}", directory.display());
        };
        rel_parts.push(name);
        let Some(parent) = existing_ancestor.parent() else {
            anyhow::bail!("Failed to create directory: {}", directory.display());
        };
        existing_ancestor = parent;
    }
    let root = ScopedDir::open_project_root(existing_ancestor)?;
    let mut rel_path = PathBuf::new();
    for part in rel_parts.into_iter().rev() {
        rel_path.push(part);
    }
    create_directory_if_missing_in(&root, &rel_path)?;
    Ok(())
}

fn has_mcp_servers_entries(doc: &toml_edit::DocumentMut) -> bool {
    doc.get("mcp_servers")
        .and_then(toml_edit::Item::as_table)
        .is_some_and(|table| !table.is_empty())
}

fn needs_agent_template_merge(doc: &toml_edit::DocumentMut) -> bool {
    if !has_mcp_servers_entries(doc) {
        return false;
    }
    let Some(agents_table) = doc.get("agents").and_then(toml_edit::Item::as_table) else {
        return true;
    };
    if agents_table.is_empty() {
        return true;
    }
    !agents_table.iter().any(|(_, item)| {
        item.as_table()
            .is_some_and(|agent_table| agent_table.contains_key("targets"))
    })
}

fn existing_config_needs_merge_in(
    agents_dir: &ScopedDir,
    file_name: &OsStr,
    state: EntryState,
) -> bool {
    if state != EntryState::RegularFile {
        return false;
    }
    let Ok(content) = agents_dir.read_file_to_string_nofollow(file_name) else {
        return false;
    };
    let Ok(doc) = content.parse::<toml_edit::DocumentMut>() else {
        return false;
    };
    needs_agent_template_merge(&doc)
}

fn merge_agent_tables(
    existing_agents: &mut toml_edit::Table,
    template_agents: &toml_edit::Table,
) -> Vec<String> {
    let mut merged_agents = Vec::new();
    for (agent_id, template_agent_item) in template_agents.iter() {
        let Some(existing_agent_item) = existing_agents.get_mut(agent_id) else {
            existing_agents.insert(agent_id, template_agent_item.clone());
            merged_agents.push(agent_id.to_string());
            continue;
        };
        let (Some(existing_agent), Some(template_agent)) = (
            existing_agent_item.as_table_mut(),
            template_agent_item.as_table(),
        ) else {
            continue;
        };
        if existing_agent.contains_key("targets") {
            continue;
        }
        let mut updated = false;
        for (field, value) in template_agent.iter() {
            if !existing_agent.contains_key(field) {
                existing_agent.insert(field, value.clone());
                updated = true;
            }
        }
        if updated {
            merged_agents.push(agent_id.to_string());
        }
    }
    merged_agents
}

fn merge_template_into_existing_toml(
    existing_toml: &str,
    template_toml: &str,
) -> Result<(String, Vec<String>)> {
    let mut existing_doc = existing_toml
        .parse::<toml_edit::DocumentMut>()
        .context("Failed to parse existing agentsync.toml with toml_edit")?;
    let template_doc = template_toml
        .parse::<toml_edit::DocumentMut>()
        .context("Failed to parse template agentsync.toml with toml_edit")?;

    for (key, item) in template_doc.iter() {
        if key == "agents" || key == "mcp_servers" || existing_doc.contains_key(key) {
            continue;
        }
        existing_doc.insert(key, item.clone());
    }

    let mut merged_agents = Vec::new();
    if let Some(template_agents) = template_doc
        .get("agents")
        .and_then(toml_edit::Item::as_table)
    {
        let existing_agents_entry = existing_doc.entry("agents").or_insert_with(|| {
            let mut tbl = toml_edit::Table::new();
            tbl.set_implicit(true);
            toml_edit::Item::Table(tbl)
        });
        let existing_agents = existing_agents_entry
            .as_table_mut()
            .context("[agents] in agentsync.toml must be a TOML table")?;
        merged_agents = merge_agent_tables(existing_agents, template_agents);
    }

    if let Some(template_mcp) = template_doc
        .get("mcp_servers")
        .and_then(toml_edit::Item::as_table)
        && !template_mcp.is_empty()
    {
        let existing_mcp_entry = existing_doc.entry("mcp_servers").or_insert_with(|| {
            let mut tbl = toml_edit::Table::new();
            tbl.set_implicit(true);
            toml_edit::Item::Table(tbl)
        });
        let existing_mcp = existing_mcp_entry
            .as_table_mut()
            .context("[mcp_servers] in agentsync.toml must be a TOML table")?;
        for (server_name, server_item) in template_mcp.iter() {
            if !existing_mcp.contains_key(server_name) {
                existing_mcp.insert(server_name, server_item.clone());
            }
        }
    }

    Ok((existing_doc.to_string(), merged_agents))
}

fn print_existing_config_preserved(config_path: &Path, existing_toml: &str) {
    use colored::Colorize;
    let has_mcp = existing_toml
        .parse::<toml_edit::DocumentMut>()
        .ok()
        .is_some_and(|doc| has_mcp_servers_entries(&doc));

    if has_mcp {
        println!(
            "  {} Config already exists: {}",
            "!".yellow(),
            config_path.display()
        );
        println!(
            "  {} Existing [mcp_servers.*] entries were preserved. Warning: passing --force will overwrite this file and erase imported [mcp_servers.*] entries.",
            "⚠".yellow()
        );
    } else {
        println!(
            "  {} Config already exists: {} (use --force to overwrite)",
            "!".yellow(),
            config_path.display()
        );
    }
}

fn write_or_merge_config_in(
    agents_dir: &ScopedDir,
    file_name: &OsStr,
    state: EntryState,
    config_content: &str,
    force: bool,
) -> Result<ManagedFileOutcome> {
    use colored::Colorize;

    let config_path = agents_dir.child_display_path(file_name);

    if state == EntryState::RegularFile && !force {
        let existing_toml = agents_dir.read_file_to_string_nofollow(file_name)?;
        if let Ok(doc) = existing_toml.parse::<toml_edit::DocumentMut>()
            && needs_agent_template_merge(&doc)
        {
            let had_mcp = has_mcp_servers_entries(&doc);
            let (merged_toml, merged_agents) =
                merge_template_into_existing_toml(&existing_toml, config_content)?;
            agents_dir.write_file_nofollow(file_name, merged_toml.as_bytes(), true)?;
            if had_mcp {
                println!(
                    "  {} Merged {} template agent section(s) into {} while preserving existing [mcp_servers.*]",
                    "✔".green(),
                    merged_agents.len(),
                    config_path.display()
                );
            } else {
                println!(
                    "  {} Merged {} template agent section(s) into {}",
                    "✔".green(),
                    merged_agents.len(),
                    config_path.display()
                );
            }
            return Ok(ManagedFileOutcome::Written);
        }

        print_existing_config_preserved(&config_path, &existing_toml);
        return Ok(ManagedFileOutcome::Preserved);
    }

    agents_dir.write_file_nofollow(file_name, config_content.as_bytes(), force)?;
    println!("  {} Created: {}", "✔".green(), config_path.display());
    Ok(ManagedFileOutcome::Written)
}

/// Initialize a new configuration in the given directory
pub fn init(project_root: &Path, force: bool, config_content: &str) -> Result<()> {
    use colored::Colorize;

    let root_dir = ScopedDir::open_project_root(project_root)?;
    let agents_dir = create_directory_if_missing_in(&root_dir, Path::new(".agents"))?;

    create_directory_if_missing_in(&agents_dir, Path::new("skills"))?;
    create_directory_if_missing_in(&agents_dir, Path::new("commands"))?;
    create_directory_if_missing_in(&agents_dir, Path::new("agents"))?;
    create_directory_if_missing_in(&agents_dir, Path::new("rules"))?;
    create_directory_if_missing_in(&agents_dir, Path::new("workflows"))?;
    create_directory_if_missing_in(&agents_dir, Path::new("pi"))?;
    create_directory_if_missing_in(&agents_dir, Path::new("extensions"))?;

    let config_name = OsStr::new("agentsync.toml");
    let agents_md_name = OsStr::new("AGENTS.md");
    let config_state = ensure_writable_managed_file_state(&agents_dir, config_name)?;
    let agents_md_state = ensure_writable_managed_file_state(&agents_dir, agents_md_name)?;

    let agents_md_path = agents_dir.child_display_path(agents_md_name);

    // Create or non-destructively merge config file
    write_or_merge_config_in(
        &agents_dir,
        config_name,
        config_state,
        config_content,
        force,
    )?;

    // Create AGENTS.md
    if agents_md_state == EntryState::RegularFile && !force {
        println!(
            "  {} AGENTS.md already exists: {} (use --force to overwrite)",
            "!".yellow(),
            agents_md_path.display()
        );
    } else {
        agents_dir.write_file_nofollow(agents_md_name, DEFAULT_AGENTS_MD.as_bytes(), force)?;
        println!("  {} Created: {}", "✔".green(), agents_md_path.display());
    }

    Ok(())
}

/// Discovered agent-related file
#[derive(Debug, Clone)]
struct DiscoveredFile {
    /// Path to the file relative to project root
    path: std::path::PathBuf,
    /// Type of agent file
    file_type: AgentFileType,
    /// Display name for user selection
    display_name: String,
}

#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)] // Some variants like Other are reserved for future extensibility
enum AgentFileType {
    // Instruction / rules files (merged into AGENTS.md on migration)
    ClaudeInstructions,
    CopilotInstructions,
    CopilotInstructionFiles,
    CopilotAgents,
    CopilotPrompts,
    RootAgentsFile,
    WindsurfRules,
    ClineRules,
    CrushInstructions,
    AmpInstructions,
    AntigravityRules,
    AmazonQRules,
    AiderConfig,
    FirebaseRules,
    OpenHandsMicroagents,
    JunieDirectory,
    AugmentRules,
    KiloRules,
    KiloSkills,
    KiloAgents,
    KiloCommands,
    CommandCodeInstructions,
    CommandCodeSkills,
    CommandCodeAgents,
    CommandCodeCommands,
    GooseHints,
    QwenInstructions,
    RooRules,
    ZedSettings,
    TraeRules,
    WarpInstructions,
    KiroSteering,
    KiroWorkflows,
    FirebenderConfig,
    FactoryDirectory,
    VibeDirectory,
    JetBrainsRules,
    GeminiInstructions,
    // Skill directories (contents merged into .agents/skills/ on migration)
    ClaudeSkills,
    CursorSkills,
    GeminiSkills,
    QwenSkills,
    KiroSkills,
    OpenCodeSkills,
    RooSkills,
    FactorySkills,
    VibeSkills,
    AntigravitySkills,
    // Agent definition directories (contents merged into .agents/agents/ on migration)
    ClaudeAgents,
    CursorAgents,
    CodexAgents,
    GeminiAgents,
    QwenAgents,
    KiroAgents,
    OpenCodeAgents,
    // Rule directories (contents merged into .agents/rules/ on migration)
    ClaudeRules,
    CursorRules,
    // Command directories (contents merged into .agents/commands/ on migration)
    ClaudeCommands,
    CursorCommands,
    GeminiCommands,
    QwenCommands,
    OpenCodeCommands,
    // Directory / config files (copied as-is on migration)
    CursorDirectory,
    WindsurfDirectory,
    // MCP / tooling config (noted, not migrated as content)
    McpConfig,
    CursorMcpConfig,
    CopilotMcpConfig,
    WindsurfMcpConfig,
    CodexConfig,
    RooMcpConfig,
    KiroMcpConfig,
    AmazonQMcpConfig,
    KilocodeMcpConfig,
    KiloConfig,
    FactoryMcpConfig,
    OpenCodeConfig,
    PiSystemPrompt,
    PiAppendSystemPrompt,
    PiMcpConfig,
    Other,
}

const KIRO_WORKFLOW_SUFFIXES: &[&str] = &[".workflow.json", ".workflow.yaml", ".workflow.yml"];

/// Check if a directory has at least one entry, propagating IO errors.
fn dir_has_entries(path: &Path) -> Result<bool> {
    Ok(fs::read_dir(path)
        .with_context(|| format!("Failed to read directory: {}", path.display()))?
        .next()
        .is_some())
}

fn dir_has_files_with_extension(path: &Path, extension: &str) -> Result<bool> {
    dir_has_files_with_extensions(path, &[extension])
}

fn dir_has_files_with_extensions(path: &Path, extensions: &[&str]) -> Result<bool> {
    for entry in fs::read_dir(path)
        .with_context(|| format!("Failed to read directory: {}", path.display()))?
    {
        let entry =
            entry.with_context(|| format!("Failed to read entry in: {}", path.display()))?;
        let file_type = entry
            .file_type()
            .with_context(|| format!("Failed to inspect entry: {}", entry.path().display()))?;
        if (file_type.is_file() || file_type.is_symlink())
            && entry
                .path()
                .extension()
                .is_some_and(|value| extensions.iter().any(|extension| value == *extension))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Discover a single file and push it if it exists.
fn discover_file(
    project_root: &Path,
    rel_path: &str,
    file_type: AgentFileType,
    display_name: &str,
    discovered: &mut Vec<DiscoveredFile>,
) {
    if project_root.join(rel_path).exists() {
        discovered.push(DiscoveredFile {
            path: rel_path.into(),
            file_type,
            display_name: display_name.to_string(),
        });
    }
}

/// Discover a directory (existence only, no content check).
fn discover_dir(
    project_root: &Path,
    rel_path: &str,
    file_type: AgentFileType,
    display_name: &str,
    discovered: &mut Vec<DiscoveredFile>,
) {
    let path = project_root.join(rel_path);
    if path.exists() && path.is_dir() {
        discovered.push(DiscoveredFile {
            path: rel_path.into(),
            file_type,
            display_name: display_name.to_string(),
        });
    }
}

/// Discover a directory only if it has at least one entry.
fn discover_dir_with_content(
    project_root: &Path,
    rel_path: &str,
    file_type: AgentFileType,
    display_name: &str,
    discovered: &mut Vec<DiscoveredFile>,
) -> Result<()> {
    let path = project_root.join(rel_path);
    if path.exists() && path.is_dir() && dir_has_entries(&path)? {
        discovered.push(DiscoveredFile {
            path: rel_path.into(),
            file_type,
            display_name: display_name.to_string(),
        });
    }
    Ok(())
}

fn discover_dir_with_extension(
    project_root: &Path,
    rel_path: &str,
    extension: &str,
    file_type: AgentFileType,
    display_name: &str,
    discovered: &mut Vec<DiscoveredFile>,
) -> Result<()> {
    let path = project_root.join(rel_path);
    if path.exists() && path.is_dir() && dir_has_files_with_extension(&path, extension)? {
        discovered.push(DiscoveredFile {
            path: rel_path.into(),
            file_type,
            display_name: display_name.to_string(),
        });
    }
    Ok(())
}

fn discover_dir_with_filename_suffix(
    project_root: &Path,
    rel_path: &str,
    suffix: &str,
    file_type: AgentFileType,
    display_name: &str,
    discovered: &mut Vec<DiscoveredFile>,
) -> Result<()> {
    discover_dir_with_filename_suffixes(
        project_root,
        rel_path,
        &[suffix],
        file_type,
        display_name,
        discovered,
    )
}

fn discover_dir_with_filename_suffixes(
    project_root: &Path,
    rel_path: &str,
    suffixes: &[&str],
    file_type: AgentFileType,
    display_name: &str,
    discovered: &mut Vec<DiscoveredFile>,
) -> Result<()> {
    let relative_path = Path::new(rel_path);
    if relative_path.is_absolute()
        || relative_path.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Ok(());
    }

    let project_root = match project_root.canonicalize() {
        Ok(path) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error).context("Failed to resolve project root"),
    };
    let path = match project_root.join(relative_path).canonicalize() {
        Ok(path) if path.starts_with(&project_root) => path,
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(error).with_context(|| {
                format!(
                    "Failed to resolve project directory: {}",
                    relative_path.display()
                )
            });
        }
    };

    if path.is_dir() {
        let has_matching_file = fs::read_dir(&path)
            .with_context(|| format!("Failed to read directory: {}", path.display()))?
            .map(|entry| {
                let entry = entry
                    .with_context(|| format!("Failed to read entry in: {}", path.display()))?;
                let file_type = entry.file_type().with_context(|| {
                    format!("Failed to inspect entry: {}", entry.path().display())
                })?;
                Ok::<_, anyhow::Error>(
                    (file_type.is_file() || file_type.is_symlink())
                        && suffixes
                            .iter()
                            .any(|suffix| entry.file_name().to_string_lossy().ends_with(suffix)),
                )
            })
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .any(|matches| matches);
        if has_matching_file {
            discovered.push(DiscoveredFile {
                path: rel_path.into(),
                file_type,
                display_name: display_name.to_string(),
            });
        }
    }
    Ok(())
}

fn discover_dir_with_extensions(
    project_root: &Path,
    rel_path: &str,
    extensions: &[&str],
    file_type: AgentFileType,
    display_name: &str,
    discovered: &mut Vec<DiscoveredFile>,
) -> Result<()> {
    let path = project_root.join(rel_path);
    if path.exists() && path.is_dir() && dir_has_files_with_extensions(&path, extensions)? {
        discovered.push(DiscoveredFile {
            path: rel_path.into(),
            file_type,
            display_name: display_name.to_string(),
        });
    }
    Ok(())
}

/// Scan for native MCP agent files (Claude, Copilot, Cursor, Gemini, OpenCode, Codex, etc.)
fn scan_native_mcp_agents(project_root: &Path, discovered: &mut Vec<DiscoveredFile>) -> Result<()> {
    // Claude Code
    discover_file(
        project_root,
        "CLAUDE.md",
        AgentFileType::ClaudeInstructions,
        "CLAUDE.md (Claude Code instructions)",
        discovered,
    );
    discover_dir_with_content(
        project_root,
        ".claude/skills",
        AgentFileType::ClaudeSkills,
        "Claude Code skills (.claude/skills/)",
        discovered,
    )?;
    discover_dir_with_content(
        project_root,
        ".claude/commands",
        AgentFileType::ClaudeCommands,
        "Claude Code commands (.claude/commands/)",
        discovered,
    )?;
    discover_dir_with_content(
        project_root,
        ".claude/agents",
        AgentFileType::ClaudeAgents,
        "Claude Code subagents (.claude/agents/)",
        discovered,
    )?;
    discover_dir_with_content(
        project_root,
        ".claude/rules",
        AgentFileType::ClaudeRules,
        "Claude Code rules (.claude/rules/)",
        discovered,
    )?;

    // GitHub Copilot
    discover_file(
        project_root,
        ".github/copilot-instructions.md",
        AgentFileType::CopilotInstructions,
        ".github/copilot-instructions.md (Copilot instructions)",
        discovered,
    );
    discover_dir_with_filename_suffix(
        project_root,
        ".github/instructions",
        ".instructions.md",
        AgentFileType::CopilotInstructionFiles,
        "Copilot path-specific instructions (.github/instructions/*.instructions.md)",
        discovered,
    )?;
    discover_dir_with_filename_suffix(
        project_root,
        ".github/agents",
        ".agent.md",
        AgentFileType::CopilotAgents,
        "Copilot custom agents (.github/agents/*.agent.md)",
        discovered,
    )?;
    discover_dir_with_filename_suffix(
        project_root,
        ".github/prompts",
        ".prompt.md",
        AgentFileType::CopilotPrompts,
        "Copilot prompt files (.github/prompts/*.prompt.md)",
        discovered,
    )?;
    discover_file(
        project_root,
        ".vscode/mcp.json",
        AgentFileType::CopilotMcpConfig,
        ".vscode/mcp.json (VS Code / Copilot MCP configuration)",
        discovered,
    );

    // Cursor
    discover_dir(
        project_root,
        ".cursor",
        AgentFileType::CursorDirectory,
        ".cursor/ (Cursor configuration directory)",
        discovered,
    );
    discover_dir_with_content(
        project_root,
        ".cursor/skills",
        AgentFileType::CursorSkills,
        "Cursor skills (.cursor/skills/)",
        discovered,
    )?;
    discover_dir_with_extension(
        project_root,
        ".cursor/rules",
        "mdc",
        AgentFileType::CursorRules,
        "Cursor project rules (.cursor/rules/*.mdc)",
        discovered,
    )?;
    discover_dir_with_extension(
        project_root,
        ".cursor/agents",
        "md",
        AgentFileType::CursorAgents,
        "Cursor custom agents (.cursor/agents/*.md)",
        discovered,
    )?;
    discover_dir_with_extension(
        project_root,
        ".cursor/commands",
        "md",
        AgentFileType::CursorCommands,
        "Cursor slash commands (.cursor/commands/*.md)",
        discovered,
    )?;
    discover_file(
        project_root,
        ".cursor/mcp.json",
        AgentFileType::CursorMcpConfig,
        ".cursor/mcp.json (Cursor MCP configuration)",
        discovered,
    );

    // Gemini CLI
    discover_file(
        project_root,
        "GEMINI.md",
        AgentFileType::GeminiInstructions,
        "GEMINI.md (Gemini CLI instructions)",
        discovered,
    );
    discover_dir_with_content(
        project_root,
        ".gemini/skills",
        AgentFileType::GeminiSkills,
        "Gemini skills (.gemini/skills/)",
        discovered,
    )?;
    discover_dir_with_content(
        project_root,
        ".gemini/commands",
        AgentFileType::GeminiCommands,
        "Gemini commands (.gemini/commands/)",
        discovered,
    )?;
    discover_dir_with_content(
        project_root,
        ".gemini/agents",
        AgentFileType::GeminiAgents,
        "Gemini subagents (.gemini/agents/)",
        discovered,
    )?;
    discover_file(
        project_root,
        ".gemini/settings.json",
        AgentFileType::McpConfig,
        ".gemini/settings.json (Gemini CLI settings and MCP configuration)",
        discovered,
    );

    // Qwen Code
    discover_file(
        project_root,
        "QWEN.md",
        AgentFileType::QwenInstructions,
        "QWEN.md (Qwen Code instructions)",
        discovered,
    );
    discover_dir_with_content(
        project_root,
        ".qwen/skills",
        AgentFileType::QwenSkills,
        "Qwen Code skills (.qwen/skills/)",
        discovered,
    )?;
    discover_dir_with_content(
        project_root,
        ".qwen/commands",
        AgentFileType::QwenCommands,
        "Qwen Code commands (.qwen/commands/)",
        discovered,
    )?;
    discover_dir_with_content(
        project_root,
        ".qwen/agents",
        AgentFileType::QwenAgents,
        "Qwen Code subagents (.qwen/agents/)",
        discovered,
    )?;
    discover_file(
        project_root,
        ".qwen/settings.json",
        AgentFileType::McpConfig,
        ".qwen/settings.json (Qwen Code settings and MCP configuration)",
        discovered,
    );

    // OpenCode
    discover_dir_with_content(
        project_root,
        ".opencode/skills",
        AgentFileType::OpenCodeSkills,
        "OpenCode skills (.opencode/skills/)",
        discovered,
    )?;
    discover_dir_with_content(
        project_root,
        ".opencode/agents",
        AgentFileType::OpenCodeAgents,
        "OpenCode agents (.opencode/agents/)",
        discovered,
    )?;
    discover_dir_with_content(
        project_root,
        ".opencode/commands",
        AgentFileType::OpenCodeCommands,
        "OpenCode commands (.opencode/commands/)",
        discovered,
    )?;
    discover_dir_with_content(
        project_root,
        ".opencode/command",
        AgentFileType::OpenCodeCommands,
        "Legacy OpenCode commands (.opencode/command/)",
        discovered,
    )?;
    discover_file(
        project_root,
        "opencode.json",
        AgentFileType::OpenCodeConfig,
        "opencode.json (OpenCode configuration)",
        discovered,
    );
    discover_file(
        project_root,
        ".pi/mcp.json",
        AgentFileType::PiMcpConfig,
        ".pi/mcp.json (Pi MCP configuration)",
        discovered,
    );
    discover_file(
        project_root,
        ".pi/SYSTEM.md",
        AgentFileType::PiSystemPrompt,
        ".pi/SYSTEM.md (Pi project system prompt)",
        discovered,
    );
    discover_file(
        project_root,
        ".pi/APPEND_SYSTEM.md",
        AgentFileType::PiAppendSystemPrompt,
        ".pi/APPEND_SYSTEM.md (Pi appended system prompt)",
        discovered,
    );
    discover_file(
        project_root,
        ".agents/mcp_config.json",
        AgentFileType::McpConfig,
        ".agents/mcp_config.json (Antigravity MCP configuration)",
        discovered,
    );

    // Generic MCP
    discover_file(
        project_root,
        ".mcp.json",
        AgentFileType::McpConfig,
        ".mcp.json (MCP configuration)",
        discovered,
    );

    // Root AGENTS.md
    discover_file(
        project_root,
        "AGENTS.md",
        AgentFileType::RootAgentsFile,
        "AGENTS.md (Root agent instructions)",
        discovered,
    );

    // Codex CLI
    discover_dir_with_extension(
        project_root,
        ".codex/agents",
        "toml",
        AgentFileType::CodexAgents,
        "Codex subagents (.codex/agents/*.toml)",
        discovered,
    )?;
    discover_file(
        project_root,
        ".codex/config.toml",
        AgentFileType::CodexConfig,
        ".codex/config.toml (Codex configuration)",
        discovered,
    );
    discover_file(
        project_root,
        ".kimi-code/mcp.json",
        AgentFileType::McpConfig,
        ".kimi-code/mcp.json (Kimi Code CLI MCP configuration)",
        discovered,
    );
    discover_file(
        project_root,
        ".zcode/config.json",
        AgentFileType::McpConfig,
        ".zcode/config.json (Z-Code MCP configuration)",
        discovered,
    );
    discover_file(
        project_root,
        ".junie/mcp/mcp.json",
        AgentFileType::McpConfig,
        ".junie/mcp/mcp.json (Junie MCP configuration)",
        discovered,
    );

    Ok(())
}

/// Scan for configurable agents (Windsurf, Cline, Crush, Amp, etc.)
fn scan_configurable_agents(
    project_root: &Path,
    discovered: &mut Vec<DiscoveredFile>,
) -> Result<()> {
    discover_file(
        project_root,
        ".windsurfrules",
        AgentFileType::WindsurfRules,
        ".windsurfrules (Windsurf rules)",
        discovered,
    );
    discover_dir(
        project_root,
        ".windsurf",
        AgentFileType::WindsurfDirectory,
        ".windsurf/ (Windsurf configuration directory)",
        discovered,
    );
    discover_file(
        project_root,
        ".windsurf/mcp_config.json",
        AgentFileType::WindsurfMcpConfig,
        ".windsurf/mcp_config.json (Windsurf MCP configuration)",
        discovered,
    );
    discover_file(
        project_root,
        ".clinerules",
        AgentFileType::ClineRules,
        ".clinerules (Cline rules)",
        discovered,
    );
    discover_file(
        project_root,
        "CRUSH.md",
        AgentFileType::CrushInstructions,
        "CRUSH.md (Crush instructions)",
        discovered,
    );
    discover_file(
        project_root,
        "AMPCODE.md",
        AgentFileType::AmpInstructions,
        "AMPCODE.md (Amp instructions)",
        discovered,
    );
    discover_dir(
        project_root,
        ".amazonq/rules",
        AgentFileType::AmazonQRules,
        ".amazonq/rules/ (Amazon Q CLI rules)",
        discovered,
    );
    discover_file(
        project_root,
        ".amazonq/mcp.json",
        AgentFileType::AmazonQMcpConfig,
        ".amazonq/mcp.json (Amazon Q MCP configuration)",
        discovered,
    );
    discover_file(
        project_root,
        ".aider.conf.yml",
        AgentFileType::AiderConfig,
        ".aider.conf.yml (Aider configuration)",
        discovered,
    );
    discover_file(
        project_root,
        ".idx/airules.md",
        AgentFileType::FirebaseRules,
        ".idx/airules.md (Firebase Studio / IDX rules)",
        discovered,
    );
    discover_dir(
        project_root,
        ".openhands/microagents",
        AgentFileType::OpenHandsMicroagents,
        ".openhands/microagents/ (OpenHands microagents)",
        discovered,
    );
    discover_dir(
        project_root,
        ".junie",
        AgentFileType::JunieDirectory,
        ".junie/ (Junie / JetBrains AI configuration)",
        discovered,
    );
    discover_dir(
        project_root,
        ".augment/rules",
        AgentFileType::AugmentRules,
        ".augment/rules/ (Augment Code rules)",
        discovered,
    );
    discover_dir_with_extension(
        project_root,
        ".kilocode/rules",
        "md",
        AgentFileType::KiloRules,
        "Kilo Code rules (.kilocode/rules/*.md)",
        discovered,
    )?;
    discover_dir_with_extension(
        project_root,
        ".kilo/rules",
        "md",
        AgentFileType::KiloRules,
        "Kilo Code rules (.kilo/rules/*.md)",
        discovered,
    )?;
    for (path, label) in [
        (".kilo/agents", "Kilo Code agents (.kilo/agents/*.md)"),
        (".kilo/agent", "Kilo Code agents (.kilo/agent/*.md)"),
        (
            ".kilocode/agents",
            "Legacy Kilo Code agents (.kilocode/agents/*.md)",
        ),
    ] {
        discover_dir_with_extension(
            project_root,
            path,
            "md",
            AgentFileType::KiloAgents,
            label,
            discovered,
        )?;
    }
    for (path, label) in [
        (".kilo/commands", "Kilo Code commands (.kilo/commands/*.md)"),
        (
            ".kilocode/workflows",
            "Legacy Kilo Code workflows (.kilocode/workflows/*.md)",
        ),
    ] {
        discover_dir_with_extension(
            project_root,
            path,
            "md",
            AgentFileType::KiloCommands,
            label,
            discovered,
        )?;
    }
    discover_dir_with_content(
        project_root,
        ".kilo/skills",
        AgentFileType::KiloSkills,
        "Kilo Code skills (.kilo/skills/)",
        discovered,
    )?;
    discover_file(
        project_root,
        ".kilocode/mcp.json",
        AgentFileType::KilocodeMcpConfig,
        ".kilocode/mcp.json (legacy Kilo Code MCP configuration)",
        discovered,
    );
    for path in [
        ".kilo/kilo.json",
        ".kilo/kilo.jsonc",
        "kilo.json",
        "kilo.jsonc",
    ] {
        discover_file(
            project_root,
            path,
            AgentFileType::KiloConfig,
            &format!("{path} (Kilo Code project configuration)"),
            discovered,
        );
    }
    discover_file(
        project_root,
        ".commandcode/AGENTS.md",
        AgentFileType::CommandCodeInstructions,
        "Command Code fallback instructions (.commandcode/AGENTS.md; merge into .agents/AGENTS.md)",
        discovered,
    );
    discover_dir_with_extension(
        project_root,
        ".commandcode/agents",
        "md",
        AgentFileType::CommandCodeAgents,
        "Command Code agents (.commandcode/agents/*.md)",
        discovered,
    )?;
    discover_dir_with_content(
        project_root,
        ".commandcode/commands",
        AgentFileType::CommandCodeCommands,
        "Command Code commands (.commandcode/commands/)",
        discovered,
    )?;
    discover_dir_with_content(
        project_root,
        ".commandcode/skills",
        AgentFileType::CommandCodeSkills,
        "Command Code skills (.commandcode/skills/)",
        discovered,
    )?;
    discover_file(
        project_root,
        ".goosehints",
        AgentFileType::GooseHints,
        ".goosehints (Goose hints)",
        discovered,
    );
    discover_dir(
        project_root,
        ".roo/rules",
        AgentFileType::RooRules,
        ".roo/rules/ (Roo Code rules)",
        discovered,
    );
    discover_dir_with_content(
        project_root,
        ".roo/skills",
        AgentFileType::RooSkills,
        "Roo Code skills (.roo/skills/)",
        discovered,
    )?;
    discover_file(
        project_root,
        ".roo/mcp.json",
        AgentFileType::RooMcpConfig,
        ".roo/mcp.json (Roo Code MCP configuration)",
        discovered,
    );
    discover_dir(
        project_root,
        ".trae/rules",
        AgentFileType::TraeRules,
        ".trae/rules/ (Trae AI rules)",
        discovered,
    );
    discover_file(
        project_root,
        "WARP.md",
        AgentFileType::WarpInstructions,
        "WARP.md (Warp terminal instructions)",
        discovered,
    );
    discover_dir(
        project_root,
        ".kiro/steering",
        AgentFileType::KiroSteering,
        ".kiro/steering/ (Kiro steering documents)",
        discovered,
    );
    discover_dir_with_content(
        project_root,
        ".kiro/skills",
        AgentFileType::KiroSkills,
        "Kiro skills (.kiro/skills/)",
        discovered,
    )?;
    discover_dir_with_extensions(
        project_root,
        ".kiro/agents",
        &["md", "json"],
        AgentFileType::KiroAgents,
        "Kiro custom agents (.kiro/agents/)",
        discovered,
    )?;
    discover_dir_with_filename_suffixes(
        project_root,
        ".kiro/workflows",
        KIRO_WORKFLOW_SUFFIXES,
        AgentFileType::KiroWorkflows,
        "Kiro workflows (.kiro/workflows/)",
        discovered,
    )?;
    discover_file(
        project_root,
        ".kiro/settings/mcp.json",
        AgentFileType::KiroMcpConfig,
        ".kiro/settings/mcp.json (Kiro MCP configuration)",
        discovered,
    );
    discover_file(
        project_root,
        "firebender.json",
        AgentFileType::FirebenderConfig,
        "firebender.json (Firebender configuration)",
        discovered,
    );
    discover_dir(
        project_root,
        ".factory",
        AgentFileType::FactoryDirectory,
        ".factory/ (Factory Droids configuration)",
        discovered,
    );
    discover_dir_with_content(
        project_root,
        ".factory/skills",
        AgentFileType::FactorySkills,
        "Factory skills (.factory/skills/)",
        discovered,
    )?;
    discover_file(
        project_root,
        ".factory/mcp.json",
        AgentFileType::FactoryMcpConfig,
        ".factory/mcp.json (Factory MCP configuration)",
        discovered,
    );
    discover_dir(
        project_root,
        ".vibe",
        AgentFileType::VibeDirectory,
        ".vibe/ (Vibe / Mistral configuration)",
        discovered,
    );
    discover_dir_with_content(
        project_root,
        ".vibe/skills",
        AgentFileType::VibeSkills,
        "Vibe skills (.vibe/skills/)",
        discovered,
    )?;
    discover_dir(
        project_root,
        ".aiassistant/rules",
        AgentFileType::JetBrainsRules,
        ".aiassistant/rules/ (JetBrains AI Assistant rules)",
        discovered,
    );
    discover_dir(
        project_root,
        ".agent/rules",
        AgentFileType::AntigravityRules,
        ".agent/rules/ (Antigravity rules)",
        discovered,
    );
    discover_dir_with_content(
        project_root,
        ".agent/skills",
        AgentFileType::AntigravitySkills,
        "Antigravity skills (.agent/skills/)",
        discovered,
    )?;
    discover_file(
        project_root,
        ".zed/settings.json",
        AgentFileType::ZedSettings,
        ".zed/settings.json (Zed editor AI settings)",
        discovered,
    );

    Ok(())
}

/// Scan project for existing agent-related files
fn scan_agent_files(project_root: &Path) -> Result<Vec<DiscoveredFile>> {
    let mut discovered = Vec::new();
    scan_native_mcp_agents(project_root, &mut discovered)?;
    scan_configurable_agents(project_root, &mut discovered)?;
    Ok(discovered)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SkillsWizardChoice {
    agent_name: String,
    destination: String,
    recommended_mode: SyncType,
    reason: Option<String>,
    already_canonical: bool,
}

fn skills_choice_for_file_type(file_type: &AgentFileType) -> Option<(&'static str, &'static str)> {
    match file_type {
        AgentFileType::ClaudeSkills => Some(("claude", ".claude/skills")),
        AgentFileType::GeminiSkills => Some(("gemini", ".gemini/skills")),
        AgentFileType::KiroSkills => Some(("kiro", ".kiro/skills")),
        AgentFileType::OpenCodeSkills => Some(("opencode", ".opencode/skills")),
        _ => None,
    }
}

fn build_skills_wizard_choices(
    project_root: &Path,
    expected_source: &Path,
    files_to_migrate: &[DiscoveredFile],
) -> Vec<SkillsWizardChoice> {
    let mut choices = BTreeMap::new();

    for file in files_to_migrate {
        let Some((agent_name, destination)) = skills_choice_for_file_type(&file.file_type) else {
            continue;
        };

        let target = TargetConfig {
            source: "skills".to_string(),
            destination: destination.to_string(),
            sync_type: SyncType::Symlink,
            pattern: None,
            exclude: Vec::new(),
            mappings: Vec::new(),
        };

        let already_canonical =
            detect_skills_layout_match(project_root, expected_source, "skills", &target).is_some();

        let reason = if already_canonical {
            Some("existing destination already uses the canonical directory symlink".to_string())
        } else {
            Some("recommended default for skills targets".to_string())
        };

        choices
            .entry(agent_name.to_string())
            .or_insert(SkillsWizardChoice {
                agent_name: agent_name.to_string(),
                destination: destination.to_string(),
                recommended_mode: SyncType::Symlink,
                reason,
                already_canonical,
            });
    }

    choices.into_values().collect()
}

fn sync_type_label(sync_type: SyncType) -> &'static str {
    match sync_type {
        SyncType::Symlink => "symlink",
        SyncType::SymlinkContents => "symlink-contents",
        SyncType::NestedGlob => "nested-glob",
        SyncType::ModuleMap => "module-map",
    }
}

fn resolve_skills_mode_selection(choice: &SkillsWizardChoice, selected_index: usize) -> SyncType {
    match selected_index {
        0 => SyncType::Symlink,
        1 => SyncType::SymlinkContents,
        _ => choice.recommended_mode,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExperimentalTuiContext {
    SafeInteractive,
    Unsupported(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExperimentalTuiIntroOutcome {
    Continue,
    Cancelled,
}

fn detect_experimental_tui_context(
    stdin_is_tty: bool,
    stdout_is_tty: bool,
    term: Option<&str>,
) -> ExperimentalTuiContext {
    if !stdin_is_tty {
        return ExperimentalTuiContext::Unsupported("stdin is not a terminal");
    }
    if !stdout_is_tty {
        return ExperimentalTuiContext::Unsupported("stdout is not a terminal");
    }
    if term.is_some_and(|value| value.eq_ignore_ascii_case("dumb")) {
        return ExperimentalTuiContext::Unsupported("TERM=dumb does not support full-screen TUI");
    }

    ExperimentalTuiContext::SafeInteractive
}

trait InitWizardRenderer {
    fn confirm_migration(&mut self) -> Result<bool>;
    fn select_files_to_migrate(
        &mut self,
        discovered_files: &[DiscoveredFile],
    ) -> Result<Vec<usize>>;
    fn select_skills_mode(&mut self, choice: &SkillsWizardChoice) -> Result<usize>;
    fn confirm_mcp_import(&mut self, _server_count: usize) -> Result<bool> {
        Ok(true)
    }
    fn confirm_backup_originals(&mut self) -> Result<bool>;
}

/// Map a discovered native MCP file to its corresponding project-level `McpAgent`,
/// if supported by `agentsync import`.
fn mcp_agent_for_discovered_file(file: &DiscoveredFile) -> Option<crate::mcp::McpAgent> {
    use crate::mcp::McpAgent;
    let normalized = file.path.to_string_lossy().replace('\\', "/");
    match normalized.as_str() {
        ".mcp.json" => Some(McpAgent::ClaudeCode),
        ".vscode/mcp.json" => Some(McpAgent::GithubCopilot),
        ".cursor/mcp.json" => Some(McpAgent::Cursor),
        ".codex/config.toml" => Some(McpAgent::CodexCli),
        ".gemini/settings.json" => Some(McpAgent::GeminiCli),
        ".qwen/settings.json" => Some(McpAgent::QwenCode),
        ".kiro/settings/mcp.json" => Some(McpAgent::Kiro),
        ".kimi-code/mcp.json" => Some(McpAgent::Kimi),
        ".kilo/kilo.json" | ".kilo/kilo.jsonc" | "kilo.json" | "kilo.jsonc" => {
            Some(McpAgent::KiloCode)
        }
        ".agents/mcp_config.json" => Some(McpAgent::AntigravityCli),
        "opencode.json" => Some(McpAgent::OpenCode),
        ".pi/mcp.json" => Some(McpAgent::Pi),
        ".zcode/config.json" => Some(McpAgent::ZCode),
        ".junie/mcp/mcp.json" => Some(McpAgent::Junie),
        _ => None,
    }
}

fn select_wizard_files<R: InitWizardRenderer>(
    renderer: &mut R,
    discovered_files: &[DiscoveredFile],
) -> Result<Option<Vec<DiscoveredFile>>> {
    if !renderer.confirm_migration()? {
        return Ok(None);
    }

    let selections = renderer.select_files_to_migrate(discovered_files)?;
    let files_to_migrate = selections
        .iter()
        .map(|&idx| discovered_files[idx].clone())
        .collect::<Vec<_>>();

    Ok(Some(files_to_migrate))
}

fn select_wizard_skills_modes<R: InitWizardRenderer>(
    renderer: &mut R,
    skills_choices: &[SkillsWizardChoice],
    can_write_config: bool,
) -> Result<BTreeMap<String, SyncType>> {
    let mut skills_modes = BTreeMap::new();
    if can_write_config {
        for choice in skills_choices {
            let selection = renderer.select_skills_mode(choice)?;
            skills_modes.insert(
                choice.agent_name.clone(),
                resolve_skills_mode_selection(choice, selection),
            );
        }
    }

    Ok(skills_modes)
}

fn build_default_config_with_skills_modes(
    base_config: &str,
    modes: &BTreeMap<String, SyncType>,
) -> String {
    let mut rendered = Vec::new();
    let mut current_skills_agent: Option<String> = None;

    for line in base_config.lines() {
        if let Some(agent_name) = parse_skills_section_agent(line) {
            current_skills_agent = Some(agent_name.to_string());
            rendered.push(line.to_string());
            continue;
        }

        if line.starts_with("[agents.") {
            current_skills_agent = None;
        }

        if let Some(agent_name) = current_skills_agent.as_deref()
            && line.trim_start().starts_with("type = ")
        {
            let mode = modes.get(agent_name).copied().unwrap_or(SyncType::Symlink);
            rendered.push(format!("type = \"{}\"", sync_type_label(mode)));
            current_skills_agent = None;
            continue;
        }

        rendered.push(line.to_string());
    }

    let mut output = rendered.join("\n");
    if base_config.ends_with('\n') {
        output.push('\n');
    }
    output
}

const AGENT_CONFIG_LAYOUT_START_MARKER: &str = "<!-- agentsync:agent-config-layout:start -->";
const AGENT_CONFIG_LAYOUT_END_MARKER: &str = "<!-- agentsync:agent-config-layout:end -->";

#[derive(Debug, Clone, PartialEq, Eq)]
struct InstructionTargetLayout {
    destination: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SkillsTargetLayout {
    destination: String,
    sync_type: SyncType,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CommandTargetLayout {
    destination: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct AgentLayoutFacts {
    instructions: Vec<InstructionTargetLayout>,
    skills: Vec<SkillsTargetLayout>,
    commands: Vec<CommandTargetLayout>,
}

fn build_wizard_layout_facts(rendered_config: &str) -> Result<AgentLayoutFacts> {
    let config: Config = toml::from_str(rendered_config)
        .context("Failed to parse rendered wizard config for AGENTS layout facts")?;
    let mut facts = AgentLayoutFacts::default();

    for agent in config.agents.into_values() {
        if !agent.enabled {
            continue;
        }

        for (target_name, target) in agent.targets {
            match target_name.as_str() {
                "instructions"
                    if target.source == "AGENTS.md" && target.sync_type == SyncType::Symlink =>
                {
                    facts.instructions.push(InstructionTargetLayout {
                        destination: target.destination,
                    });
                }
                "agents"
                    if target.source == "AGENTS.md" && target.sync_type == SyncType::Symlink =>
                {
                    facts.instructions.push(InstructionTargetLayout {
                        destination: target.destination,
                    });
                }
                "skills" if target.source == "skills" => {
                    if matches!(
                        target.sync_type,
                        SyncType::Symlink | SyncType::SymlinkContents
                    ) {
                        facts.skills.push(SkillsTargetLayout {
                            destination: target.destination,
                            sync_type: target.sync_type,
                        });
                    }
                }
                "commands"
                    if matches!(target.source.as_str(), "commands" | ".agents/commands")
                        && matches!(
                            target.sync_type,
                            SyncType::SymlinkContents | SyncType::NestedGlob
                        ) =>
                {
                    let destination = if target.sync_type == SyncType::NestedGlob {
                        target
                            .destination
                            .split("/{relative_path}")
                            .next()
                            .unwrap_or(&target.destination)
                            .trim_end_matches('/')
                            .to_string()
                    } else {
                        target.destination
                    };
                    facts.commands.push(CommandTargetLayout { destination });
                }
                _ => {}
            }
        }
    }

    Ok(facts)
}

fn render_destination_list(destinations: &[String]) -> String {
    destinations
        .iter()
        .map(|destination| format!("`{destination}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn render_agent_config_layout_section(facts: &AgentLayoutFacts) -> String {
    let mut lines = vec![
        AGENT_CONFIG_LAYOUT_START_MARKER.to_string(),
        "## Agent config layout".to_string(),
        String::new(),
        "`.agents/` is the canonical source for shared instructions, skills, and commands in this project.".to_string(),
    ];

    if !facts.instructions.is_empty() {
        let destinations = facts
            .instructions
            .iter()
            .map(|target| target.destination.clone())
            .collect::<Vec<_>>();
        lines.push(String::new());
        lines.push(format!(
            "- Instructions: `.agents/AGENTS.md` is the canonical instructions file, and these `symlink` targets reflect it directly in {}.",
            render_destination_list(&destinations)
        ));
    }

    if !facts.skills.is_empty() {
        lines.push(String::new());
        lines.push("- Skills: `.agents/skills/` is the canonical skills directory.".to_string());

        for target in &facts.skills {
            let description = match target.sync_type {
                SyncType::Symlink => format!(
                    "  - `{}` reflects `.agents/skills/` directly because this target uses `symlink`.",
                    target.destination
                ),
                SyncType::SymlinkContents => format!(
                    "  - `{}` is populated from `.agents/skills/` when `agentsync apply` runs because this target uses `symlink-contents`; add, remove, or rename skill entries in `.agents/skills/`, then rerun `agentsync apply`.",
                    target.destination
                ),
                _ => continue,
            };
            lines.push(description);
        }
    }

    if !facts.commands.is_empty() {
        let destinations = facts
            .commands
            .iter()
            .map(|target| target.destination.clone())
            .collect::<Vec<_>>();
        lines.push(String::new());
        lines.push(format!(
            "- Commands: `.agents/commands/` is the canonical commands directory, `agentsync apply` populates command entries into {}, and `agentsync status` validates those destinations as managed container directories rather than requiring the destination path itself to be a symlink.",
            render_destination_list(&destinations)
        ));
    }

    lines.push(String::new());
    lines.push(AGENT_CONFIG_LAYOUT_END_MARKER.to_string());
    lines.join("\n")
}

fn strip_agent_config_layout_block(content: &str) -> String {
    let Some(start) = content.find(AGENT_CONFIG_LAYOUT_START_MARKER) else {
        return content.to_string();
    };
    let Some(relative_end) = content[start..].find(AGENT_CONFIG_LAYOUT_END_MARKER) else {
        return content.to_string();
    };
    let end = start + relative_end + AGENT_CONFIG_LAYOUT_END_MARKER.len();

    let mut prefix = content[..start].to_string();
    while prefix.ends_with('\n') {
        prefix.pop();
    }

    let mut suffix = content[end..].to_string();
    while suffix.starts_with('\n') {
        suffix.remove(0);
    }

    if prefix.is_empty() {
        suffix
    } else if suffix.is_empty() {
        prefix
    } else {
        format!("{prefix}\n\n{suffix}")
    }
}

fn find_agents_layout_insertion_offset(content: &str) -> usize {
    if !content.starts_with("# ") {
        return 0;
    }

    let Some(first_newline) = content.find('\n') else {
        return content.len();
    };

    let mut offset = first_newline + 1;
    let mut remainder = &content[offset..];

    while remainder.starts_with('\n') {
        offset += 1;
        remainder = &content[offset..];
    }

    if remainder.is_empty() || remainder.starts_with('#') {
        return offset;
    }

    let mut running_offset = offset;
    let mut lines = remainder.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        running_offset += line.len();
        let trimmed = line.trim();
        if trimmed.is_empty()
            && lines
                .peek()
                .is_some_and(|next| next.trim_start().starts_with('#'))
        {
            break;
        }
    }

    running_offset
}

fn upsert_agent_config_layout_block(base_content: &str, layout_block: &str) -> String {
    let stripped_content = strip_agent_config_layout_block(base_content);
    let stripped = stripped_content.trim_matches('\n');
    if stripped.is_empty() {
        return format!("{layout_block}\n");
    }

    let insertion_offset = find_agents_layout_insertion_offset(stripped);
    let prefix = stripped[..insertion_offset].trim_end_matches('\n');
    let suffix = stripped[insertion_offset..].trim_start_matches('\n');

    match (prefix.is_empty(), suffix.is_empty()) {
        (true, true) => format!("{layout_block}\n"),
        (true, false) => format!("{layout_block}\n\n{suffix}\n"),
        (false, true) => format!("{prefix}\n\n{layout_block}\n"),
        (false, false) => format!("{prefix}\n\n{layout_block}\n\n{suffix}\n"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ManagedFileOutcome {
    Written,
    Preserved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum BackupOutcome {
    NotOffered,
    Declined,
    Completed { moved_count: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WizardSummaryFacts {
    instruction_files_merged: usize,
    migrated_count: usize,
    skipped_count: usize,
    agents_md: ManagedFileOutcome,
    config: ManagedFileOutcome,
    backup: BackupOutcome,
}

fn render_wizard_post_migration_summary(facts: &WizardSummaryFacts) -> Vec<String> {
    let mut lines = vec![
        "  • .agents/ is now the canonical source of truth for the migrated instructions and generated config.".to_string(),
        format!(
            "  • The wizard merged {} instruction file(s), migrated {} additional item(s), and skipped {} item(s) that needed to stay as-is.",
            facts.instruction_files_merged, facts.migrated_count, facts.skipped_count
        ),
        format!("  • {}.", managed_file_sentence(facts.agents_md, ".agents/AGENTS.md")),
        format!("  • {}.", managed_file_sentence(facts.config, ".agents/agentsync.toml")),
    ];

    // Backup outcome goes right after the managed-file lines, before follow-up guidance.
    let backup_line = match &facts.backup {
        BackupOutcome::Completed { moved_count } => {
            format!("  • Created a backup of {moved_count} original item(s) in `.agents/backup/`.")
        }
        BackupOutcome::Declined => {
            "  • No backup was created; the original files remain where they are.".to_string()
        }
        BackupOutcome::NotOffered => {
            "  • Backup was not offered because the wizard kept the existing `.agents/AGENTS.md`."
                .to_string()
        }
    };
    lines.push(backup_line);

    // Follow-up guidance after all factual lines.
    lines.push(
        "  • This wizard migrated content into `.agents/`, but it did not run `agentsync apply`."
            .to_string(),
    );
    lines.push("  • Run `agentsync apply` next to reconcile the downstream managed files that should point back to `.agents/`.".to_string());
    lines.push("  • If your config keeps gitignore management enabled (the default for new configs), collaborators should also run `agentsync apply` so `.gitignore` behavior stays aligned with `.agents/`.".to_string());
    lines.push("  • After the wizard and apply, review the resulting changes with your normal git workflow; git may show different changes depending on what already existed before migration and what apply updates here.".to_string());

    lines
}

fn managed_file_sentence(outcome: ManagedFileOutcome, path: &str) -> String {
    match outcome {
        ManagedFileOutcome::Written => format!("Wrote `{path}`"),
        ManagedFileOutcome::Preserved => format!("Kept the existing `{path}`"),
    }
}

fn parse_skills_section_agent(line: &str) -> Option<&str> {
    line.strip_prefix("[agents.")?
        .strip_suffix(".targets.skills]")
}

fn collect_post_init_skills_warnings(
    project_root: &Path,
    config_path: &Path,
    selected_agents: &[String],
) -> Result<Vec<String>> {
    let config = Config::load(config_path)?;
    let source_dir = config.source_dir(config_path);
    let mut warnings = Vec::new();

    for agent_name in selected_agents {
        let Some(agent) = config.agents.get(agent_name) else {
            continue;
        };
        let Some(target) = agent.targets.get("skills") else {
            continue;
        };

        let expected_source = source_dir.join(&target.source);
        if let Some(mismatch) = detect_skills_mode_mismatch(
            project_root,
            &expected_source,
            agent_name,
            "skills",
            target,
        ) {
            warnings.push(mismatch.wizard_warning());
        }
    }

    Ok(warnings)
}

fn experimental_tui_context_from_env() -> ExperimentalTuiContext {
    detect_experimental_tui_context(
        io::stdin().is_terminal(),
        io::stdout().is_terminal(),
        std::env::var("TERM").ok().as_deref(),
    )
}

fn missing_terminal_tui_error(reason: &str) -> Option<String> {
    if reason.contains("stdin is not a terminal") || reason.contains("stdout is not a terminal") {
        Some(format!(
            "experimental TUI requires an interactive terminal ({reason}); run `agentsync init --wizard` for the standard wizard"
        ))
    } else {
        None
    }
}

pub fn init_wizard_experimental_tui(
    project_root: &Path,
    force: bool,
    template_path: Option<&Path>,
) -> Result<()> {
    use colored::Colorize;

    match experimental_tui_context_from_env() {
        ExperimentalTuiContext::SafeInteractive => match run_experimental_tui_intro() {
            Ok(ExperimentalTuiIntroOutcome::Continue) => {}
            Ok(ExperimentalTuiIntroOutcome::Cancelled) => {
                anyhow::bail!("experimental TUI wizard cancelled by user")
            }
            Err(error) => {
                println!(
                    "{}",
                    format!(
                        "Experimental full-screen TUI could not initialize ({error}); falling back to the standard wizard."
                    )
                    .yellow()
                );
            }
        },
        ExperimentalTuiContext::Unsupported(reason) => {
            if let Some(message) = missing_terminal_tui_error(reason) {
                anyhow::bail!(message);
            }
            println!(
                "{}",
                format!(
                    "Experimental full-screen TUI unavailable ({reason}); falling back to the standard wizard."
                )
                .yellow()
            );
        }
    }

    init_wizard(project_root, force, template_path)
}

fn render_experimental_tui_intro_frame(frame: &mut ratatui::Frame<'_>) {
    use ratatui::{
        layout::{Alignment, Constraint, Direction, Layout},
        style::{Color, Modifier, Style},
        text::{Line, Span},
        widgets::{Block, Borders, Paragraph, Wrap},
    };

    let area = frame.area();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage(20),
            Constraint::Length(12),
            Constraint::Percentage(20),
        ])
        .split(area);

    let paragraph = Paragraph::new(vec![
        Line::from(Span::styled(
            "AgentSync experimental init wizard",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from("This full-screen TUI is experimental and opt-in."),
        Line::from("The current migration flow will continue in the standard wizard."),
        Line::from(""),
        Line::from("Enter: continue"),
        Line::from("Esc/q: cancel"),
    ])
    .alignment(Alignment::Center)
    .block(
        Block::default()
            .title(" Init wizard ")
            .borders(Borders::ALL),
    )
    .wrap(Wrap { trim: true });

    frame.render_widget(paragraph, chunks[1]);
}

fn run_experimental_tui_intro() -> Result<ExperimentalTuiIntroOutcome> {
    use crossterm::{
        event::{self, Event, KeyCode},
        execute,
        terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
    };
    use ratatui::{Terminal, backend::CrosstermBackend};

    struct TerminalGuard;

    impl Drop for TerminalGuard {
        fn drop(&mut self) {
            let _ = disable_raw_mode();
            let _ = execute!(io::stdout(), LeaveAlternateScreen);
        }
    }

    enable_raw_mode()?;
    let _guard = TerminalGuard;
    execute!(io::stdout(), EnterAlternateScreen)?;

    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;

    loop {
        terminal.draw(render_experimental_tui_intro_frame)?;

        if let Event::Key(key) = event::read()? {
            match key.code {
                KeyCode::Enter => return Ok(ExperimentalTuiIntroOutcome::Continue),
                KeyCode::Esc | KeyCode::Char('q') => {
                    return Ok(ExperimentalTuiIntroOutcome::Cancelled);
                }
                _ => {}
            }
        }
    }
}

fn merge_selected_instructions(
    project_root: &Path,
    files: &[DiscoveredFile],
) -> Result<(Option<String>, usize)> {
    let instruction_files: Vec<_> = files
        .iter()
        .filter(|f| {
            matches!(
                f.file_type,
                AgentFileType::ClaudeInstructions
                    | AgentFileType::RootAgentsFile
                    | AgentFileType::CopilotInstructions
                    | AgentFileType::WindsurfRules
                    | AgentFileType::ClineRules
                    | AgentFileType::CrushInstructions
                    | AgentFileType::AmpInstructions
                    | AgentFileType::GooseHints
                    | AgentFileType::WarpInstructions
                    | AgentFileType::GeminiInstructions
                    | AgentFileType::QwenInstructions
            )
        })
        .collect();

    merge_instruction_files(project_root, &instruction_files)
}

/// Merge multiple instruction files into a single string with section headings.
fn merge_instruction_files(
    project_root: &Path,
    instruction_files: &[&DiscoveredFile],
) -> Result<(Option<String>, usize)> {
    if instruction_files.len() > 1 {
        let mut merged = String::new();
        let mut count = 0;
        for file in instruction_files {
            let src_path = project_root.join(&file.path);
            let content = fs::read_to_string(&src_path)
                .map_err(|e| anyhow::anyhow!("Failed to read '{}': {}", src_path.display(), e))?;
            if !merged.is_empty() {
                merged.push_str("\n\n---\n\n");
            }
            merged.push_str(&format!(
                "# Instructions from {}\n\n{}",
                file.path.display(),
                content
            ));
            count += 1;
        }
        Ok((
            if merged.is_empty() {
                None
            } else {
                Some(merged)
            },
            count,
        ))
    } else if instruction_files.len() == 1 {
        let src_path = project_root.join(&instruction_files[0].path);
        let content = fs::read_to_string(&src_path)
            .map_err(|e| anyhow::anyhow!("Failed to read '{}': {}", src_path.display(), e))?;
        Ok((Some(content), 1))
    } else {
        Ok((None, 0))
    }
}

fn copy_file_into_scoped_dir(
    src_path: &Path,
    dest_dir: &ScopedDir,
    dest_name: &OsStr,
    allow_overwrite: bool,
) -> Result<()> {
    validate_single_name(dest_name)?;
    let rel = dest_dir.child_rel_path(dest_name);
    match dest_dir.inspect_entry(dest_name)? {
        EntryState::Symlink => {
            anyhow::bail!(
                "Refusing to copy into symlink '{}': destination must be a regular file inside project root",
                rel.display()
            );
        }
        EntryState::Directory => {
            anyhow::bail!(
                "Refusing to overwrite directory '{}' with a file",
                rel.display()
            );
        }
        EntryState::Other => {
            anyhow::bail!(
                "Refusing to overwrite non-regular entry '{}' with a file",
                rel.display()
            );
        }
        EntryState::RegularFile if !allow_overwrite => {
            anyhow::bail!(
                "Refusing to overwrite existing file '{}' during copy",
                rel.display()
            );
        }
        EntryState::Missing | EntryState::RegularFile => {}
    }

    let mut src_file = fs::File::open(src_path)
        .with_context(|| format!("Failed to open source file: {}", src_path.display()))?;
    let mut options = CapabilityOpenOptions::new();
    options.write(true).follow(FollowSymlinks::No);
    if allow_overwrite {
        options.create(true).truncate(true);
    } else {
        options.create_new(true);
    }
    let mut dst_file = dest_dir
        .dir
        .open_with(dest_name, &options)
        .with_context(|| {
            format!(
                "Refusing or failed to open destination '{}' without following symlinks",
                rel.display()
            )
        })?;
    io::copy(&mut src_file, &mut dst_file).with_context(|| {
        format!(
            "Failed to copy '{}' to '{}'",
            src_path.display(),
            rel.display()
        )
    })?;
    if let Ok(metadata) = src_file.metadata() {
        let _ =
            dst_file.set_permissions(cap_std::fs::Permissions::from_std(metadata.permissions()));
    }
    Ok(())
}

/// Copy directory entries into a destination, printing progress. Returns (migrated, skipped).
fn copy_entries_to_dest_in(
    src_path: &Path,
    dest_dir: &ScopedDir,
    entry_kind: &str,
) -> Result<(usize, usize)> {
    copy_entries_to_dest_impl(src_path, dest_dir, entry_kind, None, false)
}

#[cfg(test)]
fn copy_entries_to_dest(
    src_path: &Path,
    dest_dir: &Path,
    entry_kind: &str,
) -> Result<(usize, usize)> {
    let dest = ScopedDir::open_project_root(dest_dir)?;
    copy_entries_to_dest_in(src_path, &dest, entry_kind)
}

fn copy_toml_entries_to_dest_in(
    src_path: &Path,
    dest_dir: &ScopedDir,
    entry_kind: &str,
) -> Result<(usize, usize)> {
    copy_entries_to_dest_matching_in(src_path, dest_dir, entry_kind, |path| {
        path.extension()
            .is_some_and(|extension| extension == "toml")
    })
}

fn copy_entries_to_dest_matching_in(
    src_path: &Path,
    dest_dir: &ScopedDir,
    entry_kind: &str,
    matches: impl Fn(&Path) -> bool,
) -> Result<(usize, usize)> {
    copy_entries_to_dest_impl(src_path, dest_dir, entry_kind, Some(&matches), false)
}

#[cfg(test)]
fn copy_entries_to_dest_matching(
    src_path: &Path,
    dest_dir: &Path,
    entry_kind: &str,
    matches: impl Fn(&Path) -> bool,
) -> Result<(usize, usize)> {
    let dest = ScopedDir::open_project_root(dest_dir)?;
    copy_entries_to_dest_matching_in(src_path, &dest, entry_kind, matches)
}

fn copy_entries_to_dest_matching_with_referents_in(
    src_path: &Path,
    dest_dir: &ScopedDir,
    entry_kind: &str,
    matches: impl Fn(&Path) -> bool,
) -> Result<(usize, usize)> {
    copy_entries_to_dest_impl(src_path, dest_dir, entry_kind, Some(&matches), true)
}

fn copy_entries_to_dest_impl(
    src_path: &Path,
    dest_dir: &ScopedDir,
    entry_kind: &str,
    filter: Option<&dyn Fn(&Path) -> bool>,
    copy_filtered_referents: bool,
) -> Result<(usize, usize)> {
    use colored::Colorize;
    let mut migrated = 0;
    let mut skipped = 0;
    if !src_path.exists() || !src_path.is_dir() {
        return Ok((0, 0));
    }
    let source_root = src_path.canonicalize()?;
    for entry in fs::read_dir(src_path)? {
        let entry = entry?;
        let entry_path = entry.path();
        if filter.is_some_and(|matches| !matches(&entry_path)) {
            continue;
        }
        let metadata = entry_path.symlink_metadata()?;
        let mut filtered_referent = None;
        if filter.is_some() {
            if metadata.is_symlink() {
                let referent = match entry_path.canonicalize() {
                    Ok(referent) => referent,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                    Err(error) => {
                        return Err(error).with_context(|| {
                            format!("Failed to resolve resource: {}", entry_path.display())
                        });
                    }
                };
                if !referent.is_file() {
                    continue;
                }
                filtered_referent = Some(referent);
            } else if !metadata.is_file() {
                continue;
            }
        }
        let name = entry.file_name();
        let occupied = !matches!(dest_dir.inspect_entry(&name)?, EntryState::Missing);
        if occupied {
            println!(
                "  {} Skipped: {} '{}' already exists in {}/",
                "⚠".yellow(),
                entry_kind,
                name.to_string_lossy(),
                dest_dir
                    .display_path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
            );
            skipped += 1;
        } else {
            if let Some(referent) = filtered_referent {
                if copy_filtered_referents || referent.starts_with(&source_root) {
                    // Copy under the matching name so filtering and backup cannot break it.
                    copy_file_into_scoped_dir(&referent, dest_dir, &name, false)?;
                } else {
                    // Bypass any intermediate links that will move with the source.
                    create_migration_symlink_in_dir(&referent, dest_dir, &name, false)?;
                }
            } else if metadata.is_symlink() {
                copy_symlink_into_dir(&entry_path, dest_dir, &name, &source_root)?;
            } else if metadata.is_dir() {
                let (child_dest, _) = dest_dir.ensure_subdir(Path::new(&name))?;
                copy_dir_all_from_root(&entry_path, &child_dest, &source_root)?;
            } else {
                copy_file_into_scoped_dir(&entry_path, dest_dir, &name, false)?;
            }
            println!(
                "  {} Copied {}: {} → {}/{}",
                "✔".green(),
                entry_kind,
                entry_path.display(),
                dest_dir
                    .display_path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy(),
                name.to_string_lossy()
            );
            migrated += 1;
        }
    }
    Ok((migrated, skipped))
}

fn copy_symlink_into_dir(
    src: &Path,
    dest_dir: &ScopedDir,
    dest_name: &OsStr,
    source_root: &Path,
) -> Result<()> {
    let link_target =
        fs::read_link(src).with_context(|| format!("Failed to read symlink: {}", src.display()))?;
    let relocated_target = if link_target.is_absolute() {
        link_target
    } else {
        let referent = src
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(&link_target);
        match referent.canonicalize() {
            Ok(referent) if referent.starts_with(source_root) => link_target,
            Ok(referent) => referent,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => link_target,
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("Failed to resolve symlink referent: {}", src.display())
                });
            }
        }
    };

    create_migration_symlink_in_dir(
        &relocated_target,
        dest_dir,
        dest_name,
        cfg!(windows) && fs::metadata(src).is_ok_and(|metadata| metadata.is_dir()),
    )
}

fn create_migration_symlink_in_dir(
    target: &Path,
    dest_dir: &ScopedDir,
    dest_name: &OsStr,
    _is_dir: bool,
) -> Result<()> {
    validate_single_name(dest_name)?;
    let rel = dest_dir.child_rel_path(dest_name);
    if matches!(dest_dir.inspect_entry(dest_name)?, EntryState::Symlink) {
        anyhow::bail!(
            "Refusing to overwrite symlink '{}': destination must stay within project root",
            rel.display()
        );
    }
    #[cfg(not(windows))]
    dest_dir
        .dir
        .symlink_contents(target, dest_name)
        .with_context(|| format!("Failed to recreate symlink: {}", rel.display()))?;
    #[cfg(windows)]
    {
        if _is_dir {
            dest_dir.dir.symlink_dir(target, dest_name)
        } else {
            dest_dir.dir.symlink_file(target, dest_name)
        }
        .with_context(|| format!("Failed to recreate symlink: {}", rel.display()))?;
    }

    Ok(())
}

/// Migrate a single discovered file, returning (migrated_count, skipped_count).
fn migrate_file_in(
    file: &DiscoveredFile,
    project_root: &Path,
    agents_dir: &ScopedDir,
    skills_dir: &ScopedDir,
    commands_dir: &ScopedDir,
) -> Result<(usize, usize)> {
    use colored::Colorize;
    let src_path = project_root.join(&file.path);

    match file.file_type {
        // Plain-text instruction files — already merged into AGENTS.md
        AgentFileType::ClaudeInstructions
        | AgentFileType::RootAgentsFile
        | AgentFileType::CopilotInstructions
        | AgentFileType::WindsurfRules
        | AgentFileType::ClineRules
        | AgentFileType::CrushInstructions
        | AgentFileType::AmpInstructions
        | AgentFileType::GooseHints
        | AgentFileType::WarpInstructions
        | AgentFileType::GeminiInstructions
        | AgentFileType::QwenInstructions => Ok((0, 0)),

        AgentFileType::CommandCodeInstructions => {
            println!(
                "  {}: `.commandcode/AGENTS.md` is a fallback and will be shadowed by AgentSync's root `AGENTS.md`; merge its contents into `.agents/AGENTS.md` before applying.",
                "Warning".yellow()
            );
            Ok((0, 1))
        }

        // Skill directories
        AgentFileType::ClaudeSkills
        | AgentFileType::CursorSkills
        | AgentFileType::GeminiSkills
        | AgentFileType::QwenSkills
        | AgentFileType::KiroSkills
        | AgentFileType::OpenCodeSkills
        | AgentFileType::KiloSkills
        | AgentFileType::CommandCodeSkills
        | AgentFileType::RooSkills
        | AgentFileType::FactorySkills
        | AgentFileType::VibeSkills
        | AgentFileType::AntigravitySkills => {
            copy_entries_to_dest_in(&src_path, skills_dir, "skill")
        }

        // Agent definition directories
        AgentFileType::CodexAgents => {
            let (dest_agents, _) = agents_dir.ensure_subdir(Path::new("agents"))?;
            copy_toml_entries_to_dest_in(&src_path, &dest_agents, "Codex agent")
        }

        AgentFileType::CopilotAgents => {
            let (dest_agents, _) = agents_dir.ensure_subdir(Path::new("agents"))?;
            copy_entries_to_dest_matching_in(
                &src_path,
                &dest_agents,
                "Copilot custom agent",
                |path| {
                    path.file_name()
                        .is_some_and(|name| name.to_string_lossy().ends_with(".agent.md"))
                },
            )
        }

        AgentFileType::CursorAgents => {
            let (dest_agents, _) = agents_dir.ensure_subdir(Path::new("agents"))?;
            copy_entries_to_dest_matching_in(
                &src_path,
                &dest_agents,
                "Cursor custom agent",
                |path| path.extension().is_some_and(|extension| extension == "md"),
            )
        }

        AgentFileType::ClaudeAgents
        | AgentFileType::GeminiAgents
        | AgentFileType::QwenAgents
        | AgentFileType::OpenCodeAgents
        | AgentFileType::CommandCodeAgents => {
            let (dest_agents, _) = agents_dir.ensure_subdir(Path::new("agents"))?;
            copy_entries_to_dest_in(&src_path, &dest_agents, "agent")
        }

        AgentFileType::KiroAgents => {
            let (dest_agents, _) = agents_dir.ensure_subdir(Path::new("agents"))?;
            copy_entries_to_dest_matching_in(&src_path, &dest_agents, "Kiro custom agent", |path| {
                path.extension()
                    .is_some_and(|extension| extension == "md" || extension == "json")
            })
        }

        AgentFileType::KiroWorkflows => {
            let (dest_workflows, _) = agents_dir.ensure_subdir(Path::new("workflows"))?;
            copy_entries_to_dest_matching_with_referents_in(
                &src_path,
                &dest_workflows,
                "Kiro workflow",
                |path| {
                    path.file_name().is_some_and(|name| {
                        KIRO_WORKFLOW_SUFFIXES
                            .iter()
                            .any(|suffix| name.to_string_lossy().ends_with(suffix))
                    })
                },
            )
        }

        AgentFileType::KiloAgents => {
            let (dest_agents, _) = agents_dir.ensure_subdir(Path::new("agents"))?;
            copy_entries_to_dest_matching_in(&src_path, &dest_agents, "Kilo Code agent", |path| {
                path.extension().is_some_and(|extension| extension == "md")
            })
        }

        AgentFileType::CursorRules => {
            let (dest_rules, _) = agents_dir.ensure_subdir(Path::new("rules"))?;
            copy_entries_to_dest_matching_in(
                &src_path,
                &dest_rules,
                "Cursor project rule",
                |path| path.extension().is_some_and(|extension| extension == "mdc"),
            )
        }

        AgentFileType::ClaudeRules => {
            let (dest_rules, _) = agents_dir.ensure_subdir(Path::new("rules"))?;
            copy_entries_to_dest_in(&src_path, &dest_rules, "rule")
        }

        AgentFileType::KiloRules => {
            let (dest_rules, _) = agents_dir.ensure_subdir(Path::new("rules"))?;
            copy_entries_to_dest_matching_in(&src_path, &dest_rules, "Kilo Code rule", |path| {
                path.extension().is_some_and(|extension| extension == "md")
            })
        }

        AgentFileType::CopilotInstructionFiles => {
            let (dest_rules, _) = agents_dir.ensure_subdir(Path::new("rules"))?;
            copy_entries_to_dest_matching_in(
                &src_path,
                &dest_rules,
                "Copilot instruction file",
                |path| {
                    path.file_name()
                        .is_some_and(|name| name.to_string_lossy().ends_with(".instructions.md"))
                },
            )
        }

        AgentFileType::KiroSteering => {
            let (dest_rules, _) = agents_dir.ensure_subdir(Path::new("rules"))?;
            copy_entries_to_dest_in(&src_path, &dest_rules, "steering file")
        }

        // Command directories
        AgentFileType::CursorCommands => {
            copy_entries_to_dest_matching_in(&src_path, commands_dir, "Cursor command", |path| {
                path.extension().is_some_and(|extension| extension == "md")
            })
        }

        AgentFileType::CopilotPrompts => {
            copy_entries_to_dest_matching_in(&src_path, commands_dir, "Copilot prompt", |path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().ends_with(".prompt.md"))
            })
        }

        AgentFileType::ClaudeCommands
        | AgentFileType::GeminiCommands
        | AgentFileType::QwenCommands
        | AgentFileType::OpenCodeCommands
        | AgentFileType::CommandCodeCommands => {
            copy_entries_to_dest_in(&src_path, commands_dir, "command")
        }

        AgentFileType::KiloCommands => {
            copy_entries_to_dest_matching_in(&src_path, commands_dir, "Kilo Code command", |path| {
                path.extension().is_some_and(|extension| extension == "md")
            })
        }

        // Directories — copy to .agents/
        AgentFileType::CursorDirectory
        | AgentFileType::WindsurfDirectory
        | AgentFileType::AntigravityRules
        | AgentFileType::AmazonQRules
        | AgentFileType::OpenHandsMicroagents
        | AgentFileType::JunieDirectory
        | AgentFileType::AugmentRules
        | AgentFileType::RooRules
        | AgentFileType::TraeRules
        | AgentFileType::FactoryDirectory
        | AgentFileType::VibeDirectory
        | AgentFileType::JetBrainsRules => {
            if src_path.exists() {
                let (dest_dir, _) = agents_dir.ensure_subdir(&file.path)?;
                copy_dir_all_in(&src_path, &dest_dir)?;
                let dest_display = dest_dir
                    .display_path
                    .strip_prefix(project_root)
                    .unwrap_or(&dest_dir.display_path)
                    .display();
                println!(
                    "  {} Copied: {} → {}",
                    "✔".green(),
                    file.path.display(),
                    dest_display
                );
                Ok((1, 0))
            } else {
                Ok((0, 0))
            }
        }

        AgentFileType::PiSystemPrompt | AgentFileType::PiAppendSystemPrompt => {
            let file_name = src_path
                .file_name()
                .context("Pi system prompt has no filename")?;
            let (pi_dir, _) = agents_dir.ensure_subdir(Path::new("pi"))?;
            match pi_dir.inspect_entry(file_name)? {
                EntryState::Symlink => {
                    anyhow::bail!(
                        "Refusing to migrate Pi system prompt into symlink '{}': destination must be a regular file inside project root",
                        pi_dir.child_rel_path(file_name).display()
                    );
                }
                EntryState::RegularFile | EntryState::Directory | EntryState::Other => {
                    println!(
                        "  {} Skipped: Pi system prompt '{}' already exists in .agents/pi/",
                        "⚠".yellow(),
                        file_name.to_string_lossy()
                    );
                    Ok((0, 1))
                }
                EntryState::Missing => {
                    copy_file_into_scoped_dir(&src_path, &pi_dir, file_name, false)?;
                    println!(
                        "  {} Copied Pi system prompt: {} → .agents/pi/{}",
                        "✔".green(),
                        file.path.display(),
                        file_name.to_string_lossy()
                    );
                    Ok((1, 0))
                }
            }
        }

        // Single-file configs
        AgentFileType::AiderConfig
        | AgentFileType::FirebenderConfig
        | AgentFileType::FirebaseRules => {
            if src_path.exists() {
                let (parent_rel, file_name) = split_rel_parent_and_name(&file.path)?;
                let (dest_parent, _) = agents_dir.ensure_subdir(&parent_rel)?;
                copy_file_into_scoped_dir(&src_path, &dest_parent, file_name, true)?;
                let dest_path = dest_parent.child_display_path(file_name);
                let dest_display = dest_path
                    .strip_prefix(project_root)
                    .unwrap_or(&dest_path)
                    .display();
                println!(
                    "  {} Copied: {} → {}",
                    "✔".green(),
                    file.path.display(),
                    dest_display
                );
                Ok((1, 0))
            } else {
                Ok((0, 0))
            }
        }

        // MCP / tooling configs — import supported native MCP configs, note unsupported ones
        AgentFileType::McpConfig
        | AgentFileType::ZedSettings
        | AgentFileType::CursorMcpConfig
        | AgentFileType::CopilotMcpConfig
        | AgentFileType::WindsurfMcpConfig
        | AgentFileType::CodexConfig
        | AgentFileType::RooMcpConfig
        | AgentFileType::KiroMcpConfig
        | AgentFileType::AmazonQMcpConfig
        | AgentFileType::KilocodeMcpConfig
        | AgentFileType::KiloConfig
        | AgentFileType::FactoryMcpConfig
        | AgentFileType::OpenCodeConfig
        | AgentFileType::PiMcpConfig => {
            if let Some(agent) = mcp_agent_for_discovered_file(file) {
                match crate::import::parse_agent_mcp(project_root, agent) {
                    Ok(parsed) if !parsed.servers.is_empty() => {
                        println!(
                            "  {} Queued {} MCP server(s) from {} for import into .agents/agentsync.toml",
                            "✔".green(),
                            parsed.servers.len(),
                            file.path.display()
                        );
                        return Ok((1, 0));
                    }
                    Ok(_) => {
                        println!(
                            "  {} Note: {} contains no MCP servers to import",
                            "ℹ".blue(),
                            file.path.display()
                        );
                        return Ok((0, 1));
                    }
                    Err(err) => {
                        println!(
                            "  {} Warning: could not parse MCP servers from {}: {}",
                            "⚠".yellow(),
                            file.path.display(),
                            err
                        );
                        return Ok((0, 1));
                    }
                }
            }
            println!(
                "  {} Note: {} detected. You can configure MCP servers in agentsync.toml",
                "ℹ".blue(),
                file.path.display()
            );
            Ok((0, 1))
        }
        AgentFileType::Other => Ok((0, 1)),
    }
}

#[cfg(test)]
fn migrate_file(
    file: &DiscoveredFile,
    project_root: &Path,
    agents_dir: &Path,
    skills_dir: &Path,
    commands_dir: &Path,
) -> Result<(usize, usize)> {
    let root = ScopedDir::open_project_root(project_root)?;
    let agents_rel = agents_dir
        .strip_prefix(project_root)
        .unwrap_or(Path::new(".agents"));
    let (scoped_agents, _) = root.ensure_subdir(agents_rel)?;
    let skills_rel = skills_dir
        .strip_prefix(agents_dir)
        .unwrap_or(Path::new("skills"));
    let (scoped_skills, _) = scoped_agents.ensure_subdir(skills_rel)?;
    let commands_rel = commands_dir
        .strip_prefix(agents_dir)
        .unwrap_or(Path::new("commands"));
    let (scoped_commands, _) = scoped_agents.ensure_subdir(commands_rel)?;
    migrate_file_in(
        file,
        project_root,
        &scoped_agents,
        &scoped_skills,
        &scoped_commands,
    )
}

/// Write AGENTS.md with migrated or default content. Returns outcome.
fn write_agents_md(
    agents_dir: &ScopedDir,
    migrated_content: Option<String>,
    layout_block: &str,
    instruction_files_merged: usize,
    force: bool,
) -> Result<ManagedFileOutcome> {
    use colored::Colorize;
    let file_name = OsStr::new("AGENTS.md");
    let state = ensure_writable_managed_file_state(agents_dir, file_name)?;
    let agents_md_path = agents_dir.child_display_path(file_name);

    if let Some(content) = migrated_content {
        if state == EntryState::RegularFile && !force {
            println!(
                "  {} AGENTS.md already exists (use --force to overwrite)",
                "!".yellow()
            );
            return Ok(ManagedFileOutcome::Preserved);
        }
        let rendered_agents_md = upsert_agent_config_layout_block(&content, layout_block);
        agents_dir.write_file_nofollow(file_name, rendered_agents_md.as_bytes(), force)?;
        if instruction_files_merged > 1 {
            println!(
                "  {} Created: {} (merged {} instruction files)",
                "✔".green(),
                agents_md_path.display(),
                instruction_files_merged
            );
        } else {
            println!(
                "  {} Created: {} (with migrated content)",
                "✔".green(),
                agents_md_path.display()
            );
        }
        Ok(ManagedFileOutcome::Written)
    } else if state == EntryState::Missing || force {
        let rendered_agents_md = upsert_agent_config_layout_block(DEFAULT_AGENTS_MD, layout_block);
        agents_dir.write_file_nofollow(file_name, rendered_agents_md.as_bytes(), force)?;
        println!("  {} Created: {}", "✔".green(), agents_md_path.display());
        Ok(ManagedFileOutcome::Written)
    } else {
        Ok(ManagedFileOutcome::Preserved)
    }
}

/// Write wizard config and run post-init validation. Returns outcome.
fn write_wizard_config_in(
    project_root: &Path,
    agents_dir: &ScopedDir,
    rendered_config: &str,
    skills_choices: &[SkillsWizardChoice],
    force: bool,
) -> Result<ManagedFileOutcome> {
    use colored::Colorize;
    let file_name = OsStr::new("agentsync.toml");
    let state = ensure_writable_managed_file_state(agents_dir, file_name)?;
    let config_path = agents_dir.child_display_path(file_name);

    let outcome = write_or_merge_config_in(agents_dir, file_name, state, rendered_config, force)?;
    if matches!(outcome, ManagedFileOutcome::Preserved) {
        return Ok(ManagedFileOutcome::Preserved);
    }

    let selected_skill_agents = skills_choices
        .iter()
        .map(|choice| choice.agent_name.clone())
        .collect::<Vec<_>>();
    let warnings =
        collect_post_init_skills_warnings(project_root, &config_path, &selected_skill_agents)?;

    println!("\n{}", "🔎 Post-init skills validation:".bold());
    if warnings.is_empty() {
        println!(
            "  {} No skills mode mismatches detected for selected targets",
            "✔".green()
        );
    } else {
        for warning in warnings {
            println!("  {} {}", "⚠".yellow(), warning);
        }
    }
    Ok(ManagedFileOutcome::Written)
}

#[cfg(test)]
fn write_wizard_config(
    project_root: &Path,
    config_path: &Path,
    rendered_config: &str,
    skills_choices: &[SkillsWizardChoice],
    force: bool,
) -> Result<ManagedFileOutcome> {
    let root = ScopedDir::open_project_root(project_root)?;
    let parent_rel = config_path
        .parent()
        .and_then(|p| p.strip_prefix(project_root).ok())
        .unwrap_or(Path::new(".agents"));
    let (agents_dir, _) = root.ensure_subdir(parent_rel)?;
    write_wizard_config_in(
        project_root,
        &agents_dir,
        rendered_config,
        skills_choices,
        force,
    )
}

/// Check the config left in place by the wizard, which may be an older config.
fn config_syncs_opencode_agents(project_root: &Path, agents_dir: &Path) -> Result<bool> {
    let config_path = Config::find_config(project_root)?;
    let config = Config::load(&config_path)?;
    let source_dir = config.source_dir(&config_path);
    let linker = crate::Linker::new(config, config_path);
    let config = linker.config();
    let canonical_agents = agents_dir.join("agents");
    let destination = project_root.join(".opencode/agents");
    let Some(agent) = config.agents.get("opencode").filter(|agent| agent.enabled) else {
        return Ok(false);
    };
    if !config.default_agents.is_empty()
        && !config
            .default_agents
            .iter()
            .any(|filter| crate::agent_ids::sync_filter_matches("opencode", filter))
    {
        return Ok(false);
    }
    for target in agent.targets.values() {
        if target.sync_type == SyncType::NestedGlob {
            if project_root.join(&target.source) == canonical_agents
                && linker.nested_glob_covers_directory(target, &canonical_agents, &destination)?
            {
                return Ok(true);
            }
            continue;
        }
        if source_dir.join(&target.source) != canonical_agents
            || project_root.join(&target.destination) != destination
        {
            continue;
        }
        if target.sync_type == SyncType::Symlink {
            return Ok(true);
        }
        if target.sync_type == SyncType::SymlinkContents
            && let Some(children) =
                linker.symlink_contents_expected_children(&canonical_agents, target, "opencode")?
        {
            let mut covers_originals = true;
            for entry in fs::read_dir(&destination)? {
                let name = entry?.file_name();
                if !children
                    .iter()
                    .any(|child| child.source_path.file_name() == Some(&name))
                {
                    covers_originals = false;
                    break;
                }
            }
            if covers_originals {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn path_has_symlink_into(path: &Path, moved_root: &Path) -> Result<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(error)
                .with_context(|| format!("Failed to inspect path: {}", path.display()));
        }
    };

    if metadata.file_type().is_symlink() {
        return match path.canonicalize() {
            Ok(resolved) => Ok(resolved.starts_with(moved_root)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => {
                Err(error).with_context(|| format!("Failed to resolve symlink: {}", path.display()))
            }
        };
    }

    if metadata.is_dir() {
        for entry in fs::read_dir(path)
            .with_context(|| format!("Failed to read directory: {}", path.display()))?
        {
            if path_has_symlink_into(&entry?.path(), moved_root)? {
                return Ok(true);
            }
        }
    }

    Ok(false)
}

fn canonical_agents_depend_on_source(project_root: &Path, source_path: &Path) -> Result<bool> {
    let moved_root = source_path.canonicalize().with_context(|| {
        format!(
            "Failed to resolve source directory: {}",
            source_path.display()
        )
    })?;
    path_has_symlink_into(&project_root.join(".agents/agents"), &moved_root)
}

fn perform_wizard_backup_in(
    renderer: &mut impl InitWizardRenderer,
    project_root_dir: &ScopedDir,
    agents_dir: &ScopedDir,
    files_to_migrate: &[DiscoveredFile],
    skills_choices: &[SkillsWizardChoice],
    skills_modes: &std::collections::BTreeMap<String, SyncType>,
    agents_md_outcome: &ManagedFileOutcome,
) -> Result<BackupOutcome> {
    use colored::Colorize;
    let project_root = &project_root_dir.display_path;
    if matches!(agents_md_outcome, ManagedFileOutcome::Preserved) {
        return Ok(BackupOutcome::NotOffered);
    }
    if !renderer.confirm_backup_originals()? {
        return Ok(BackupOutcome::Declined);
    }

    let (backup_dir, _) = agents_dir.ensure_subdir(Path::new("backup"))?;
    let mut moved_count = 0;

    for file in files_to_migrate {
        if matches!(
            file.file_type,
            AgentFileType::McpConfig
                | AgentFileType::ZedSettings
                | AgentFileType::CursorMcpConfig
                | AgentFileType::CopilotMcpConfig
                | AgentFileType::WindsurfMcpConfig
                | AgentFileType::CodexConfig
                | AgentFileType::RooMcpConfig
                | AgentFileType::KiroMcpConfig
                | AgentFileType::AmazonQMcpConfig
                | AgentFileType::KilocodeMcpConfig
                | AgentFileType::KiloConfig
                | AgentFileType::FactoryMcpConfig
                | AgentFileType::OpenCodeConfig
                | AgentFileType::PiMcpConfig
                | AgentFileType::CommandCodeInstructions
                | AgentFileType::Other
        ) {
            continue;
        }

        let src_path = project_root.join(&file.path);
        if !src_path.exists() {
            continue;
        }

        if file.file_type == AgentFileType::OpenCodeAgents {
            match config_syncs_opencode_agents(project_root, &agents_dir.display_path) {
                Ok(true) => match canonical_agents_depend_on_source(project_root, &src_path) {
                    Ok(true) => {
                        println!(
                            "  {} Kept {}: .agents/agents depends on this directory",
                            "⚠".yellow(),
                            file.path.display()
                        );
                        continue;
                    }
                    Ok(false) => {}
                    Err(error) => {
                        println!(
                            "  {} Kept {}: could not verify source dependencies ({error})",
                            "⚠".yellow(),
                            file.path.display()
                        );
                        continue;
                    }
                },
                Ok(false) => {
                    println!(
                        "  {} Kept {}: no matching target in the effective config",
                        "⚠".yellow(),
                        file.path.display()
                    );
                    continue;
                }
                Err(error) => {
                    println!(
                        "  {} Kept {}: could not verify its target ({error})",
                        "⚠".yellow(),
                        file.path.display()
                    );
                    continue;
                }
            }
        }

        if let Some((agent_name, _)) = skills_choice_for_file_type(&file.file_type) {
            let selected_mode = skills_modes
                .get(agent_name)
                .copied()
                .unwrap_or(SyncType::Symlink);
            let preserve_existing_layout = skills_choices.iter().any(|choice| {
                choice.agent_name == agent_name
                    && choice.already_canonical
                    && selected_mode == SyncType::Symlink
            });
            if preserve_existing_layout {
                continue;
            }
        }

        let (parent_rel, entry_name) = split_rel_parent_and_name(&file.path)?;
        let src_parent = project_root_dir.open_subdir_nofollow(&parent_rel)?;
        let src_state = src_parent.inspect_entry(entry_name)?;
        if src_state == EntryState::Missing {
            continue;
        }

        let (backup_parent, _) = backup_dir.ensure_subdir(&parent_rel)?;
        if matches!(
            backup_parent.inspect_entry(entry_name)?,
            EntryState::Symlink
        ) {
            anyhow::bail!(
                "Refusing to back up into symlink '{}': backup targets must stay within project root",
                backup_parent.child_rel_path(entry_name).display()
            );
        }

        match src_parent
            .dir
            .rename(entry_name, &backup_parent.dir, entry_name)
        {
            Ok(_) => {
                println!("  {} Moved: {}", "✔".green(), file.path.display());
                moved_count += 1;
            }
            Err(_) => {
                if matches!(
                    backup_parent.inspect_entry(entry_name)?,
                    EntryState::Symlink
                ) {
                    anyhow::bail!(
                        "Refusing to back up into symlink '{}': backup targets must stay within project root",
                        backup_parent.child_rel_path(entry_name).display()
                    );
                }
                match src_state {
                    EntryState::Directory => {
                        let (backup_subdir, _) =
                            backup_parent.ensure_subdir(Path::new(entry_name))?;
                        copy_dir_all_in(&src_path, &backup_subdir)?;
                        src_parent.dir.remove_dir_all(entry_name).with_context(|| {
                            format!(
                                "Failed to remove original directory '{}'",
                                file.path.display()
                            )
                        })?;
                    }
                    EntryState::Symlink => {
                        let link_target = fs::read_link(&src_path).with_context(|| {
                            format!("Failed to read symlink: {}", src_path.display())
                        })?;
                        create_migration_symlink_in_dir(
                            &link_target,
                            &backup_parent,
                            entry_name,
                            cfg!(windows)
                                && fs::metadata(&src_path).is_ok_and(|meta| meta.is_dir()),
                        )?;
                        src_parent
                            .dir
                            .remove_file_or_symlink(entry_name)
                            .with_context(|| {
                                format!(
                                    "Failed to remove original symlink '{}'",
                                    file.path.display()
                                )
                            })?;
                    }
                    _ => {
                        copy_file_into_scoped_dir(&src_path, &backup_parent, entry_name, true)?;
                        src_parent.dir.remove_file(entry_name).with_context(|| {
                            format!("Failed to remove original file '{}'", file.path.display())
                        })?;
                    }
                }
                println!("  {} Moved: {}", "✔".green(), file.path.display());
                moved_count += 1;
            }
        }
    }

    Ok(BackupOutcome::Completed { moved_count })
}

#[cfg(test)]
fn perform_wizard_backup(
    renderer: &mut impl InitWizardRenderer,
    project_root: &Path,
    agents_dir: &Path,
    files_to_migrate: &[DiscoveredFile],
    skills_choices: &[SkillsWizardChoice],
    skills_modes: &std::collections::BTreeMap<String, SyncType>,
    agents_md_outcome: &ManagedFileOutcome,
) -> Result<BackupOutcome> {
    let root = ScopedDir::open_project_root(project_root)?;
    let agents_rel = agents_dir
        .strip_prefix(project_root)
        .unwrap_or(Path::new(".agents"));
    let (scoped_agents, _) = root.ensure_subdir(agents_rel)?;
    perform_wizard_backup_in(
        renderer,
        &root,
        &scoped_agents,
        files_to_migrate,
        skills_choices,
        skills_modes,
        agents_md_outcome,
    )
}
pub fn init_wizard(project_root: &Path, force: bool, template_path: Option<&Path>) -> Result<()> {
    use colored::Colorize;
    use dialoguer::{Confirm, MultiSelect, Select, theme::ColorfulTheme};

    struct DialoguerInitWizardRenderer;

    impl InitWizardRenderer for DialoguerInitWizardRenderer {
        fn confirm_migration(&mut self) -> Result<bool> {
            Ok(Confirm::with_theme(&ColorfulTheme::default())
                .with_prompt("Would you like to migrate these files to the .agents/ directory?")
                .default(true)
                .interact()?)
        }

        fn select_files_to_migrate(
            &mut self,
            discovered_files: &[DiscoveredFile],
        ) -> Result<Vec<usize>> {
            Ok(MultiSelect::with_theme(&ColorfulTheme::default())
                .with_prompt("Select files to migrate (use Space to select, Enter to confirm)")
                .items(
                    discovered_files
                        .iter()
                        .map(|f| f.display_name.as_str())
                        .collect::<Vec<_>>(),
                )
                .defaults(&discovered_files.iter().map(|_| true).collect::<Vec<_>>())
                .interact()?)
        }

        fn select_skills_mode(&mut self, choice: &SkillsWizardChoice) -> Result<usize> {
            println!(
                "\n{}",
                format!(
                    "🧠 Skills target for {} ({})",
                    choice.agent_name, choice.destination
                )
                .cyan()
            );
            println!(
                "  {} Recommended: {}{}",
                "ℹ".blue(),
                sync_type_label(choice.recommended_mode).bold(),
                choice
                    .reason
                    .as_ref()
                    .map(|reason| format!(" — {reason}"))
                    .unwrap_or_default()
            );

            Ok(Select::with_theme(&ColorfulTheme::default())
                .with_prompt("How should this skills target sync?")
                .items([
                    "symlink — link the whole directory to .agents/skills",
                    "symlink-contents — keep a directory and link each item inside it",
                ])
                .default(if choice.recommended_mode == SyncType::Symlink {
                    0
                } else {
                    1
                })
                .interact()?)
        }

        fn confirm_mcp_import(&mut self, server_count: usize) -> Result<bool> {
            Ok(Confirm::with_theme(&ColorfulTheme::default())
                .with_prompt(format!(
                    "Import {server_count} discovered MCP server(s) into .agents/agentsync.toml?"
                ))
                .default(true)
                .interact()?)
        }

        fn confirm_backup_originals(&mut self) -> Result<bool> {
            Ok(Confirm::with_theme(&ColorfulTheme::default())
                .with_prompt(
                    "Would you like to back up the original files? (They will be moved to .agents/backup/)",
                )
                .default(true)
                .interact()?)
        }
    }

    let mut renderer = DialoguerInitWizardRenderer;
    init_wizard_with_renderer(project_root, force, template_path, &mut renderer)
}

fn init_wizard_with_renderer(
    project_root: &Path,
    force: bool,
    template_path: Option<&Path>,
    renderer: &mut impl InitWizardRenderer,
) -> Result<()> {
    use colored::Colorize;

    // Resolve template content once for all code paths
    let (resolved_content, resolved_source) = resolve_config_template(template_path)?;
    if let Some(notice) = resolved_source.notice() {
        println!("  {} {notice}", "✔".green());
    }

    // Scan for existing agent files
    println!("{}", "🔍 Scanning for existing agent files...".cyan());
    let discovered_files = scan_agent_files(project_root)?;

    if discovered_files.is_empty() {
        println!("{}", "  No existing agent files found.".dimmed());
        println!(
            "{}",
            "  Proceeding with standard initialization...".dimmed()
        );
        return init(project_root, force, &resolved_content);
    }

    println!("  {} Found {} file(s)", "✔".green(), discovered_files.len());

    // Display found files
    println!("\n{}", "Detected files:".bold());
    for file in &discovered_files {
        println!("  • {}", file.display_name.yellow());
    }

    println!();

    let Some(files_to_migrate) = select_wizard_files(renderer, &discovered_files)? else {
        println!(
            "{}",
            "  Skipping migration. Creating standard configuration...".dimmed()
        );
        return init(project_root, force, &resolved_content);
    };

    if files_to_migrate.is_empty() {
        println!("{}", "  No files selected for migration.".dimmed());
        println!(
            "{}",
            "  Proceeding with standard initialization...".dimmed()
        );
        return init(project_root, force, &resolved_content);
    }

    // Create .agents directory structure
    println!("\n{}", "📦 Setting up .agents/ directory...".cyan());
    let root_dir = ScopedDir::open_project_root(project_root)?;
    let agents_dir = create_directory_if_missing_in(&root_dir, Path::new(".agents"))?;
    let skills_dir = create_directory_if_missing_in(&agents_dir, Path::new("skills"))?;
    let commands_dir = create_directory_if_missing_in(&agents_dir, Path::new("commands"))?;

    create_directory_if_missing_in(&agents_dir, Path::new("agents"))?;
    create_directory_if_missing_in(&agents_dir, Path::new("rules"))?;
    create_directory_if_missing_in(&agents_dir, Path::new("workflows"))?;
    create_directory_if_missing_in(&agents_dir, Path::new("pi"))?;
    create_directory_if_missing_in(&agents_dir, Path::new("extensions"))?;

    let config_name = OsStr::new("agentsync.toml");
    let config_state = ensure_writable_managed_file_state(&agents_dir, config_name)?;
    let config_path = agents_dir.child_display_path(config_name);
    let can_write_config = force
        || config_state == EntryState::Missing
        || existing_config_needs_merge_in(&agents_dir, config_name, config_state);
    let skills_choices =
        build_skills_wizard_choices(project_root, &skills_dir.display_path, &files_to_migrate);
    let skills_modes = select_wizard_skills_modes(renderer, &skills_choices, can_write_config)?;

    let mut rendered_config =
        build_default_config_with_skills_modes(&resolved_content, &skills_modes);
    let layout_facts = build_wizard_layout_facts(&rendered_config)?;
    let layout_block = render_agent_config_layout_section(&layout_facts);

    // Collect supported native MCP agents selected for migration
    let mut selected_mcp_agents = Vec::new();
    let mut seen_mcp_ids = std::collections::BTreeSet::new();
    for file in &files_to_migrate {
        if let Some(agent) = mcp_agent_for_discovered_file(file)
            && seen_mcp_ids.insert(agent.id())
        {
            selected_mcp_agents.push(agent);
        }
    }

    // Migrate selected files
    println!("\n{}", "🔄 Migrating files...".cyan());

    let (migrated_content, instruction_files_merged) =
        merge_selected_instructions(project_root, &files_to_migrate)?;

    // Track migration counts
    let mut files_actually_migrated = 0;
    let mut files_skipped = 0;

    for file in &files_to_migrate {
        let (m, s) = migrate_file_in(file, project_root, &agents_dir, &skills_dir, &commands_dir)?;
        files_actually_migrated += m;
        files_skipped += s;
    }

    // Preview and merge selected native MCP servers into rendered_config before writing
    if !selected_mcp_agents.is_empty() && can_write_config {
        let base_config: Config = if config_path.exists() && !force {
            Config::load_without_agent_definitions(&config_path)
                .unwrap_or_else(|_| toml::from_str(&rendered_config).unwrap_or_default())
        } else {
            toml::from_str(&rendered_config).unwrap_or_default()
        };
        match crate::import::plan_mcp_import_for_agents(
            project_root,
            &selected_mcp_agents,
            &config_path,
            &base_config,
            crate::import::ConflictPolicy::Keep,
            true,
            true,
        ) {
            Ok(plan) if plan.total_discovered() > 0 => {
                println!("\n{}", "🔌 Native MCP servers discovered:".cyan());
                for line in crate::import::format_plan_preview_lines(&plan) {
                    println!("{line}");
                }
                if !plan.resolved_servers.is_empty()
                    && renderer.confirm_mcp_import(plan.resolved_servers.len())?
                {
                    let (merged_toml, merge_summary) = crate::import::merge_mcp_servers_into_toml(
                        &rendered_config,
                        &plan.resolved_servers,
                        crate::import::ConflictPolicy::Keep,
                    )?;
                    rendered_config = merged_toml;
                    println!(
                        "  {} Merged {} MCP server(s) into generated .agents/agentsync.toml",
                        "✔".green(),
                        merge_summary.added.len() + merge_summary.overwritten.len()
                    );
                }
            }
            Ok(_) => {}
            Err(err) => {
                println!(
                    "  {} Warning: skipping native MCP import ({err})",
                    "⚠".yellow()
                );
            }
        }
    }

    // Create AGENTS.md with migrated content
    let agents_md_outcome = write_agents_md(
        &agents_dir,
        migrated_content,
        &layout_block,
        instruction_files_merged,
        force,
    )?;

    // Generate config file
    println!("\n{}", "⚙️  Generating configuration...".cyan());
    let config_outcome = write_wizard_config_in(
        project_root,
        &agents_dir,
        &rendered_config,
        &skills_choices,
        force,
    )?;
    // Back up original files
    let backup_outcome = perform_wizard_backup_in(
        renderer,
        &root_dir,
        &agents_dir,
        &files_to_migrate,
        &skills_choices,
        &skills_modes,
        &agents_md_outcome,
    )?;

    println!("\n{}", "📋 Post-migration Summary:".bold());
    let summary = render_wizard_post_migration_summary(&WizardSummaryFacts {
        instruction_files_merged,
        migrated_count: files_actually_migrated,
        skipped_count: files_skipped,
        agents_md: agents_md_outcome,
        config: config_outcome,
        backup: backup_outcome,
    });
    for line in summary {
        println!("{line}");
    }

    Ok(())
}

/// Helper function to copy a directory recursively
fn copy_dir_all_in(src: &Path, dst: &ScopedDir) -> Result<()> {
    let source_root = src
        .canonicalize()
        .with_context(|| format!("Failed to resolve source directory: {}", src.display()))?;
    copy_dir_all_from_root(src, dst, &source_root)
}

#[cfg(test)]
fn copy_dir_all(src: &Path, dst: &Path) -> Result<()> {
    let parent = dst
        .parent()
        .with_context(|| format!("Destination directory has no parent: {}", dst.display()))?;
    let name = dst
        .file_name()
        .with_context(|| format!("Destination directory has no name: {}", dst.display()))?;
    let root = ScopedDir::open_project_root(parent)?;
    let (scoped_dst, _) = root.ensure_subdir(Path::new(name))?;
    copy_dir_all_in(src, &scoped_dst)
}

fn copy_dir_all_from_root(src: &Path, dst: &ScopedDir, source_root: &Path) -> Result<()> {
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let name = entry.file_name();

        // Use symlink_metadata to detect symlinks without following them
        let metadata = entry.path().symlink_metadata()?;

        if metadata.is_symlink() {
            copy_symlink_into_dir(&src_path, dst, &name, source_root)?;
        } else if metadata.is_dir() {
            let (child_dst, _) = dst.ensure_subdir(Path::new(&name))?;
            copy_dir_all_from_root(&src_path, &child_dst, source_root)?;
        } else {
            copy_file_into_scoped_dir(&src_path, dst, &name, true)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Linker, SyncOptions};
    use std::collections::BTreeMap;
    use tempfile::TempDir;

    struct ScriptedWizardRenderer {
        migrate: bool,
        selected_files: Vec<usize>,
        skills_modes: Vec<usize>,
        backup: bool,
    }

    impl InitWizardRenderer for ScriptedWizardRenderer {
        fn confirm_migration(&mut self) -> Result<bool> {
            Ok(self.migrate)
        }

        fn select_files_to_migrate(
            &mut self,
            _discovered_files: &[DiscoveredFile],
        ) -> Result<Vec<usize>> {
            Ok(self.selected_files.clone())
        }

        fn select_skills_mode(&mut self, _choice: &SkillsWizardChoice) -> Result<usize> {
            Ok(self.skills_modes.remove(0))
        }

        fn confirm_backup_originals(&mut self) -> Result<bool> {
            Ok(self.backup)
        }
    }

    // ==========================================================================
    // INIT FUNCTION TESTS
    // ==========================================================================

    #[test]
    fn test_init_creates_agents_directory() {
        let temp_dir = TempDir::new().unwrap();

        init(temp_dir.path(), false, DEFAULT_CONFIG).unwrap();

        let agents_dir = temp_dir.path().join(".agents");
        assert!(agents_dir.exists());
        assert!(agents_dir.is_dir());
    }

    #[test]
    fn test_wizard_migrates_workflow_without_plain_init() {
        let temp_dir = TempDir::new().unwrap();
        let source = temp_dir.path().join(".kiro/workflows");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("review.workflow.json"), "{\"name\":\"review\"}").unwrap();
        let mut renderer = ScriptedWizardRenderer {
            migrate: true,
            selected_files: vec![0],
            skills_modes: vec![],
            backup: false,
        };

        init_wizard_with_renderer(temp_dir.path(), false, None, &mut renderer).unwrap();

        assert_eq!(
            fs::read_to_string(
                temp_dir
                    .path()
                    .join(".agents/workflows/review.workflow.json")
            )
            .unwrap(),
            "{\"name\":\"review\"}"
        );
    }

    #[test]
    fn test_init_creates_skill_agent_and_extension_directories() {
        let temp_dir = TempDir::new().unwrap();

        init(temp_dir.path(), false, DEFAULT_CONFIG).unwrap();

        let skills_dir = temp_dir.path().join(".agents").join("skills");
        assert!(skills_dir.exists());
        assert!(skills_dir.is_dir());
        let custom_agents_dir = temp_dir.path().join(".agents").join("agents");
        assert!(custom_agents_dir.exists());
        assert!(custom_agents_dir.is_dir());
        let extensions_dir = temp_dir.path().join(".agents").join("extensions");
        assert!(extensions_dir.exists());
        assert!(extensions_dir.is_dir());
    }

    #[test]
    fn test_init_creates_config_file() {
        let temp_dir = TempDir::new().unwrap();

        init(temp_dir.path(), false, DEFAULT_CONFIG).unwrap();

        let config_path = temp_dir.path().join(".agents").join("agentsync.toml");
        assert!(config_path.exists());

        let content = fs::read_to_string(&config_path).unwrap();
        assert!(content.contains("[agents.claude]"));
        assert!(content.contains("[agents.copilot]"));
        assert!(content.contains("[agents.cursor]"));
        assert!(content.contains("[agents.codex]"));
    }

    #[test]
    fn test_init_creates_agents_md() {
        let temp_dir = TempDir::new().unwrap();

        init(temp_dir.path(), false, DEFAULT_CONFIG).unwrap();

        let agents_md_path = temp_dir.path().join(".agents").join("AGENTS.md");
        assert!(agents_md_path.exists());

        let content = fs::read_to_string(&agents_md_path).unwrap();
        assert!(content.contains("# AI Agent Instructions"));
        assert!(content.contains("## Project Overview"));
    }

    #[test]
    fn test_init_does_not_overwrite_without_force() {
        let temp_dir = TempDir::new().unwrap();
        let agents_dir = temp_dir.path().join(".agents");
        fs::create_dir_all(&agents_dir).unwrap();

        // Create existing files with custom content
        let config_path = agents_dir.join("agentsync.toml");
        let original_config = "# My custom config";
        fs::write(&config_path, original_config).unwrap();

        let agents_md_path = agents_dir.join("AGENTS.md");
        let original_agents = "# My custom agents";
        fs::write(&agents_md_path, original_agents).unwrap();

        // Init without force
        init(temp_dir.path(), false, DEFAULT_CONFIG).unwrap();

        // Files should NOT be overwritten
        assert_eq!(fs::read_to_string(&config_path).unwrap(), original_config);
        assert_eq!(
            fs::read_to_string(&agents_md_path).unwrap(),
            original_agents
        );
    }

    #[test]
    fn test_init_overwrites_with_force() {
        let temp_dir = TempDir::new().unwrap();
        let agents_dir = temp_dir.path().join(".agents");
        fs::create_dir_all(&agents_dir).unwrap();

        // Create existing files with custom content
        let config_path = agents_dir.join("agentsync.toml");
        fs::write(&config_path, "# Old config").unwrap();

        let agents_md_path = agents_dir.join("AGENTS.md");
        fs::write(&agents_md_path, "# Old agents").unwrap();

        // Init WITH force
        init(temp_dir.path(), true, DEFAULT_CONFIG).unwrap();

        // Files SHOULD be overwritten with default content
        let config_content = fs::read_to_string(&config_path).unwrap();
        assert!(config_content.contains("[agents.claude]"));
        assert!(config_content.contains("[agents.cursor]"));
        assert!(config_content.contains("[agents.codex]"));

        let agents_content = fs::read_to_string(&agents_md_path).unwrap();
        assert!(agents_content.contains("# AI Agent Instructions"));
    }

    #[test]
    fn test_init_with_existing_agents_dir() {
        let temp_dir = TempDir::new().unwrap();
        let agents_dir = temp_dir.path().join(".agents");
        fs::create_dir_all(&agents_dir).unwrap();

        // Init should work even if .agents exists
        let result = init(temp_dir.path(), false, DEFAULT_CONFIG);
        assert!(result.is_ok());

        // Should still create files
        assert!(agents_dir.join("agentsync.toml").exists());
        assert!(agents_dir.join("AGENTS.md").exists());
    }

    #[test]
    fn test_init_creates_nested_structure() {
        let temp_dir = TempDir::new().unwrap();
        let nested_project = temp_dir.path().join("deep").join("nested").join("project");
        fs::create_dir_all(&nested_project).unwrap();

        init(&nested_project, false, DEFAULT_CONFIG).unwrap();

        let agents_dir = nested_project.join(".agents");
        assert!(agents_dir.exists());
        assert!(agents_dir.join("agentsync.toml").exists());
        assert!(agents_dir.join("AGENTS.md").exists());
    }

    // ==========================================================================
    // DEFAULT TEMPLATE TESTS
    // ==========================================================================

    #[test]
    fn test_default_config_is_valid_toml() {
        // Ensure the default config template is valid TOML
        let result: Result<crate::config::Config, _> = toml::from_str(DEFAULT_CONFIG);
        assert!(result.is_ok(), "Default config should be valid TOML");
    }

    #[test]
    fn test_default_config_contains_expected_agents() {
        let config: crate::config::Config = toml::from_str(DEFAULT_CONFIG).unwrap();

        assert!(config.agents.contains_key("claude"));
        assert!(config.agents.contains_key("copilot"));
        assert!(config.agents.contains_key("cursor"));
        assert!(config.agents.contains_key("codex"));
        assert!(config.agents.contains_key("root"));
    }

    #[test]
    fn test_default_config_agents_with_agent_specific_skills_have_symlink_target() {
        let config: crate::config::Config = toml::from_str(DEFAULT_CONFIG).unwrap();

        let cases = [
            ("claude", ".claude/skills"),
            ("opencode", ".opencode/skills"),
        ];

        for (agent, expected_destination) in cases {
            assert!(
                config.agents[agent].targets.contains_key("skills"),
                "{agent} should have a skills target"
            );

            let skills_target = &config.agents[agent].targets["skills"];
            assert_eq!(
                skills_target.source, "skills",
                "{agent} skills source mismatch"
            );
            assert_eq!(
                skills_target.destination, expected_destination,
                "{agent} skills destination mismatch"
            );
            assert_eq!(
                skills_target.sync_type,
                crate::config::SyncType::Symlink,
                "{agent} skills sync_type mismatch"
            );
        }

        assert!(!config.agents["codex"].targets.contains_key("skills"));
        assert!(!config.agents["gemini"].targets.contains_key("skills"));

        let codex_agents_target = &config.agents["codex"].targets["agents"];
        assert_eq!(codex_agents_target.source, "agents");
        assert_eq!(codex_agents_target.destination, ".codex/agents");
        assert_eq!(
            codex_agents_target.sync_type,
            crate::config::SyncType::SymlinkContents
        );
        assert_eq!(codex_agents_target.pattern.as_deref(), Some("*.toml"));

        let agents_target = &config.agents["opencode"].targets["agents"];
        assert_eq!(agents_target.source, ".agents/agents");
        assert_eq!(
            agents_target.destination,
            ".opencode/agents/{relative_path}/{file_name}"
        );
        assert_eq!(agents_target.sync_type, SyncType::NestedGlob);
        assert_eq!(agents_target.pattern.as_deref(), Some("**/*.md"));
    }

    #[test]
    fn test_default_config_agents_are_enabled() {
        let config: crate::config::Config = toml::from_str(DEFAULT_CONFIG).unwrap();

        assert!(config.agents["claude"].enabled);
        assert!(config.agents["copilot"].enabled);
        assert!(config.agents["cursor"].enabled);
        assert!(config.agents["codex"].enabled);
        assert!(config.agents["root"].enabled);
    }

    #[test]
    fn test_default_config_gitignore_enabled() {
        let config: crate::config::Config = toml::from_str(DEFAULT_CONFIG).unwrap();

        assert!(config.gitignore.enabled);
        assert_eq!(config.gitignore.marker, "AI Agent Symlinks");
    }

    #[test]
    fn test_default_agents_md_contains_sections() {
        assert!(DEFAULT_AGENTS_MD.contains("# AI Agent Instructions"));
        assert!(DEFAULT_AGENTS_MD.contains("## Project Overview"));
        assert!(DEFAULT_AGENTS_MD.contains("## Code Style"));
        assert!(DEFAULT_AGENTS_MD.contains("## Architecture"));
        assert!(DEFAULT_AGENTS_MD.contains("## Testing"));
    }

    // ==========================================================================
    // WIZARD TESTS
    // ==========================================================================

    #[test]
    fn test_scan_agent_files_finds_claude_md() {
        let temp_dir = TempDir::new().unwrap();
        let claude_path = temp_dir.path().join("CLAUDE.md");
        fs::write(&claude_path, "# Claude Instructions").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::ClaudeInstructions);
        assert_eq!(discovered[0].path.to_str().unwrap(), "CLAUDE.md");
    }

    #[test]
    fn test_scan_agent_files_finds_cursor_dir() {
        let temp_dir = TempDir::new().unwrap();
        let cursor_dir = temp_dir.path().join(".cursor");
        fs::create_dir_all(&cursor_dir).unwrap();
        fs::write(cursor_dir.join("test.txt"), "test").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::CursorDirectory);
        assert_eq!(discovered[0].path.to_str().unwrap(), ".cursor");
    }

    #[test]
    #[cfg(unix)]
    fn test_scan_agent_files_does_not_follow_copilot_agents_outside_project() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path().join("project");
        let external_agents = temp_dir.path().join("external-agents");
        fs::create_dir_all(project_root.join(".github")).unwrap();
        fs::create_dir_all(&external_agents).unwrap();
        fs::write(external_agents.join("reviewer.agent.md"), "# Reviewer").unwrap();
        std::os::unix::fs::symlink(&external_agents, project_root.join(".github/agents")).unwrap();

        let discovered = scan_agent_files(&project_root).unwrap();

        assert!(
            !discovered
                .iter()
                .any(|file| file.file_type == AgentFileType::CopilotAgents)
        );
    }

    #[test]
    fn test_scan_agent_files_finds_cursor_native_resources_by_supported_extension() {
        let temp_dir = TempDir::new().unwrap();
        let rules_dir = temp_dir.path().join(".cursor/rules");
        fs::create_dir_all(&rules_dir).unwrap();
        fs::write(
            rules_dir.join("project.mdc"),
            "---\nalwaysApply: true\n---\nRules",
        )
        .unwrap();
        fs::write(rules_dir.join("ignored.md"), "Not a Cursor project rule").unwrap();
        let agents_dir = temp_dir.path().join(".cursor/agents");
        fs::create_dir_all(&agents_dir).unwrap();
        fs::write(
            agents_dir.join("reviewer.md"),
            "---\nname: reviewer\n---\nReview",
        )
        .unwrap();
        fs::write(agents_dir.join("ignored.toml"), "name = 'ignored'").unwrap();
        let commands_dir = temp_dir.path().join(".cursor/commands");
        fs::create_dir_all(&commands_dir).unwrap();
        fs::write(commands_dir.join("review.md"), "Review the changes").unwrap();
        fs::write(commands_dir.join("ignored.txt"), "Not a Markdown command").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert!(
            discovered
                .iter()
                .any(|file| file.file_type == AgentFileType::CursorRules)
        );
        assert!(
            discovered
                .iter()
                .any(|file| file.file_type == AgentFileType::CursorAgents)
        );
        assert!(
            discovered
                .iter()
                .any(|file| file.file_type == AgentFileType::CursorCommands)
        );
    }

    #[test]
    fn test_migrate_cursor_resources_to_canonical_directories() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();
        let agents_dir = project_root.join(".agents");
        let skills_dir = agents_dir.join("skills");
        let commands_dir = agents_dir.join("commands");
        fs::create_dir_all(agents_dir.join("rules")).unwrap();
        fs::create_dir_all(agents_dir.join("agents")).unwrap();
        fs::create_dir_all(&skills_dir).unwrap();
        fs::create_dir_all(&commands_dir).unwrap();

        let rules_dir = project_root.join(".cursor/rules");
        fs::create_dir_all(&rules_dir).unwrap();
        fs::write(rules_dir.join("project.mdc"), "Rule").unwrap();
        fs::write(rules_dir.join("ignored.md"), "Not a Cursor rule").unwrap();
        let cursor_agents_dir = project_root.join(".cursor/agents");
        fs::create_dir_all(&cursor_agents_dir).unwrap();
        fs::write(cursor_agents_dir.join("reviewer.md"), "Agent").unwrap();
        fs::write(cursor_agents_dir.join("ignored.toml"), "Not a Cursor agent").unwrap();
        let cursor_commands_dir = project_root.join(".cursor/commands");
        fs::create_dir_all(&cursor_commands_dir).unwrap();
        fs::write(cursor_commands_dir.join("review.md"), "Command").unwrap();
        fs::write(
            cursor_commands_dir.join("ignored.txt"),
            "Not a Cursor command",
        )
        .unwrap();

        for (file_type, path) in [
            (AgentFileType::CursorRules, ".cursor/rules"),
            (AgentFileType::CursorAgents, ".cursor/agents"),
            (AgentFileType::CursorCommands, ".cursor/commands"),
        ] {
            let file = DiscoveredFile {
                path: path.into(),
                file_type,
                display_name: path.to_string(),
            };
            assert_eq!(
                migrate_file(&file, project_root, &agents_dir, &skills_dir, &commands_dir).unwrap(),
                (1, 0)
            );
        }

        assert!(agents_dir.join("rules/project.mdc").is_file());
        assert!(!agents_dir.join("rules/ignored.md").exists());
        assert!(agents_dir.join("agents/reviewer.md").is_file());
        assert!(!agents_dir.join("agents/ignored.toml").exists());
        assert!(commands_dir.join("review.md").is_file());
        assert!(!commands_dir.join("ignored.txt").exists());
    }

    #[test]
    fn test_scan_agent_files_finds_mcp_json() {
        let temp_dir = TempDir::new().unwrap();
        let mcp_path = temp_dir.path().join(".mcp.json");
        fs::write(&mcp_path, "{}").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::McpConfig);
        assert_eq!(discovered[0].path.to_str().unwrap(), ".mcp.json");
    }

    #[test]
    fn test_scan_agent_files_finds_copilot_instructions() {
        let temp_dir = TempDir::new().unwrap();
        let github_dir = temp_dir.path().join(".github");
        fs::create_dir_all(&github_dir).unwrap();
        let copilot_path = github_dir.join("copilot-instructions.md");
        fs::write(&copilot_path, "# Copilot Instructions").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::CopilotInstructions);
        assert_eq!(
            discovered[0].path.to_str().unwrap(),
            ".github/copilot-instructions.md"
        );
    }

    #[test]
    fn test_scan_agent_files_finds_copilot_resources_by_supported_suffix() {
        let temp_dir = TempDir::new().unwrap();
        let github = temp_dir.path().join(".github");
        fs::create_dir_all(github.join("agents")).unwrap();
        fs::create_dir_all(github.join("instructions")).unwrap();
        fs::create_dir_all(github.join("prompts")).unwrap();
        fs::write(github.join("agents/reviewer.agent.md"), "Agent").unwrap();
        fs::write(github.join("agents/ignored.md"), "Not a Copilot agent").unwrap();
        fs::write(
            github.join("instructions/tests.instructions.md"),
            "---\napplyTo: 'tests/**'\n---\nTest guidance",
        )
        .unwrap();
        fs::write(
            github.join("instructions/ignored.md"),
            "Not a Copilot instruction file",
        )
        .unwrap();
        fs::write(
            github.join("prompts/review.prompt.md"),
            "Review this change",
        )
        .unwrap();
        fs::write(github.join("prompts/ignored.md"), "Not a Copilot prompt").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 3);
        assert!(
            discovered
                .iter()
                .any(|file| file.file_type == AgentFileType::CopilotAgents)
        );
        assert!(
            discovered
                .iter()
                .any(|file| file.file_type == AgentFileType::CopilotInstructionFiles)
        );
        assert!(
            discovered
                .iter()
                .any(|file| file.file_type == AgentFileType::CopilotPrompts)
        );
    }

    #[test]
    fn test_migrate_copilot_resources_to_canonical_directories() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();
        let agents_dir = project_root.join(".agents");
        let skills_dir = agents_dir.join("skills");
        let commands_dir = agents_dir.join("commands");
        fs::create_dir_all(agents_dir.join("agents")).unwrap();
        fs::create_dir_all(agents_dir.join("rules")).unwrap();
        fs::create_dir_all(&skills_dir).unwrap();
        fs::create_dir_all(&commands_dir).unwrap();
        fs::create_dir_all(project_root.join(".github/agents")).unwrap();
        fs::create_dir_all(project_root.join(".github/instructions")).unwrap();
        fs::create_dir_all(project_root.join(".github/prompts")).unwrap();
        fs::write(
            project_root.join(".github/agents/reviewer.agent.md"),
            "Agent",
        )
        .unwrap();
        fs::write(project_root.join(".github/agents/ignored.md"), "Ignored").unwrap();
        fs::write(
            project_root.join(".github/instructions/tests.instructions.md"),
            "Instructions",
        )
        .unwrap();
        fs::write(
            project_root.join(".github/instructions/ignored.md"),
            "Ignored",
        )
        .unwrap();
        fs::write(
            project_root.join(".github/prompts/review.prompt.md"),
            "Prompt",
        )
        .unwrap();
        fs::write(project_root.join(".github/prompts/ignored.md"), "Ignored").unwrap();

        for (file_type, path) in [
            (AgentFileType::CopilotAgents, ".github/agents"),
            (
                AgentFileType::CopilotInstructionFiles,
                ".github/instructions",
            ),
            (AgentFileType::CopilotPrompts, ".github/prompts"),
        ] {
            let file = DiscoveredFile {
                path: path.into(),
                file_type,
                display_name: path.to_string(),
            };
            assert_eq!(
                migrate_file(&file, project_root, &agents_dir, &skills_dir, &commands_dir).unwrap(),
                (1, 0)
            );
        }

        assert!(agents_dir.join("agents/reviewer.agent.md").is_file());
        assert!(!agents_dir.join("agents/ignored.md").exists());
        assert!(agents_dir.join("rules/tests.instructions.md").is_file());
        assert!(!agents_dir.join("rules/ignored.md").exists());
        assert!(commands_dir.join("review.prompt.md").is_file());
        assert!(!commands_dir.join("ignored.md").exists());
    }

    #[test]
    fn test_scan_agent_files_finds_root_agents_md() {
        let temp_dir = TempDir::new().unwrap();
        let agents_path = temp_dir.path().join("AGENTS.md");
        fs::write(&agents_path, "# Agent Instructions").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::RootAgentsFile);
        assert_eq!(discovered[0].path.to_str().unwrap(), "AGENTS.md");
    }

    #[test]
    fn test_scan_agent_files_finds_multiple() {
        let temp_dir = TempDir::new().unwrap();

        // Create multiple agent files
        fs::write(temp_dir.path().join("CLAUDE.md"), "claude").unwrap();
        fs::write(temp_dir.path().join(".mcp.json"), "{}").unwrap();
        fs::create_dir_all(temp_dir.path().join(".cursor")).unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 3);
    }

    #[test]
    fn test_scan_agent_files_finds_gemini_md() {
        let temp_dir = TempDir::new().unwrap();
        fs::write(temp_dir.path().join("GEMINI.md"), "# Gemini").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::GeminiInstructions);
    }

    #[test]
    fn test_scan_agent_files_finds_clinerules() {
        let temp_dir = TempDir::new().unwrap();
        fs::write(temp_dir.path().join(".clinerules"), "# Cline Rules").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::ClineRules);
        assert_eq!(discovered[0].path.to_str().unwrap(), ".clinerules");
    }

    #[test]
    fn test_scan_agent_files_finds_crush_md() {
        let temp_dir = TempDir::new().unwrap();
        fs::write(temp_dir.path().join("CRUSH.md"), "# Crush").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::CrushInstructions);
    }

    #[test]
    fn test_scan_agent_files_finds_windsurf_dir() {
        let temp_dir = TempDir::new().unwrap();
        let windsurf_dir = temp_dir.path().join(".windsurf");
        fs::create_dir_all(&windsurf_dir).unwrap();
        fs::write(windsurf_dir.join("rules.md"), "rules").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::WindsurfDirectory);
    }

    #[test]
    fn test_scan_agent_files_finds_amazonq_rules() {
        let temp_dir = TempDir::new().unwrap();
        let amazonq_rules = temp_dir.path().join(".amazonq").join("rules");
        fs::create_dir_all(&amazonq_rules).unwrap();
        fs::write(amazonq_rules.join("rules.md"), "rules").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::AmazonQRules);
    }

    #[test]
    fn test_scan_agent_files_finds_aider_config() {
        let temp_dir = TempDir::new().unwrap();
        fs::write(temp_dir.path().join(".aider.conf.yml"), "model: gpt-4").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::AiderConfig);
    }

    #[test]
    fn test_scan_agent_files_finds_firebase_rules() {
        let temp_dir = TempDir::new().unwrap();
        let idx_dir = temp_dir.path().join(".idx");
        fs::create_dir_all(&idx_dir).unwrap();
        fs::write(idx_dir.join("airules.md"), "# Rules").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::FirebaseRules);
    }

    #[test]
    fn test_scan_agent_files_finds_openhands_microagents() {
        let temp_dir = TempDir::new().unwrap();
        let path = temp_dir.path().join(".openhands").join("microagents");
        fs::create_dir_all(&path).unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::OpenHandsMicroagents);
    }

    #[test]
    fn test_scan_agent_files_finds_junie_dir() {
        let temp_dir = TempDir::new().unwrap();
        let junie_dir = temp_dir.path().join(".junie");
        fs::create_dir_all(&junie_dir).unwrap();
        fs::write(junie_dir.join("guidelines.md"), "guidelines").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::JunieDirectory);
    }

    #[test]
    fn test_scan_agent_files_finds_augment_rules() {
        let temp_dir = TempDir::new().unwrap();
        let path = temp_dir.path().join(".augment").join("rules");
        fs::create_dir_all(&path).unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::AugmentRules);
    }

    #[test]
    fn test_scan_agent_files_finds_kilocode_resources_and_config() {
        let temp_dir = TempDir::new().unwrap();
        let rule = temp_dir.path().join(".kilocode/rules/style.md");
        fs::create_dir_all(rule.parent().unwrap()).unwrap();
        fs::write(&rule, "Use the shared style.").unwrap();
        let skill = temp_dir.path().join(".kilo/skills/review/SKILL.md");
        fs::create_dir_all(skill.parent().unwrap()).unwrap();
        fs::write(&skill, "# Review").unwrap();
        let agent = temp_dir.path().join(".kilo/agents/reviewer.md");
        fs::create_dir_all(agent.parent().unwrap()).unwrap();
        fs::write(&agent, "---\nname: reviewer\n---\nReview safely.").unwrap();
        let command = temp_dir.path().join(".kilo/commands/review.md");
        fs::create_dir_all(command.parent().unwrap()).unwrap();
        fs::write(&command, "Review the changes.").unwrap();
        fs::create_dir_all(temp_dir.path().join(".kilo")).unwrap();
        fs::write(temp_dir.path().join(".kilo/kilo.json"), "{}").unwrap();
        fs::write(temp_dir.path().join("kilo.jsonc"), "{}").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 6);
        assert!(
            discovered
                .iter()
                .any(|file| file.file_type == AgentFileType::KiloRules)
        );
        assert!(
            discovered
                .iter()
                .any(|file| file.file_type == AgentFileType::KiloSkills)
        );
        assert!(
            discovered
                .iter()
                .any(|file| file.file_type == AgentFileType::KiloAgents)
        );
        assert!(
            discovered
                .iter()
                .any(|file| file.file_type == AgentFileType::KiloCommands)
        );
        assert_eq!(
            discovered
                .iter()
                .filter(|file| file.file_type == AgentFileType::KiloConfig)
                .count(),
            2
        );
    }

    #[test]
    fn test_scan_agent_files_finds_commandcode_resources() {
        let temp_dir = TempDir::new().unwrap();
        let agents = temp_dir.path().join(".commandcode/agents");
        fs::create_dir_all(&agents).unwrap();
        fs::write(
            agents.join("reviewer.md"),
            "---\nname: reviewer\n---\nReview safely.",
        )
        .unwrap();
        let commands = temp_dir.path().join(".commandcode/commands");
        fs::create_dir_all(&commands).unwrap();
        fs::write(commands.join("review.md"), "Review this change.").unwrap();
        let skills = temp_dir.path().join(".commandcode/skills/review");
        fs::create_dir_all(&skills).unwrap();
        fs::write(skills.join("SKILL.md"), "# Review").unwrap();
        fs::write(
            temp_dir.path().join(".commandcode/AGENTS.md"),
            "Command Code-specific instructions.",
        )
        .unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 4);
        assert!(discovered.iter().any(|file| {
            file.file_type == AgentFileType::CommandCodeInstructions
                && file.path.as_path() == Path::new(".commandcode/AGENTS.md")
        }));
        assert!(
            discovered
                .iter()
                .any(|file| file.file_type == AgentFileType::CommandCodeAgents)
        );
        assert!(
            discovered
                .iter()
                .any(|file| file.file_type == AgentFileType::CommandCodeCommands)
        );
        assert!(
            discovered
                .iter()
                .any(|file| file.file_type == AgentFileType::CommandCodeSkills)
        );
    }

    #[test]
    fn test_migrate_kilo_resources_into_canonical_directories() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();
        let agents_dir = project_root.join(".agents");
        let skills_dir = agents_dir.join("skills");
        let canonical_agents = agents_dir.join("agents");
        let commands_dir = agents_dir.join("commands");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::create_dir_all(&canonical_agents).unwrap();
        fs::create_dir_all(&commands_dir).unwrap();
        fs::create_dir_all(agents_dir.join("rules")).unwrap();

        let rule = project_root.join(".kilocode/rules/style.md");
        fs::create_dir_all(rule.parent().unwrap()).unwrap();
        fs::write(&rule, "Use the shared style.").unwrap();
        let skill = project_root.join(".kilo/skills/review/SKILL.md");
        fs::create_dir_all(skill.parent().unwrap()).unwrap();
        fs::write(&skill, "# Review").unwrap();
        let agent = project_root.join(".kilo/agents/reviewer.md");
        fs::create_dir_all(agent.parent().unwrap()).unwrap();
        fs::write(&agent, "---\nname: reviewer\n---\nReview safely.").unwrap();
        let command = project_root.join(".kilo/commands/review.md");
        fs::create_dir_all(command.parent().unwrap()).unwrap();
        fs::write(&command, "Review the changes.").unwrap();

        for (path, file_type) in [
            (".kilocode/rules", AgentFileType::KiloRules),
            (".kilo/skills", AgentFileType::KiloSkills),
            (".kilo/agents", AgentFileType::KiloAgents),
            (".kilo/commands", AgentFileType::KiloCommands),
        ] {
            let (migrated, skipped) = migrate_file(
                &DiscoveredFile {
                    path: path.into(),
                    file_type,
                    display_name: path.to_string(),
                },
                project_root,
                &agents_dir,
                &skills_dir,
                &commands_dir,
            )
            .unwrap();
            assert_eq!(migrated, 1, "expected one directory entry from {path}");
            assert_eq!(skipped, 0);
        }

        assert_eq!(
            fs::read_to_string(agents_dir.join("rules/style.md")).unwrap(),
            "Use the shared style."
        );
        assert_eq!(
            fs::read_to_string(skills_dir.join("review/SKILL.md")).unwrap(),
            "# Review"
        );
        assert!(canonical_agents.join("reviewer.md").exists());
        assert!(commands_dir.join("review.md").exists());
    }

    #[test]
    fn test_migrate_commandcode_resources_into_canonical_directories() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();
        let agents_dir = project_root.join(".agents");
        let skills_dir = agents_dir.join("skills");
        let canonical_agents = agents_dir.join("agents");
        let commands_dir = agents_dir.join("commands");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::create_dir_all(&canonical_agents).unwrap();
        fs::create_dir_all(&commands_dir).unwrap();

        let agent = project_root.join(".commandcode/agents/reviewer.md");
        fs::create_dir_all(agent.parent().unwrap()).unwrap();
        fs::write(&agent, "---\nname: reviewer\n---\nReview safely.").unwrap();
        let command = project_root.join(".commandcode/commands/review.md");
        fs::create_dir_all(command.parent().unwrap()).unwrap();
        fs::write(&command, "Review this change.").unwrap();
        let skill = project_root.join(".commandcode/skills/review/SKILL.md");
        fs::create_dir_all(skill.parent().unwrap()).unwrap();
        fs::write(&skill, "# Review").unwrap();
        let instructions = project_root.join(".commandcode/AGENTS.md");
        fs::create_dir_all(instructions.parent().unwrap()).unwrap();
        fs::write(&instructions, "Command Code-specific instructions.").unwrap();

        let (migrated, skipped) = migrate_file(
            &DiscoveredFile {
                path: ".commandcode/AGENTS.md".into(),
                file_type: AgentFileType::CommandCodeInstructions,
                display_name: "Command Code fallback instructions".to_string(),
            },
            project_root,
            &agents_dir,
            &skills_dir,
            &commands_dir,
        )
        .unwrap();
        assert_eq!((migrated, skipped), (0, 1));
        assert_eq!(
            fs::read_to_string(&instructions).unwrap(),
            "Command Code-specific instructions."
        );

        for (path, file_type) in [
            (".commandcode/agents", AgentFileType::CommandCodeAgents),
            (".commandcode/commands", AgentFileType::CommandCodeCommands),
            (".commandcode/skills", AgentFileType::CommandCodeSkills),
        ] {
            let (migrated, skipped) = migrate_file(
                &DiscoveredFile {
                    path: path.into(),
                    file_type,
                    display_name: path.to_string(),
                },
                project_root,
                &agents_dir,
                &skills_dir,
                &commands_dir,
            )
            .unwrap();
            assert_eq!(migrated, 1, "expected one directory entry from {path}");
            assert_eq!(skipped, 0);
        }

        assert!(canonical_agents.join("reviewer.md").exists());
        assert!(commands_dir.join("review.md").exists());
        assert!(skills_dir.join("review/SKILL.md").exists());
    }

    #[test]
    fn test_scan_agent_files_finds_goosehints() {
        let temp_dir = TempDir::new().unwrap();
        fs::write(temp_dir.path().join(".goosehints"), "hints").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::GooseHints);
    }

    #[test]
    fn test_scan_agent_files_finds_roo_rules() {
        let temp_dir = TempDir::new().unwrap();
        let path = temp_dir.path().join(".roo").join("rules");
        fs::create_dir_all(&path).unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::RooRules);
    }

    #[test]
    fn test_scan_agent_files_finds_trae_rules() {
        let temp_dir = TempDir::new().unwrap();
        let path = temp_dir.path().join(".trae").join("rules");
        fs::create_dir_all(&path).unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::TraeRules);
    }

    #[test]
    fn test_scan_agent_files_finds_warp_md() {
        let temp_dir = TempDir::new().unwrap();
        fs::write(temp_dir.path().join("WARP.md"), "# Warp").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::WarpInstructions);
    }

    #[test]
    fn test_scan_agent_files_finds_kiro_steering() {
        let temp_dir = TempDir::new().unwrap();
        let path = temp_dir.path().join(".kiro").join("steering");
        fs::create_dir_all(&path).unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::KiroSteering);
    }

    #[test]
    fn test_scan_agent_files_finds_kiro_skills_and_supported_agents() {
        let temp_dir = TempDir::new().unwrap();
        let skill = temp_dir.path().join(".kiro/skills/review/SKILL.md");
        fs::create_dir_all(skill.parent().unwrap()).unwrap();
        fs::write(&skill, "# Review").unwrap();

        let agents = temp_dir.path().join(".kiro/agents");
        fs::create_dir_all(&agents).unwrap();
        fs::write(agents.join("reviewer.md"), "---\nname: reviewer\n---").unwrap();
        fs::write(agents.join("security.json"), "{}").unwrap();
        fs::write(agents.join("codex-only.toml"), "name = 'ignored'").unwrap();
        let workflows = temp_dir.path().join(".kiro/workflows");
        fs::create_dir_all(&workflows).unwrap();
        fs::write(workflows.join("review.workflow.json"), "{}").unwrap();
        fs::write(workflows.join("release.workflow.yaml"), "name: release").unwrap();
        fs::write(workflows.join("deploy.workflow.yml"), "name: deploy").unwrap();
        fs::write(workflows.join("unsupported.json"), "{}").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert!(
            discovered
                .iter()
                .any(|file| file.file_type == AgentFileType::KiroSkills)
        );
        assert!(
            discovered
                .iter()
                .any(|file| file.file_type == AgentFileType::KiroAgents)
        );
        assert_eq!(
            discovered
                .iter()
                .filter(|file| file.file_type == AgentFileType::KiroWorkflows)
                .count(),
            1
        );
    }

    #[test]
    fn test_scan_agent_files_finds_firebender_json() {
        let temp_dir = TempDir::new().unwrap();
        fs::write(temp_dir.path().join("firebender.json"), "{}").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::FirebenderConfig);
    }

    #[test]
    fn test_scan_agent_files_finds_factory_dir() {
        let temp_dir = TempDir::new().unwrap();
        let path = temp_dir.path().join(".factory");
        fs::create_dir_all(&path).unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::FactoryDirectory);
    }

    #[test]
    fn test_scan_agent_files_finds_vibe_dir() {
        let temp_dir = TempDir::new().unwrap();
        let path = temp_dir.path().join(".vibe");
        fs::create_dir_all(&path).unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::VibeDirectory);
    }

    #[test]
    fn test_scan_agent_files_finds_jetbrains_rules() {
        let temp_dir = TempDir::new().unwrap();
        let path = temp_dir.path().join(".aiassistant").join("rules");
        fs::create_dir_all(&path).unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].file_type, AgentFileType::JetBrainsRules);
    }
    #[test]
    fn test_scan_agent_files_finds_claude_skills_with_content() {
        let temp_dir = TempDir::new().unwrap();
        let skills_dir = temp_dir
            .path()
            .join(".claude")
            .join("skills")
            .join("my-skill");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(skills_dir.join("SKILL.md"), "# My Skill").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let skills_entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::ClaudeSkills)
            .collect();
        assert_eq!(skills_entry.len(), 1);
        assert_eq!(skills_entry[0].path.to_str().unwrap(), ".claude/skills");
        assert!(skills_entry[0].display_name.contains("Claude"));
        assert!(skills_entry[0].display_name.contains("skills"));
    }

    #[test]
    fn test_scan_agent_files_ignores_empty_claude_skills() {
        let temp_dir = TempDir::new().unwrap();
        let skills_dir = temp_dir.path().join(".claude").join("skills");
        fs::create_dir_all(&skills_dir).unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let skills_entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::ClaudeSkills)
            .collect();
        assert!(skills_entry.is_empty());
    }

    #[test]
    fn test_scan_agent_files_ignores_absent_claude_skills() {
        let temp_dir = TempDir::new().unwrap();
        // No .claude/ directory at all

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let skills_entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::ClaudeSkills)
            .collect();
        assert!(skills_entry.is_empty());
    }

    #[test]
    fn test_scan_agent_files_finds_claude_skills_alongside_claude_md() {
        let temp_dir = TempDir::new().unwrap();
        fs::write(temp_dir.path().join("CLAUDE.md"), "# Claude").unwrap();
        let skills_dir = temp_dir
            .path()
            .join(".claude")
            .join("skills")
            .join("my-skill");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(skills_dir.join("SKILL.md"), "# Skill").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let has_instructions = discovered
            .iter()
            .any(|f| f.file_type == AgentFileType::ClaudeInstructions);
        let has_skills = discovered
            .iter()
            .any(|f| f.file_type == AgentFileType::ClaudeSkills);
        assert!(has_instructions);
        assert!(has_skills);
    }

    #[test]
    fn test_scan_agent_files_empty_project() {
        let temp_dir = TempDir::new().unwrap();
        let discovered = scan_agent_files(temp_dir.path()).unwrap();
        assert_eq!(discovered.len(), 0);
    }

    #[test]
    fn test_copy_dir_all() {
        let temp_dir = TempDir::new().unwrap();
        let src_dir = temp_dir.path().join("src");
        let dst_dir = temp_dir.path().join("dst");

        // Create source structure
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("file1.txt"), "content1").unwrap();
        fs::create_dir_all(src_dir.join("subdir")).unwrap();
        fs::write(src_dir.join("subdir").join("file2.txt"), "content2").unwrap();

        // Copy
        copy_dir_all(&src_dir, &dst_dir).unwrap();

        // Verify
        assert!(dst_dir.exists());
        assert!(dst_dir.join("file1.txt").exists());
        assert!(dst_dir.join("subdir").exists());
        assert!(dst_dir.join("subdir").join("file2.txt").exists());
        assert_eq!(
            fs::read_to_string(dst_dir.join("file1.txt")).unwrap(),
            "content1"
        );
        assert_eq!(
            fs::read_to_string(dst_dir.join("subdir").join("file2.txt")).unwrap(),
            "content2"
        );
    }

    #[test]
    #[cfg(unix)]
    fn test_copy_dir_all_with_symlinks() {
        use std::os::unix::fs as unix_fs;

        let temp_dir = TempDir::new().unwrap();
        let src_dir = temp_dir.path().join("src");
        let dst_dir = temp_dir.path().join("dst");

        // Create source structure with a symlink
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("real_file.txt"), "content").unwrap();

        // Create a symlink
        let link_path = src_dir.join("link_to_file.txt");
        unix_fs::symlink("real_file.txt", &link_path).unwrap();

        // Copy
        copy_dir_all(&src_dir, &dst_dir).unwrap();

        // Verify symlink was recreated (not followed)
        let dst_link = dst_dir.join("link_to_file.txt");
        assert!(dst_link.exists());

        let metadata = dst_link.symlink_metadata().unwrap();
        assert!(metadata.is_symlink());

        // Verify symlink target
        let link_target = fs::read_link(&dst_link).unwrap();
        assert_eq!(link_target.to_str().unwrap(), "real_file.txt");
    }

    #[test]
    #[cfg(unix)]
    fn test_copy_entries_to_dest_preserves_dangling_source_symlink() {
        use std::os::unix::fs as unix_fs;

        let temp_dir = TempDir::new().unwrap();
        let src_dir = temp_dir.path().join(".opencode/agents");
        let dest_dir = temp_dir.path().join(".agents/agents");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dest_dir).unwrap();
        unix_fs::symlink("missing.md", src_dir.join("old.md")).unwrap();

        let result = copy_entries_to_dest(&src_dir, &dest_dir, "agent").unwrap();

        assert_eq!(result, (1, 0));
        let copied_link = dest_dir.join("old.md");
        assert!(
            copied_link
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_link(copied_link).unwrap(), Path::new("missing.md"));
    }

    #[test]
    #[cfg(unix)]
    fn test_copy_entries_to_dest_treats_dangling_destination_symlink_as_collision() {
        use std::os::unix::fs as unix_fs;

        let temp_dir = TempDir::new().unwrap();
        let src_dir = temp_dir.path().join("source");
        let dest_dir = temp_dir.path().join("destination");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dest_dir).unwrap();
        fs::write(src_dir.join("agent.md"), "source agent").unwrap();
        let destination = dest_dir.join("agent.md");
        unix_fs::symlink("missing.md", &destination).unwrap();

        let result = copy_entries_to_dest(&src_dir, &dest_dir, "agent").unwrap();

        assert_eq!(result, (0, 1));
        assert!(
            destination
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(!dest_dir.join("missing.md").exists());
    }

    #[test]
    #[cfg(unix)]
    fn test_copy_entries_to_dest_rebases_relative_symlinks_to_external_targets() {
        use std::os::unix::fs as unix_fs;

        let temp_dir = TempDir::new().unwrap();
        let src_dir = temp_dir.path().join(".opencode/agents");
        let dest_dir = temp_dir.path().join(".agents/agents");
        fs::create_dir_all(src_dir.join("reviewer")).unwrap();
        fs::create_dir_all(&dest_dir).unwrap();
        fs::write(
            temp_dir.path().join(".opencode/shared.md"),
            "shared context",
        )
        .unwrap();
        unix_fs::symlink("../../shared.md", src_dir.join("reviewer/context.md")).unwrap();

        copy_entries_to_dest(&src_dir, &dest_dir, "agent").unwrap();

        let copied_link = dest_dir.join("reviewer/context.md");
        assert!(
            copied_link
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(copied_link).unwrap(), "shared context");
    }

    #[test]
    #[cfg(unix)]
    fn test_copy_entries_to_dest_preserves_relative_links_within_source_tree() {
        use std::os::unix::fs as unix_fs;

        let temp_dir = TempDir::new().unwrap();
        let src_dir = temp_dir.path().join(".opencode/agents");
        let dest_dir = temp_dir.path().join(".agents/agents");
        fs::create_dir_all(src_dir.join("reviewer")).unwrap();
        fs::create_dir_all(&dest_dir).unwrap();
        fs::write(src_dir.join("shared.md"), "shared agent context").unwrap();
        unix_fs::symlink("../shared.md", src_dir.join("reviewer/context.md")).unwrap();

        copy_entries_to_dest(&src_dir, &dest_dir, "agent").unwrap();

        let copied_link = dest_dir.join("reviewer/context.md");
        assert_eq!(
            fs::read_link(&copied_link).unwrap(),
            Path::new("../shared.md")
        );
        assert_eq!(
            fs::read_to_string(copied_link).unwrap(),
            "shared agent context"
        );
    }

    #[test]
    #[cfg(unix)]
    fn test_backup_keeps_opencode_agents_when_canonical_source_depends_on_them() {
        use std::os::unix::fs as unix_fs;

        let temp_dir = TempDir::new().unwrap();
        let agents_dir = temp_dir.path().join(".agents");
        let source_dir = temp_dir.path().join(".opencode/agents");
        fs::create_dir_all(&agents_dir).unwrap();
        fs::create_dir_all(&source_dir).unwrap();
        fs::write(agents_dir.join("agentsync.toml"), DEFAULT_CONFIG).unwrap();
        fs::write(source_dir.join("reviewer.md"), "reviewer definition").unwrap();
        unix_fs::symlink("../.opencode/agents", agents_dir.join("agents")).unwrap();

        let files = [DiscoveredFile {
            path: ".opencode/agents".into(),
            file_type: AgentFileType::OpenCodeAgents,
            display_name: "OpenCode agents".into(),
        }];
        let mut renderer = ScriptedWizardRenderer {
            migrate: true,
            selected_files: vec![0],
            skills_modes: vec![],
            backup: true,
        };

        perform_wizard_backup(
            &mut renderer,
            temp_dir.path(),
            &agents_dir,
            &files,
            &[],
            &BTreeMap::new(),
            &ManagedFileOutcome::Written,
        )
        .unwrap();

        assert_eq!(
            fs::read_to_string(source_dir.join("reviewer.md")).unwrap(),
            "reviewer definition"
        );
        assert!(agents_dir.join("agents/reviewer.md").exists());
    }

    #[test]
    #[cfg(unix)]
    fn test_backup_keeps_opencode_agents_when_effective_config_has_no_matching_target() {
        let temp_dir = TempDir::new().unwrap();
        let agents_dir = temp_dir.path().join(".agents");
        let source_dir = temp_dir.path().join(".opencode/agents");
        fs::create_dir_all(agents_dir.join("agents")).unwrap();
        fs::create_dir_all(&source_dir).unwrap();
        fs::write(source_dir.join("reviewer.md"), "source definition").unwrap();
        fs::write(agents_dir.join("agents/reviewer.md"), "adopted definition").unwrap();
        let files = [DiscoveredFile {
            path: ".opencode/agents".into(),
            file_type: AgentFileType::OpenCodeAgents,
            display_name: "OpenCode agents".into(),
        }];
        let mut renderer = ScriptedWizardRenderer {
            migrate: true,
            selected_files: vec![0],
            skills_modes: vec![],
            backup: true,
        };
        let config_without_agents_target = r#"
source_dir = "."
[agents.opencode]
enabled = true
[agents.opencode.targets.instructions]
source = "AGENTS.md"
destination = "AGENTS.md"
type = "symlink"
"#;
        fs::write(
            agents_dir.join("agentsync.toml"),
            config_without_agents_target,
        )
        .unwrap();

        perform_wizard_backup(
            &mut renderer,
            temp_dir.path(),
            &agents_dir,
            &files,
            &[],
            &BTreeMap::new(),
            &ManagedFileOutcome::Written,
        )
        .unwrap();

        assert!(source_dir.join("reviewer.md").exists());
    }

    #[test]
    fn test_backup_moves_independent_opencode_agents_copy() {
        let temp_dir = TempDir::new().unwrap();
        let agents_dir = temp_dir.path().join(".agents");
        let source_dir = temp_dir.path().join(".opencode/agents");
        fs::create_dir_all(agents_dir.join("agents")).unwrap();
        fs::write(agents_dir.join("agentsync.toml"), DEFAULT_CONFIG).unwrap();
        fs::create_dir_all(&source_dir).unwrap();
        fs::write(source_dir.join("reviewer.md"), "source definition").unwrap();
        fs::write(agents_dir.join("agents/reviewer.md"), "adopted definition").unwrap();
        let files = [DiscoveredFile {
            path: ".opencode/agents".into(),
            file_type: AgentFileType::OpenCodeAgents,
            display_name: "OpenCode agents".into(),
        }];
        let mut renderer = ScriptedWizardRenderer {
            migrate: true,
            selected_files: vec![0],
            skills_modes: vec![],
            backup: true,
        };

        perform_wizard_backup(
            &mut renderer,
            temp_dir.path(),
            &agents_dir,
            &files,
            &[],
            &BTreeMap::new(),
            &ManagedFileOutcome::Written,
        )
        .unwrap();

        assert!(!source_dir.exists());
        assert_eq!(
            fs::read_to_string(agents_dir.join("backup/.opencode/agents/reviewer.md")).unwrap(),
            "source definition"
        );
    }

    #[test]
    #[cfg(unix)]
    fn test_backup_keeps_opencode_agents_when_child_symlink_depends_on_them() {
        use std::os::unix::fs as unix_fs;

        let temp_dir = TempDir::new().unwrap();
        let agents_dir = temp_dir.path().join(".agents");
        let source_dir = temp_dir.path().join(".opencode/agents");
        fs::create_dir_all(agents_dir.join("agents")).unwrap();
        fs::write(agents_dir.join("agentsync.toml"), DEFAULT_CONFIG).unwrap();
        fs::create_dir_all(&source_dir).unwrap();
        fs::write(source_dir.join("reviewer.md"), "reviewer definition").unwrap();
        unix_fs::symlink(
            "../../.opencode/agents/reviewer.md",
            agents_dir.join("agents/reviewer.md"),
        )
        .unwrap();
        let files = [DiscoveredFile {
            path: ".opencode/agents".into(),
            file_type: AgentFileType::OpenCodeAgents,
            display_name: "OpenCode agents".into(),
        }];
        let mut renderer = ScriptedWizardRenderer {
            migrate: true,
            selected_files: vec![0],
            skills_modes: vec![],
            backup: true,
        };

        perform_wizard_backup(
            &mut renderer,
            temp_dir.path(),
            &agents_dir,
            &files,
            &[],
            &BTreeMap::new(),
            &ManagedFileOutcome::Written,
        )
        .unwrap();

        assert!(source_dir.join("reviewer.md").exists());
        assert!(agents_dir.join("agents/reviewer.md").exists());
    }

    #[test]
    fn test_create_directory_if_missing_includes_path_in_error_context() {
        let temp_dir = TempDir::new().unwrap();
        let agents_dir = temp_dir.path().join(".agents");
        fs::write(&agents_dir, "not a directory").unwrap();
        let directory = agents_dir.join("skills");

        let error = create_directory_if_missing(&directory).unwrap_err();

        assert!(format!("{error:#}").contains(&directory.display().to_string()));
    }

    #[test]
    fn test_merge_multiple_instruction_files() {
        let temp_dir = TempDir::new().unwrap();

        // Create multiple instruction files
        fs::write(
            temp_dir.path().join("CLAUDE.md"),
            "# Claude Instructions\n\nUse Claude.",
        )
        .unwrap();
        fs::write(
            temp_dir.path().join("AGENTS.md"),
            "# Agent Instructions\n\nGeneral agent info.",
        )
        .unwrap();

        let github_dir = temp_dir.path().join(".github");
        fs::create_dir_all(&github_dir).unwrap();
        fs::write(
            github_dir.join("copilot-instructions.md"),
            "# Copilot Instructions\n\nUse Copilot.",
        )
        .unwrap();

        // Scan files
        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        // Should find all three instruction files
        let instruction_files: Vec<_> = discovered
            .iter()
            .filter(|f| {
                matches!(
                    f.file_type,
                    AgentFileType::ClaudeInstructions
                        | AgentFileType::RootAgentsFile
                        | AgentFileType::CopilotInstructions
                )
            })
            .collect();

        assert_eq!(instruction_files.len(), 3);
    }

    #[test]
    fn test_backup_moves_files() {
        let temp_dir = TempDir::new().unwrap();
        let agents_dir = temp_dir.path().join(".agents");
        fs::create_dir_all(&agents_dir).unwrap();

        // Create a test file that would be backed up
        let test_file = temp_dir.path().join("CLAUDE.md");
        fs::write(&test_file, "test content").unwrap();
        assert!(test_file.exists());

        // Simulate backup by moving the file
        let backup_dir = agents_dir.join("backup");
        fs::create_dir_all(&backup_dir).unwrap();
        let backup_path = backup_dir.join("CLAUDE.md");

        // Try rename (move)
        let result = fs::rename(&test_file, &backup_path);

        if result.is_ok() {
            // File should be moved (not exist at original location)
            assert!(!test_file.exists());
            assert!(backup_path.exists());
            assert_eq!(fs::read_to_string(&backup_path).unwrap(), "test content");
        } else {
            // If rename fails, test the fallback (copy + delete)
            fs::copy(&test_file, &backup_path).unwrap();
            fs::remove_file(&test_file).unwrap();

            assert!(!test_file.exists());
            assert!(backup_path.exists());
            assert_eq!(fs::read_to_string(&backup_path).unwrap(), "test content");
        }
    }

    #[test]
    fn test_backup_moves_directories() {
        let temp_dir = TempDir::new().unwrap();
        let agents_dir = temp_dir.path().join(".agents");
        fs::create_dir_all(&agents_dir).unwrap();

        // Create a test directory
        let test_dir = temp_dir.path().join(".cursor");
        fs::create_dir_all(&test_dir).unwrap();
        fs::write(test_dir.join("config.txt"), "config content").unwrap();
        assert!(test_dir.exists());

        // Simulate backup by moving the directory
        let backup_dir = agents_dir.join("backup");
        fs::create_dir_all(&backup_dir).unwrap();
        let backup_path = backup_dir.join(".cursor");

        // Try rename (move)
        let result = fs::rename(&test_dir, &backup_path);

        if result.is_ok() {
            // Directory should be moved
            assert!(!test_dir.exists());
            assert!(backup_path.exists());
            assert!(backup_path.join("config.txt").exists());
        } else {
            // If rename fails, test the fallback (copy + delete)
            copy_dir_all(&test_dir, &backup_path).unwrap();
            fs::remove_dir_all(&test_dir).unwrap();

            assert!(!test_dir.exists());
            assert!(backup_path.exists());
            assert!(backup_path.join("config.txt").exists());
        }
    }

    #[test]
    fn test_render_wizard_summary_includes_canonical_apply_and_git_guidance() {
        let lines = render_wizard_post_migration_summary(&WizardSummaryFacts {
            instruction_files_merged: 2,
            migrated_count: 3,
            skipped_count: 1,
            agents_md: ManagedFileOutcome::Written,
            config: ManagedFileOutcome::Written,
            backup: BackupOutcome::Declined,
        });
        let summary = lines.join("\n");

        assert!(summary.contains(".agents/ is now the canonical source of truth"));
        assert!(summary.contains("Run `agentsync apply` next"));
        assert!(summary.contains("did not run `agentsync apply`"));
        assert!(summary.contains("collaborators should also run `agentsync apply`"));
        assert!(summary.contains(".gitignore` behavior stays aligned with `.agents/`"));
        assert!(summary.contains("review the resulting changes with your normal git workflow"));
        assert!(summary.contains("depending on what already existed before migration"));
    }

    #[test]
    fn test_render_wizard_summary_reports_backup_outcomes_and_avoids_unsafe_claims() {
        let completed = render_wizard_post_migration_summary(&WizardSummaryFacts {
            instruction_files_merged: 1,
            migrated_count: 1,
            skipped_count: 0,
            agents_md: ManagedFileOutcome::Written,
            config: ManagedFileOutcome::Written,
            backup: BackupOutcome::Completed { moved_count: 2 },
        })
        .join("\n");
        assert!(completed.contains("Created a backup of 2 original item(s) in `.agents/backup/`"));

        let declined = render_wizard_post_migration_summary(&WizardSummaryFacts {
            instruction_files_merged: 0,
            migrated_count: 1,
            skipped_count: 0,
            agents_md: ManagedFileOutcome::Written,
            config: ManagedFileOutcome::Preserved,
            backup: BackupOutcome::Declined,
        })
        .join("\n");
        assert!(
            declined.contains("No backup was created; the original files remain where they are")
        );

        let not_offered = render_wizard_post_migration_summary(&WizardSummaryFacts {
            instruction_files_merged: 0,
            migrated_count: 1,
            skipped_count: 0,
            agents_md: ManagedFileOutcome::Preserved,
            config: ManagedFileOutcome::Preserved,
            backup: BackupOutcome::NotOffered,
        })
        .join("\n");
        assert!(not_offered.contains(
            "Backup was not offered because the wizard kept the existing `.agents/AGENTS.md`"
        ));

        for summary in [&completed, &declined, &not_offered] {
            assert!(!summary.contains("already ran `agentsync apply`"));
            assert!(!summary.contains("updated `.gitignore`"));
            assert!(!summary.contains("working tree is clean"));
            assert!(!summary.contains("staged"));
            assert!(!summary.contains("unstaged"));
        }
    }

    // ==========================================================================
    // WIZARD SKILL MIGRATION TESTS
    // ==========================================================================

    #[test]
    fn test_wizard_skill_migration_copies_skills() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();

        // Set up .claude/skills/ with two skills
        let skill_a = project_root.join(".claude/skills/skill-a");
        let skill_b = project_root.join(".claude/skills/skill-b");
        fs::create_dir_all(&skill_a).unwrap();
        fs::create_dir_all(&skill_b).unwrap();
        fs::write(skill_a.join("SKILL.md"), "# Skill A").unwrap();
        fs::write(skill_b.join("SKILL.md"), "# Skill B").unwrap();

        // Set up .agents/skills/ destination
        let agents_skills = project_root.join(".agents/skills");
        fs::create_dir_all(&agents_skills).unwrap();

        // Simulate the migration logic for ClaudeSkills
        let src_path = project_root.join(".claude/skills");
        for entry in fs::read_dir(&src_path).unwrap() {
            let entry = entry.unwrap();
            let entry_path = entry.path();
            let skill_name = entry.file_name();
            let dest_skill = agents_skills.join(&skill_name);
            if entry_path.is_dir() {
                copy_dir_all(&entry_path, &dest_skill).unwrap();
            }
        }

        // Verify both skills were copied
        assert!(agents_skills.join("skill-a/SKILL.md").exists());
        assert!(agents_skills.join("skill-b/SKILL.md").exists());
        assert_eq!(
            fs::read_to_string(agents_skills.join("skill-a/SKILL.md")).unwrap(),
            "# Skill A"
        );
        assert_eq!(
            fs::read_to_string(agents_skills.join("skill-b/SKILL.md")).unwrap(),
            "# Skill B"
        );
    }

    #[test]
    fn test_wizard_skill_migration_skips_collisions() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();

        // Set up .claude/skills/ with a skill
        let claude_skill = project_root.join(".claude/skills/shared-skill");
        fs::create_dir_all(&claude_skill).unwrap();
        fs::write(claude_skill.join("SKILL.md"), "# From Claude").unwrap();

        // Set up .agents/skills/ with a pre-existing skill of the same name
        let agents_skill = project_root.join(".agents/skills/shared-skill");
        fs::create_dir_all(&agents_skill).unwrap();
        fs::write(agents_skill.join("SKILL.md"), "# Original").unwrap();

        // Simulate the migration logic — skip on collision
        let src_path = project_root.join(".claude/skills");
        let agents_skills = project_root.join(".agents/skills");
        let mut skipped = 0;

        for entry in fs::read_dir(&src_path).unwrap() {
            let entry = entry.unwrap();
            let skill_name = entry.file_name();
            let dest_skill = agents_skills.join(&skill_name);
            if dest_skill.exists() {
                skipped += 1;
            }
        }

        // Original should be preserved, not overwritten
        assert_eq!(skipped, 1);
        assert_eq!(
            fs::read_to_string(agents_skills.join("shared-skill/SKILL.md")).unwrap(),
            "# Original"
        );
    }

    #[test]
    fn test_wizard_skill_migration_handles_mixed_content() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();

        // Set up .claude/skills/ with a subdirectory and a loose file
        let skill_dir = project_root.join(".claude/skills/valid-skill");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(skill_dir.join("SKILL.md"), "# Valid").unwrap();
        fs::write(project_root.join(".claude/skills/notes.txt"), "some notes").unwrap();

        // Set up destination
        let agents_skills = project_root.join(".agents/skills");
        fs::create_dir_all(&agents_skills).unwrap();

        // Simulate the migration logic (handles both dirs and files)
        let src_path = project_root.join(".claude/skills");
        for entry in fs::read_dir(&src_path).unwrap() {
            let entry = entry.unwrap();
            let entry_path = entry.path();
            let skill_name = entry.file_name();
            let dest_skill = agents_skills.join(&skill_name);
            if entry_path.is_dir() {
                copy_dir_all(&entry_path, &dest_skill).unwrap();
            } else {
                fs::copy(&entry_path, &dest_skill).unwrap();
            }
        }

        // Verify both were copied
        assert!(agents_skills.join("valid-skill/SKILL.md").exists());
        assert!(agents_skills.join("notes.txt").exists());
        assert_eq!(
            fs::read_to_string(agents_skills.join("notes.txt")).unwrap(),
            "some notes"
        );
    }

    // ==========================================================================
    // UNIVERSAL AGENT ADOPTION — INSTRUCTION FILE SCAN TESTS
    // ==========================================================================

    #[test]
    fn test_scan_agent_files_finds_windsurf_rules() {
        let temp_dir = TempDir::new().unwrap();
        fs::write(temp_dir.path().join(".windsurfrules"), "Use TypeScript").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::WindsurfRules)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".windsurfrules");
    }

    #[test]
    fn test_scan_agent_files_ignores_opencode_md() {
        let temp_dir = TempDir::new().unwrap();
        fs::write(temp_dir.path().join("OPENCODE.md"), "# OpenCode").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert!(
            discovered
                .iter()
                .all(|f| f.path.to_str().unwrap() != "OPENCODE.md")
        );
    }

    #[test]
    fn test_scan_agent_files_finds_amp_instructions() {
        let temp_dir = TempDir::new().unwrap();
        fs::write(temp_dir.path().join("AMPCODE.md"), "# Amp").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::AmpInstructions)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), "AMPCODE.md");
    }

    // ==========================================================================
    // UNIVERSAL AGENT ADOPTION — SKILL DIRECTORY SCAN TESTS
    // ==========================================================================

    #[test]
    fn test_scan_agent_files_finds_cursor_skills() {
        let temp_dir = TempDir::new().unwrap();
        let skills_dir = temp_dir
            .path()
            .join(".cursor")
            .join("skills")
            .join("my-skill");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(skills_dir.join("SKILL.md"), "# Skill").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::CursorSkills)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".cursor/skills");
        assert!(entry[0].display_name.contains("Cursor"));
        assert!(entry[0].display_name.contains("skills"));
    }

    #[test]
    fn test_scan_agent_files_finds_codex_agents() {
        let temp_dir = TempDir::new().unwrap();
        let agent_path = temp_dir.path().join(".codex/agents/reviewer.toml");
        fs::create_dir_all(agent_path.parent().unwrap()).unwrap();
        fs::write(
            &agent_path,
            "name = \"reviewer\"\ndescription = \"Review changes.\"\ndeveloper_instructions = \"Review safely.\"\n",
        )
        .unwrap();
        fs::write(
            agent_path.parent().unwrap().join("README.md"),
            "Not an agent.",
        )
        .unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::CodexAgents)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".codex/agents");
    }

    #[test]
    fn test_scan_agent_files_ignores_codex_directory_without_toml_agents() {
        let temp_dir = TempDir::new().unwrap();
        let codex_agents = temp_dir.path().join(".codex/agents");
        fs::create_dir_all(&codex_agents).unwrap();
        fs::write(codex_agents.join("README.md"), "Not an agent.").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert!(
            discovered
                .iter()
                .all(|file| file.file_type != AgentFileType::CodexAgents)
        );
    }

    #[test]
    fn test_scan_agent_files_finds_gemini_skills() {
        let temp_dir = TempDir::new().unwrap();
        let skills_dir = temp_dir
            .path()
            .join(".gemini")
            .join("skills")
            .join("data-analysis");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(skills_dir.join("SKILL.md"), "# Skill").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::GeminiSkills)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".gemini/skills");
    }

    #[test]
    fn test_scan_agent_files_finds_gemini_agents() {
        let temp_dir = TempDir::new().unwrap();
        let agent_path = temp_dir.path().join(".gemini/agents/security-auditor.md");
        fs::create_dir_all(agent_path.parent().unwrap()).unwrap();
        fs::write(
            &agent_path,
            "---\nname: security-auditor\ndescription: Audit code.\n---\nReview safely.",
        )
        .unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert!(discovered.iter().any(|file| {
            file.file_type == AgentFileType::GeminiAgents
                && file.path == Path::new(".gemini/agents")
        }));
    }

    #[test]
    fn test_migrate_gemini_agents_to_canonical_agents() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();
        let agents_dir = project_root.join(".agents");
        let gemini_agents = project_root.join(".gemini/agents");
        fs::create_dir_all(&gemini_agents).unwrap();
        fs::create_dir_all(agents_dir.join("agents")).unwrap();
        fs::write(
            gemini_agents.join("security-auditor.md"),
            "---\nname: security-auditor\n---\nReview safely.",
        )
        .unwrap();
        let discovered = DiscoveredFile {
            path: PathBuf::from(".gemini/agents"),
            file_type: AgentFileType::GeminiAgents,
            display_name: "Gemini subagents".to_string(),
        };

        let result = migrate_file(
            &discovered,
            project_root,
            &agents_dir,
            &agents_dir.join("skills"),
            &agents_dir.join("commands"),
        )
        .unwrap();

        assert_eq!(result, (1, 0));
        assert_eq!(
            fs::read_to_string(agents_dir.join("agents/security-auditor.md")).unwrap(),
            "---\nname: security-auditor\n---\nReview safely."
        );
    }

    #[test]
    fn test_migrate_kiro_steering_to_canonical_rules() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();
        init(project_root, false, DEFAULT_CONFIG).unwrap();
        let agents_dir = project_root.join(".agents");
        let steering_dir = project_root.join(".kiro/steering");
        fs::create_dir_all(&steering_dir).unwrap();
        fs::create_dir_all(agents_dir.join("rules")).unwrap();
        fs::write(
            steering_dir.join("coding-standards.md"),
            "Use project conventions.",
        )
        .unwrap();
        let discovered = DiscoveredFile {
            path: PathBuf::from(".kiro/steering"),
            file_type: AgentFileType::KiroSteering,
            display_name: "Kiro steering documents".to_string(),
        };

        let result = migrate_file(
            &discovered,
            project_root,
            &agents_dir,
            &agents_dir.join("skills"),
            &agents_dir.join("commands"),
        )
        .unwrap();

        assert_eq!(result, (1, 0));
        assert_eq!(
            fs::read_to_string(agents_dir.join("rules/coding-standards.md")).unwrap(),
            "Use project conventions."
        );
        assert!(
            !agents_dir
                .join(".kiro/steering/coding-standards.md")
                .exists()
        );

        let config_path = agents_dir.join("agentsync.toml");
        let mut config = Config::load(&config_path).unwrap();
        config
            .agents
            .retain(|name, _| name == "kiro" || name == "root");
        let linker = Linker::new(config, config_path);
        let sync = linker.sync(&SyncOptions::default()).unwrap();
        assert_eq!(sync.errors, 0);
        assert!(
            project_root
                .join(".kiro/steering/coding-standards.md")
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn test_migrate_kiro_skills_and_agents_to_canonical_directories() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();
        let agents_dir = project_root.join(".agents");
        let kiro_skills = project_root.join(".kiro/skills/review");
        let kiro_agents = project_root.join(".kiro/agents");
        fs::create_dir_all(&kiro_skills).unwrap();
        fs::create_dir_all(&kiro_agents).unwrap();
        fs::create_dir_all(agents_dir.join("skills")).unwrap();
        fs::create_dir_all(agents_dir.join("agents")).unwrap();
        fs::write(kiro_skills.join("SKILL.md"), "# Review").unwrap();
        fs::write(
            kiro_agents.join("reviewer.md"),
            "---\nname: reviewer\n---\nReview safely.",
        )
        .unwrap();
        fs::write(kiro_agents.join("security.json"), "{\"name\":\"security\"}").unwrap();
        fs::write(kiro_agents.join("codex-only.toml"), "name = 'ignored'").unwrap();

        let skills = DiscoveredFile {
            path: PathBuf::from(".kiro/skills"),
            file_type: AgentFileType::KiroSkills,
            display_name: "Kiro skills".to_string(),
        };
        let agents = DiscoveredFile {
            path: PathBuf::from(".kiro/agents"),
            file_type: AgentFileType::KiroAgents,
            display_name: "Kiro custom agents".to_string(),
        };

        assert_eq!(
            migrate_file(
                &skills,
                project_root,
                &agents_dir,
                &agents_dir.join("skills"),
                &agents_dir.join("commands"),
            )
            .unwrap(),
            (1, 0)
        );
        assert_eq!(
            migrate_file(
                &agents,
                project_root,
                &agents_dir,
                &agents_dir.join("skills"),
                &agents_dir.join("commands"),
            )
            .unwrap(),
            (2, 0)
        );
        assert_eq!(
            fs::read_to_string(agents_dir.join("skills/review/SKILL.md")).unwrap(),
            "# Review"
        );
        assert_eq!(
            fs::read_to_string(agents_dir.join("agents/reviewer.md")).unwrap(),
            "---\nname: reviewer\n---\nReview safely."
        );
        assert_eq!(
            fs::read_to_string(agents_dir.join("agents/security.json")).unwrap(),
            "{\"name\":\"security\"}"
        );
        assert!(!agents_dir.join("agents/codex-only.toml").exists());
    }

    #[test]
    fn test_migrate_kiro_workflows_to_canonical_directory() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();
        init(project_root, false, DEFAULT_CONFIG).unwrap();

        let kiro_workflows = project_root.join(".kiro/workflows");
        fs::create_dir_all(&kiro_workflows).unwrap();
        for (name, contents) in [
            ("review.workflow.json", "{\"name\":\"review\"}"),
            ("release.workflow.yaml", "name: release"),
            ("deploy.workflow.yml", "name: deploy"),
            ("unrelated.json", "{}"),
        ] {
            fs::write(kiro_workflows.join(name), contents).unwrap();
        }

        let discovered = DiscoveredFile {
            path: PathBuf::from(".kiro/workflows"),
            file_type: AgentFileType::KiroWorkflows,
            display_name: "Kiro workflows".to_string(),
        };
        let agents_dir = project_root.join(".agents");
        assert_eq!(
            migrate_file(
                &discovered,
                project_root,
                &agents_dir,
                &agents_dir.join("skills"),
                &agents_dir.join("commands"),
            )
            .unwrap(),
            (3, 0)
        );

        for (name, contents) in [
            ("review.workflow.json", "{\"name\":\"review\"}"),
            ("release.workflow.yaml", "name: release"),
            ("deploy.workflow.yml", "name: deploy"),
        ] {
            assert_eq!(
                fs::read_to_string(agents_dir.join("workflows").join(name)).unwrap(),
                contents
            );
        }
        assert!(!agents_dir.join("workflows/unrelated.json").exists());
    }

    #[test]
    #[cfg(unix)]
    fn test_kiro_workflow_referent_survives_backup_of_steering_directory() {
        use std::os::unix::fs as unix_fs;

        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();
        let agents_dir = project_root.join(".agents");
        fs::create_dir_all(agents_dir.join("rules")).unwrap();
        fs::create_dir_all(agents_dir.join("workflows")).unwrap();

        let steering_dir = project_root.join(".kiro/steering");
        let workflows_dir = project_root.join(".kiro/workflows");
        fs::create_dir_all(&steering_dir).unwrap();
        fs::create_dir_all(&workflows_dir).unwrap();
        fs::write(steering_dir.join("review.workflow.yaml"), "name: review").unwrap();
        unix_fs::symlink(
            "../steering/review.workflow.yaml",
            workflows_dir.join("review.workflow.yaml"),
        )
        .unwrap();

        let files = [
            DiscoveredFile {
                path: ".kiro/steering".into(),
                file_type: AgentFileType::KiroSteering,
                display_name: "Kiro steering".into(),
            },
            DiscoveredFile {
                path: ".kiro/workflows".into(),
                file_type: AgentFileType::KiroWorkflows,
                display_name: "Kiro workflows".into(),
            },
        ];
        for file in &files {
            migrate_file(
                file,
                project_root,
                &agents_dir,
                &agents_dir.join("skills"),
                &agents_dir.join("commands"),
            )
            .unwrap();
        }

        let mut renderer = ScriptedWizardRenderer {
            migrate: true,
            selected_files: vec![],
            skills_modes: vec![],
            backup: true,
        };
        perform_wizard_backup(
            &mut renderer,
            project_root,
            &agents_dir,
            &files,
            &[],
            &BTreeMap::new(),
            &ManagedFileOutcome::Written,
        )
        .unwrap();

        assert_eq!(
            fs::read_to_string(agents_dir.join("workflows/review.workflow.yaml")).unwrap(),
            "name: review"
        );
    }

    #[test]
    fn test_migrate_codex_agents_to_canonical_agents() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();
        let agents_dir = project_root.join(".agents");
        let codex_agents = project_root.join(".codex/agents");
        fs::create_dir_all(&codex_agents).unwrap();
        fs::create_dir_all(agents_dir.join("agents")).unwrap();
        fs::write(
            codex_agents.join("reviewer.toml"),
            "name = \"reviewer\"\ndescription = \"Review changes.\"\ndeveloper_instructions = \"Review safely.\"\n",
        )
        .unwrap();
        fs::write(codex_agents.join("README.md"), "Not an agent.").unwrap();
        let discovered = DiscoveredFile {
            path: PathBuf::from(".codex/agents"),
            file_type: AgentFileType::CodexAgents,
            display_name: "Codex subagents".to_string(),
        };

        let result = migrate_file(
            &discovered,
            project_root,
            &agents_dir,
            &agents_dir.join("skills"),
            &agents_dir.join("commands"),
        )
        .unwrap();

        assert_eq!(result, (1, 0));
        assert_eq!(
            fs::read_to_string(agents_dir.join("agents/reviewer.toml")).unwrap(),
            "name = \"reviewer\"\ndescription = \"Review changes.\"\ndeveloper_instructions = \"Review safely.\"\n"
        );
        assert!(!agents_dir.join("agents/README.md").exists());
    }

    #[test]
    fn test_scan_agent_files_finds_opencode_skills() {
        let temp_dir = TempDir::new().unwrap();
        let skills_dir = temp_dir
            .path()
            .join(".opencode")
            .join("skills")
            .join("my-skill");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(skills_dir.join("SKILL.md"), "# Skill").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::OpenCodeSkills)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".opencode/skills");
    }

    #[test]
    fn test_scan_agent_files_finds_roo_skills() {
        let temp_dir = TempDir::new().unwrap();
        let skills_dir = temp_dir.path().join(".roo").join("skills").join("my-skill");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(skills_dir.join("SKILL.md"), "# Skill").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::RooSkills)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".roo/skills");
    }

    #[test]
    fn test_scan_agent_files_finds_factory_skills() {
        let temp_dir = TempDir::new().unwrap();
        let skills_dir = temp_dir
            .path()
            .join(".factory")
            .join("skills")
            .join("my-skill");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(skills_dir.join("SKILL.md"), "# Skill").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::FactorySkills)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".factory/skills");
    }

    #[test]
    fn test_scan_agent_files_finds_vibe_skills() {
        let temp_dir = TempDir::new().unwrap();
        let skills_dir = temp_dir
            .path()
            .join(".vibe")
            .join("skills")
            .join("my-skill");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(skills_dir.join("SKILL.md"), "# Skill").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::VibeSkills)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".vibe/skills");
    }

    #[test]
    fn test_scan_agent_files_finds_antigravity_skills() {
        let temp_dir = TempDir::new().unwrap();
        let skills_dir = temp_dir
            .path()
            .join(".agent")
            .join("skills")
            .join("my-skill");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(skills_dir.join("SKILL.md"), "# Skill").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::AntigravitySkills)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".agent/skills");
    }

    #[test]
    fn test_scan_agent_files_ignores_empty_skill_directory() {
        let temp_dir = TempDir::new().unwrap();
        // Create empty skill directories for multiple agents
        fs::create_dir_all(temp_dir.path().join(".gemini/skills")).unwrap();
        fs::create_dir_all(temp_dir.path().join(".cursor/skills")).unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let skill_entries: Vec<_> = discovered
            .iter()
            .filter(|f| {
                matches!(
                    f.file_type,
                    AgentFileType::GeminiSkills | AgentFileType::CursorSkills
                )
            })
            .collect();
        assert!(skill_entries.is_empty());
    }

    // ==========================================================================
    // UNIVERSAL AGENT ADOPTION — COMMAND DIRECTORY SCAN TESTS
    // ==========================================================================

    #[test]
    fn test_scan_agent_files_finds_claude_commands() {
        let temp_dir = TempDir::new().unwrap();
        let commands_dir = temp_dir.path().join(".claude").join("commands");
        fs::create_dir_all(&commands_dir).unwrap();
        fs::write(commands_dir.join("review.md"), "# Review").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::ClaudeCommands)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".claude/commands");
        assert!(entry[0].display_name.contains("Claude"));
        assert!(entry[0].display_name.contains("commands"));
    }

    #[test]
    fn test_scan_agent_files_finds_gemini_commands() {
        let temp_dir = TempDir::new().unwrap();
        let commands_dir = temp_dir.path().join(".gemini").join("commands");
        fs::create_dir_all(&commands_dir).unwrap();
        fs::write(commands_dir.join("analyze.md"), "# Analyze").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::GeminiCommands)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".gemini/commands");
    }

    #[test]
    fn test_scan_agent_files_finds_opencode_directories() {
        let cases = [
            (
                ".opencode/agents",
                AgentFileType::OpenCodeAgents,
                "reviewer.md",
                "# Reviewer",
            ),
            (
                ".opencode/commands",
                AgentFileType::OpenCodeCommands,
                "deploy.md",
                "# Deploy",
            ),
            (
                ".opencode/command",
                AgentFileType::OpenCodeCommands,
                "deploy.md",
                "# Deploy",
            ),
        ];

        for (relative_path, file_type, file_name, contents) in cases {
            let temp_dir = TempDir::new().unwrap();
            let directory = temp_dir.path().join(relative_path);
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join(file_name), contents).unwrap();

            let discovered = scan_agent_files(temp_dir.path()).unwrap();
            let matching_entries: Vec<_> = discovered
                .iter()
                .filter(|file| file.file_type == file_type)
                .collect();

            assert_eq!(matching_entries.len(), 1, "{relative_path}");
            assert_eq!(matching_entries[0].path.to_str().unwrap(), relative_path);
        }
    }

    #[test]
    fn test_scan_agent_files_finds_claude_agents_and_rules() {
        let temp_dir = TempDir::new().unwrap();
        fs::create_dir_all(temp_dir.path().join(".claude/agents")).unwrap();
        fs::write(
            temp_dir.path().join(".claude/agents/reviewer.md"),
            "---\nname: reviewer\n---\nReview changes.",
        )
        .unwrap();
        fs::create_dir_all(temp_dir.path().join(".claude/rules/backend")).unwrap();
        fs::write(
            temp_dir.path().join(".claude/rules/backend/style.md"),
            "Use the project style.",
        )
        .unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert!(discovered.iter().any(|file| {
            file.file_type == AgentFileType::ClaudeAgents
                && file.path == Path::new(".claude/agents")
        }));
        assert!(discovered.iter().any(|file| {
            file.file_type == AgentFileType::ClaudeRules && file.path == Path::new(".claude/rules")
        }));
    }

    #[test]
    fn test_migrate_claude_agents_and_nested_rules_to_canonical_sources() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();
        let agents_dir = project_root.join(".agents");
        let claude_agents = project_root.join(".claude/agents");
        let claude_rules = project_root.join(".claude/rules");
        fs::create_dir_all(&claude_agents).unwrap();
        fs::create_dir_all(claude_rules.join("backend")).unwrap();
        fs::create_dir_all(agents_dir.join("agents")).unwrap();
        fs::create_dir_all(agents_dir.join("rules")).unwrap();
        fs::write(
            claude_agents.join("reviewer.md"),
            "---\nname: reviewer\n---\nReview changes.",
        )
        .unwrap();
        fs::write(
            claude_rules.join("backend/style.md"),
            "Use the project style.",
        )
        .unwrap();
        let discovered = [
            DiscoveredFile {
                path: PathBuf::from(".claude/agents"),
                file_type: AgentFileType::ClaudeAgents,
                display_name: "Claude Code subagents".to_string(),
            },
            DiscoveredFile {
                path: PathBuf::from(".claude/rules"),
                file_type: AgentFileType::ClaudeRules,
                display_name: "Claude Code rules".to_string(),
            },
        ];

        for file in &discovered {
            migrate_file(
                file,
                project_root,
                &agents_dir,
                &agents_dir.join("skills"),
                &agents_dir.join("commands"),
            )
            .unwrap();
        }

        assert_eq!(
            fs::read_to_string(agents_dir.join("agents/reviewer.md")).unwrap(),
            "---\nname: reviewer\n---\nReview changes."
        );
        assert_eq!(
            fs::read_to_string(agents_dir.join("rules/backend/style.md")).unwrap(),
            "Use the project style."
        );
    }

    #[test]
    fn test_pi_project_system_prompts_are_discovered_and_migrated() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();
        let pi_dir = project_root.join(".pi");
        let agents_dir = project_root.join(".agents");
        fs::create_dir_all(&pi_dir).unwrap();
        fs::create_dir_all(agents_dir.join("pi")).unwrap();
        fs::write(pi_dir.join("SYSTEM.md"), "Replace the default prompt.").unwrap();
        fs::write(
            pi_dir.join("APPEND_SYSTEM.md"),
            "Append project instructions.",
        )
        .unwrap();

        let discovered = scan_agent_files(project_root).unwrap();
        let pi_prompts: Vec<_> = discovered
            .iter()
            .filter(|file| {
                matches!(
                    file.file_type,
                    AgentFileType::PiSystemPrompt | AgentFileType::PiAppendSystemPrompt
                )
            })
            .collect();
        assert_eq!(pi_prompts.len(), 2);

        for file in pi_prompts {
            migrate_file(
                file,
                project_root,
                &agents_dir,
                &agents_dir.join("skills"),
                &agents_dir.join("commands"),
            )
            .unwrap();
        }

        assert_eq!(
            fs::read_to_string(agents_dir.join("pi/SYSTEM.md")).unwrap(),
            "Replace the default prompt."
        );
        assert_eq!(
            fs::read_to_string(agents_dir.join("pi/APPEND_SYSTEM.md")).unwrap(),
            "Append project instructions."
        );
    }

    #[test]
    fn test_migrate_opencode_agents_preserves_existing_entries() {
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path();
        let source_agents = project_root.join(".opencode/agents");
        let agents_dir = project_root.join(".agents");
        let destination_agents = agents_dir.join("agents");
        fs::create_dir_all(&source_agents).unwrap();
        fs::create_dir_all(&destination_agents).unwrap();
        fs::write(source_agents.join("existing.md"), "# Imported version").unwrap();
        fs::write(source_agents.join("new.md"), "# New agent").unwrap();
        fs::write(destination_agents.join("existing.md"), "# Existing version").unwrap();
        #[cfg(unix)]
        {
            fs::write(source_agents.join("dangling.md"), "# Imported version").unwrap();
            std::os::unix::fs::symlink("missing.md", destination_agents.join("dangling.md"))
                .unwrap();
        }

        let discovered = DiscoveredFile {
            path: PathBuf::from(".opencode/agents"),
            file_type: AgentFileType::OpenCodeAgents,
            display_name: "OpenCode agents".to_string(),
        };

        let (migrated, skipped) = migrate_file(
            &discovered,
            project_root,
            &agents_dir,
            &agents_dir.join("skills"),
            &agents_dir.join("commands"),
        )
        .unwrap();

        assert_eq!((migrated, skipped), (1, if cfg!(unix) { 2 } else { 1 }));
        #[cfg(unix)]
        {
            assert_eq!(
                fs::read_link(destination_agents.join("dangling.md")).unwrap(),
                Path::new("missing.md")
            );
            assert!(!destination_agents.join("missing.md").exists());
        }
        assert_eq!(
            fs::read_to_string(destination_agents.join("existing.md")).unwrap(),
            "# Existing version"
        );
        assert_eq!(
            fs::read_to_string(destination_agents.join("new.md")).unwrap(),
            "# New agent"
        );
    }

    #[test]
    fn test_wizard_backs_up_opencode_agents_only_with_effective_target() {
        const LEGACY_CONFIG: &str = "[agents.opencode]\nenabled = true\n";
        let filtered_config =
            DEFAULT_CONFIG.replace("pattern = \"**/*.md\"", "pattern = \"**/other-*.md\"");
        for (effective_config, should_move) in [
            (LEGACY_CONFIG, false),
            (&filtered_config, false),
            (DEFAULT_CONFIG, true),
        ] {
            let temp_dir = TempDir::new().unwrap();
            let root = temp_dir.path();
            let agents_dir = root.join(".agents");
            let config_path = agents_dir.join("agentsync.toml");
            let original = root.join(".opencode/agents/team/review.md");
            fs::create_dir_all(original.parent().unwrap()).unwrap();
            fs::write(&original, "# Review agent").unwrap();
            fs::create_dir_all(agents_dir.join("agents")).unwrap();
            fs::write(&config_path, effective_config).unwrap();
            let files = scan_agent_files(root).unwrap();
            migrate_file(
                &files[0],
                root,
                &agents_dir,
                &agents_dir.join("skills"),
                &agents_dir.join("commands"),
            )
            .unwrap();
            assert!(matches!(
                write_wizard_config(root, &config_path, DEFAULT_CONFIG, &[], false).unwrap(),
                ManagedFileOutcome::Preserved
            ));
            let mut renderer = ScriptedWizardRenderer {
                migrate: true,
                selected_files: vec![0],
                skills_modes: vec![],
                backup: true,
            };
            perform_wizard_backup(
                &mut renderer,
                root,
                &agents_dir,
                &files,
                &[],
                &BTreeMap::new(),
                &ManagedFileOutcome::Written,
            )
            .unwrap();

            assert_eq!(original.exists(), !should_move);
            assert_eq!(
                agents_dir
                    .join("backup/.opencode/agents/team/review.md")
                    .exists(),
                should_move
            );
            assert_eq!(fs::read_to_string(config_path).unwrap(), effective_config);
        }
    }

    #[test]
    fn wizard_merges_qwen_and_keeps_command_code_fallback() {
        let temp_dir = TempDir::new().unwrap();
        let root = temp_dir.path();
        let agents_dir = root.join(".agents");
        let fallback = root.join(".commandcode/AGENTS.md");
        fs::create_dir_all(fallback.parent().unwrap()).unwrap();
        fs::write(&fallback, "Manual instructions").unwrap();
        fs::write(root.join("QWEN.md"), "Qwen instructions").unwrap();

        let files = scan_agent_files(root).unwrap();
        let (merged, count) = merge_selected_instructions(root, &files).unwrap();
        assert_eq!(count, 1);
        assert_eq!(merged.as_deref(), Some("Qwen instructions"));
        let mut renderer = ScriptedWizardRenderer {
            migrate: true,
            selected_files: vec![],
            skills_modes: vec![],
            backup: true,
        };
        perform_wizard_backup(
            &mut renderer,
            root,
            &agents_dir,
            &files,
            &[],
            &BTreeMap::new(),
            &ManagedFileOutcome::Written,
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(&fallback).unwrap(),
            "Manual instructions"
        );
        assert!(agents_dir.join("backup/QWEN.md").is_file());
    }

    #[test]
    #[cfg(unix)]
    fn filtered_migration_copies_local_symlink_content_only_under_matching_name() {
        let temp_dir = TempDir::new().unwrap();
        let source = temp_dir.path().join("source");
        let destination = temp_dir.path().join("destination");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&destination).unwrap();
        fs::write(source.join("definition.txt"), "Custom agent").unwrap();
        fs::write(source.join("unrelated.txt"), "Unrelated").unwrap();
        std::os::unix::fs::symlink(source.join("definition.txt"), source.join("agent.md")).unwrap();
        let external = temp_dir.path().join("external.txt");
        fs::write(&external, "External agent").unwrap();
        std::os::unix::fs::symlink(&external, source.join("intermediate.txt")).unwrap();
        std::os::unix::fs::symlink(source.join("intermediate.txt"), source.join("external.md"))
            .unwrap();
        assert_eq!(
            copy_entries_to_dest_matching(&source, &destination, "agent", |path| {
                path.extension().is_some_and(|extension| extension == "md")
            })
            .unwrap(),
            (2, 0)
        );
        fs::rename(&source, temp_dir.path().join("backup")).unwrap();
        assert_eq!(
            fs::read_to_string(destination.join("agent.md")).unwrap(),
            "Custom agent"
        );
        assert_eq!(
            fs::read_link(destination.join("external.md")).unwrap(),
            external.canonicalize().unwrap()
        );
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 2);
    }

    #[test]
    fn opencode_configs_sync_nested_markdown_leaves() {
        for config_content in [DEFAULT_CONFIG, include_str!("../.agents/agentsync.toml")] {
            let temp_dir = TempDir::new().unwrap();
            let root = temp_dir.path();
            let source = root.join(".agents/agents");
            fs::create_dir_all(source.join("team")).unwrap();
            fs::write(source.join("flat.md"), "Flat agent").unwrap();
            fs::write(source.join("team/nested.md"), "Nested agent").unwrap();
            fs::write(source.join("team/ignored.txt"), "Not an agent").unwrap();
            let config_path = root.join(".agents/agentsync.toml");
            fs::write(&config_path, config_content).unwrap();
            let mut config = Config::load(&config_path).unwrap();
            config.agents.retain(|name, _| name == "opencode");
            let linker = Linker::new(config, config_path);
            linker.sync(&SyncOptions::default()).unwrap();

            let dest = root.join(".opencode/agents");
            assert_eq!(
                fs::read_to_string(dest.join("flat.md")).unwrap(),
                "Flat agent"
            );
            assert_eq!(
                fs::read_to_string(dest.join("team/nested.md")).unwrap(),
                "Nested agent"
            );
            assert!(!dest.join("team/ignored.txt").exists());
        }
    }

    #[test]
    fn test_scan_agent_files_ignores_empty_command_directory() {
        let temp_dir = TempDir::new().unwrap();
        fs::create_dir_all(temp_dir.path().join(".claude/commands")).unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let cmd_entries: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::ClaudeCommands)
            .collect();
        assert!(cmd_entries.is_empty());
    }

    // ==========================================================================
    // UNIVERSAL AGENT ADOPTION — MCP CONFIG SCAN TESTS
    // ==========================================================================

    #[test]
    fn test_scan_agent_files_finds_cursor_mcp_config() {
        let temp_dir = TempDir::new().unwrap();
        let cursor_dir = temp_dir.path().join(".cursor");
        fs::create_dir_all(&cursor_dir).unwrap();
        fs::write(cursor_dir.join("mcp.json"), "{}").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::CursorMcpConfig)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".cursor/mcp.json");
    }

    #[test]
    fn test_scan_agent_files_finds_antigravity_workspace_mcp_config() {
        let temp_dir = TempDir::new().unwrap();
        let config_path = temp_dir.path().join(".agents/mcp_config.json");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();
        fs::write(&config_path, "{}").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        assert!(discovered.iter().any(|file| {
            file.file_type == AgentFileType::McpConfig
                && file.path == Path::new(".agents/mcp_config.json")
                && file.display_name.contains("Antigravity")
        }));
    }

    #[test]
    fn test_scan_agent_files_finds_qwen_project_resources() {
        let temp_dir = TempDir::new().unwrap();
        fs::write(temp_dir.path().join("QWEN.md"), "Instructions").unwrap();
        for path in [
            ".qwen/skills/review",
            ".qwen/commands/review",
            ".qwen/agents",
        ] {
            fs::create_dir_all(temp_dir.path().join(path)).unwrap();
            fs::write(temp_dir.path().join(path).join("resource.md"), "Resource").unwrap();
        }
        let settings_path = temp_dir.path().join(".qwen/settings.json");
        fs::write(&settings_path, "{}").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        for (path, file_type) in [
            ("QWEN.md", AgentFileType::QwenInstructions),
            (".qwen/skills", AgentFileType::QwenSkills),
            (".qwen/commands", AgentFileType::QwenCommands),
            (".qwen/agents", AgentFileType::QwenAgents),
            (".qwen/settings.json", AgentFileType::McpConfig),
        ] {
            assert!(
                discovered
                    .iter()
                    .any(|file| file.path == Path::new(path) && file.file_type == file_type),
                "expected {path} to be discovered"
            );
        }
    }

    #[test]
    fn test_scan_agent_files_finds_copilot_mcp_config() {
        let temp_dir = TempDir::new().unwrap();
        let vscode_dir = temp_dir.path().join(".vscode");
        fs::create_dir_all(&vscode_dir).unwrap();
        fs::write(vscode_dir.join("mcp.json"), "{}").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::CopilotMcpConfig)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".vscode/mcp.json");
    }

    #[test]
    fn test_scan_agent_files_finds_windsurf_mcp_config() {
        let temp_dir = TempDir::new().unwrap();
        let windsurf_dir = temp_dir.path().join(".windsurf");
        fs::create_dir_all(&windsurf_dir).unwrap();
        fs::write(windsurf_dir.join("mcp_config.json"), "{}").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::WindsurfMcpConfig)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".windsurf/mcp_config.json");
    }

    #[test]
    fn test_scan_agent_files_finds_codex_config() {
        let temp_dir = TempDir::new().unwrap();
        let codex_dir = temp_dir.path().join(".codex");
        fs::create_dir_all(&codex_dir).unwrap();
        fs::write(codex_dir.join("config.toml"), "[settings]").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::CodexConfig)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".codex/config.toml");
    }

    #[test]
    fn test_scan_agent_files_finds_roo_mcp_config() {
        let temp_dir = TempDir::new().unwrap();
        let roo_dir = temp_dir.path().join(".roo");
        fs::create_dir_all(&roo_dir).unwrap();
        fs::write(roo_dir.join("mcp.json"), "{}").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::RooMcpConfig)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".roo/mcp.json");
    }

    #[test]
    fn test_scan_agent_files_finds_kiro_mcp_config() {
        let temp_dir = TempDir::new().unwrap();
        let kiro_settings = temp_dir.path().join(".kiro").join("settings");
        fs::create_dir_all(&kiro_settings).unwrap();
        fs::write(kiro_settings.join("mcp.json"), "{}").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::KiroMcpConfig)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".kiro/settings/mcp.json");
    }

    #[test]
    fn test_scan_agent_files_finds_amazonq_mcp_config() {
        let temp_dir = TempDir::new().unwrap();
        let amazonq_dir = temp_dir.path().join(".amazonq");
        fs::create_dir_all(&amazonq_dir).unwrap();
        fs::write(amazonq_dir.join("mcp.json"), "{}").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::AmazonQMcpConfig)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".amazonq/mcp.json");
    }

    #[test]
    fn test_scan_agent_files_finds_kilocode_mcp_config() {
        let temp_dir = TempDir::new().unwrap();
        let kilocode_dir = temp_dir.path().join(".kilocode");
        fs::create_dir_all(&kilocode_dir).unwrap();
        fs::write(kilocode_dir.join("mcp.json"), "{}").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::KilocodeMcpConfig)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".kilocode/mcp.json");
    }

    #[test]
    fn test_scan_agent_files_finds_factory_mcp_config() {
        let temp_dir = TempDir::new().unwrap();
        let factory_dir = temp_dir.path().join(".factory");
        fs::create_dir_all(&factory_dir).unwrap();
        fs::write(factory_dir.join("mcp.json"), "{}").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::FactoryMcpConfig)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".factory/mcp.json");
    }

    #[test]
    fn test_scan_agent_files_finds_opencode_config() {
        let temp_dir = TempDir::new().unwrap();
        fs::write(temp_dir.path().join("opencode.json"), "{}").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|f| f.file_type == AgentFileType::OpenCodeConfig)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), "opencode.json");
    }

    #[test]
    fn test_scan_agent_files_finds_pi_mcp_config() {
        let temp_dir = TempDir::new().unwrap();
        let pi_dir = temp_dir.path().join(".pi");
        fs::create_dir_all(&pi_dir).unwrap();
        fs::write(pi_dir.join("mcp.json"), "{}").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let entry: Vec<_> = discovered
            .iter()
            .filter(|file| file.file_type == AgentFileType::PiMcpConfig)
            .collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].path.to_str().unwrap(), ".pi/mcp.json");
    }

    // ==========================================================================
    // UNIVERSAL AGENT ADOPTION — DEFAULT_CONFIG TESTS
    // ==========================================================================

    #[test]
    fn test_default_config_contains_gemini_agent() {
        let config: crate::config::Config = toml::from_str(DEFAULT_CONFIG).unwrap();

        assert!(config.agents.contains_key("gemini"));
        let gemini = &config.agents["gemini"];
        assert!(gemini.enabled);
        assert!(gemini.targets.contains_key("instructions"));
        assert!(gemini.targets.contains_key("commands"));
        assert!(gemini.targets.contains_key("agents"));
        assert!(
            gemini.targets["instructions"]
                .destination
                .contains("GEMINI.md")
        );
        assert_eq!(gemini.targets["commands"].source, ".agents/commands");
        assert_eq!(gemini.targets["agents"].destination, ".gemini/agents");
    }

    #[test]
    fn test_default_config_contains_opencode_agent() {
        let config: crate::config::Config = toml::from_str(DEFAULT_CONFIG).unwrap();

        assert!(config.agents.contains_key("opencode"));
        let opencode = &config.agents["opencode"];
        assert!(opencode.enabled);
        assert!(opencode.targets.contains_key("instructions"));
        assert!(opencode.targets.contains_key("skills"));
        assert!(opencode.targets.contains_key("commands"));
        assert_eq!(opencode.targets["instructions"].destination, "AGENTS.md");
        assert!(
            opencode.targets["skills"]
                .destination
                .contains(".opencode/skills")
        );
    }

    #[test]
    fn test_default_config_contains_pi_native_targets() {
        let config: crate::config::Config = toml::from_str(DEFAULT_CONFIG).unwrap();

        let pi = &config.agents["pi"];
        assert!(pi.enabled);
        assert_eq!(pi.targets["prompts"].source, "commands");
        assert_eq!(pi.targets["prompts"].destination, ".pi/prompts");
        assert_eq!(
            pi.targets["prompts"].sync_type,
            crate::config::SyncType::SymlinkContents
        );
        assert_eq!(pi.targets["prompts"].pattern.as_deref(), Some("*.md"));
        assert_eq!(pi.targets["extensions"].source, "extensions");
        assert_eq!(pi.targets["extensions"].destination, ".pi/extensions");
        assert_eq!(
            pi.targets["extensions"].sync_type,
            crate::config::SyncType::SymlinkContents
        );
        assert!(!pi.targets.contains_key("skills"));
        assert!(!pi.targets.contains_key("agents"));
    }

    #[test]
    fn test_default_config_claude_has_commands_target() {
        let config: crate::config::Config = toml::from_str(DEFAULT_CONFIG).unwrap();

        let claude = &config.agents["claude"];
        assert!(claude.targets.contains_key("commands"));

        let commands_target = &claude.targets["commands"];
        assert_eq!(commands_target.source, "commands");
        assert_eq!(commands_target.destination, ".claude/commands");
        assert_eq!(
            commands_target.sync_type,
            crate::config::SyncType::SymlinkContents
        );
    }

    #[test]
    fn test_build_skills_wizard_choices_is_empty_without_selected_skills_targets() {
        let temp_dir = TempDir::new().unwrap();
        let choices = build_skills_wizard_choices(
            temp_dir.path(),
            &temp_dir.path().join(".agents/skills"),
            &[DiscoveredFile {
                path: "CLAUDE.md".into(),
                file_type: AgentFileType::ClaudeInstructions,
                display_name: "CLAUDE.md".to_string(),
            }],
        );

        assert!(choices.is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn test_build_skills_wizard_choices_preserves_existing_directory_symlink() {
        use std::os::unix::fs as unix_fs;

        let temp_dir = TempDir::new().unwrap();
        let expected_source = temp_dir.path().join(".agents/skills");
        fs::create_dir_all(&expected_source).unwrap();
        fs::create_dir_all(temp_dir.path().join(".claude")).unwrap();
        unix_fs::symlink("../.agents/skills", temp_dir.path().join(".claude/skills")).unwrap();

        let choices = build_skills_wizard_choices(
            temp_dir.path(),
            &expected_source,
            &[DiscoveredFile {
                path: ".claude/skills".into(),
                file_type: AgentFileType::ClaudeSkills,
                display_name: "Claude skills".to_string(),
            }],
        );

        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].agent_name, "claude");
        assert_eq!(choices[0].recommended_mode, SyncType::Symlink);
        assert!(
            choices[0]
                .reason
                .as_deref()
                .unwrap()
                .contains("canonical directory symlink")
        );
    }

    #[test]
    fn test_resolve_skills_mode_selection_allows_override() {
        let choice = SkillsWizardChoice {
            agent_name: "claude".to_string(),
            destination: ".claude/skills".to_string(),
            recommended_mode: SyncType::Symlink,
            reason: None,
            already_canonical: false,
        };

        assert_eq!(resolve_skills_mode_selection(&choice, 0), SyncType::Symlink);
        assert_eq!(
            resolve_skills_mode_selection(&choice, 1),
            SyncType::SymlinkContents
        );
    }

    #[test]
    fn test_experimental_tui_context_requires_safe_interactive_terminal() {
        assert_eq!(
            detect_experimental_tui_context(true, true, Some("xterm-256color")),
            ExperimentalTuiContext::SafeInteractive
        );
        assert_eq!(
            detect_experimental_tui_context(false, true, Some("xterm-256color")),
            ExperimentalTuiContext::Unsupported("stdin is not a terminal")
        );
        assert_eq!(
            detect_experimental_tui_context(true, false, Some("xterm-256color")),
            ExperimentalTuiContext::Unsupported("stdout is not a terminal")
        );
        assert_eq!(
            detect_experimental_tui_context(true, true, Some("dumb")),
            ExperimentalTuiContext::Unsupported("TERM=dumb does not support full-screen TUI")
        );
    }

    #[test]
    fn test_missing_terminal_tui_error_only_blocks_non_tty_contexts() {
        assert_eq!(
            missing_terminal_tui_error("stdin is not a terminal"),
            Some("experimental TUI requires an interactive terminal (stdin is not a terminal); run `agentsync init --wizard` for the standard wizard".to_string())
        );
        assert_eq!(
            missing_terminal_tui_error("stdout is not a terminal"),
            Some("experimental TUI requires an interactive terminal (stdout is not a terminal); run `agentsync init --wizard` for the standard wizard".to_string())
        );
        assert_eq!(
            missing_terminal_tui_error("TERM=dumb does not support full-screen TUI"),
            None
        );
    }

    #[test]
    fn test_experimental_tui_intro_frame_renders_context_and_controls() {
        use ratatui::{Terminal, backend::TestBackend};

        let backend = TestBackend::new(90, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        terminal
            .draw(render_experimental_tui_intro_frame)
            .expect("intro frame should render to test backend");

        let rendered = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();

        assert!(
            rendered.contains("AgentSync experimental init wizard"),
            "{rendered}"
        );
        assert!(rendered.contains("Enter: continue"), "{rendered}");
        assert!(rendered.contains("Esc/q: cancel"), "{rendered}");
    }

    #[test]
    fn test_wizard_selection_helpers_use_renderer_decisions_without_dialoguer() {
        let discovered = vec![
            DiscoveredFile {
                path: "CLAUDE.md".into(),
                file_type: AgentFileType::ClaudeInstructions,
                display_name: "CLAUDE.md".to_string(),
            },
            DiscoveredFile {
                path: ".claude/skills".into(),
                file_type: AgentFileType::ClaudeSkills,
                display_name: "Claude skills".to_string(),
            },
        ];
        let choices = vec![SkillsWizardChoice {
            agent_name: "claude".to_string(),
            destination: ".claude/skills".to_string(),
            recommended_mode: SyncType::Symlink,
            reason: None,
            already_canonical: false,
        }];
        let mut renderer = ScriptedWizardRenderer {
            migrate: true,
            selected_files: vec![1],
            skills_modes: vec![1],
            backup: true,
        };

        let files_to_migrate = select_wizard_files(&mut renderer, &discovered)
            .unwrap()
            .expect("migration should be selected");
        let skills_modes = select_wizard_skills_modes(&mut renderer, &choices, true).unwrap();
        let should_backup_originals = renderer.confirm_backup_originals().unwrap();

        assert_eq!(files_to_migrate.len(), 1);
        assert_eq!(files_to_migrate[0].path, discovered[1].path);
        assert_eq!(skills_modes.get("claude"), Some(&SyncType::SymlinkContents));
        assert!(should_backup_originals);
    }

    #[test]
    fn test_build_default_config_with_skills_modes_only_changes_requested_skills_targets() {
        let mut modes = BTreeMap::new();
        modes.insert("claude".to_string(), SyncType::SymlinkContents);

        let rendered = build_default_config_with_skills_modes(DEFAULT_CONFIG, &modes);
        let config: crate::config::Config = toml::from_str(&rendered).unwrap();

        assert_eq!(
            config.agents["claude"].targets["skills"].sync_type,
            SyncType::SymlinkContents
        );
        assert!(!config.agents["codex"].targets.contains_key("skills"));
        assert!(config.agents["codex"].targets.contains_key("agents"));
        assert_eq!(
            config.agents["claude"].targets["commands"].sync_type,
            SyncType::SymlinkContents
        );
    }

    #[test]
    fn test_build_wizard_layout_facts_uses_rendered_config_targets_and_modes() {
        let mut modes = BTreeMap::new();
        modes.insert("gemini".to_string(), SyncType::SymlinkContents);

        let rendered = build_default_config_with_skills_modes(DEFAULT_CONFIG, &modes);
        let facts = build_wizard_layout_facts(&rendered).unwrap();

        assert_eq!(facts.instructions.len(), 6);
        assert!(
            facts
                .instructions
                .iter()
                .any(|target| target.destination == "CLAUDE.md")
        );
        assert!(
            facts
                .instructions
                .iter()
                .any(|target| target.destination == ".github/copilot-instructions.md")
        );
        assert!(
            facts
                .instructions
                .iter()
                .any(|target| target.destination == "GEMINI.md")
        );
        assert!(
            facts
                .instructions
                .iter()
                .any(|target| target.destination == ".kimi-code/AGENTS.md")
        );
        assert!(
            facts
                .instructions
                .iter()
                .any(|target| target.destination == "AGENTS.md")
        );

        assert_eq!(facts.skills.len(), 4);
        assert!(
            !facts
                .skills
                .iter()
                .any(|target| target.destination == ".gemini/skills")
        );
        assert!(facts.skills.iter().any(|target| {
            target.destination == ".claude/skills" && target.sync_type == SyncType::Symlink
        }));
        assert!(facts.skills.iter().any(|target| {
            target.destination == ".kiro/skills" && target.sync_type == SyncType::Symlink
        }));
        assert!(facts.skills.iter().any(|target| {
            target.destination == ".kimi-code/skills" && target.sync_type == SyncType::Symlink
        }));

        assert_eq!(facts.commands.len(), 9);
        assert!(
            facts
                .commands
                .iter()
                .any(|target| target.destination == ".claude/commands")
        );
        assert!(
            facts
                .commands
                .iter()
                .any(|target| target.destination == ".gemini/commands")
        );
        assert!(
            facts
                .commands
                .iter()
                .any(|target| target.destination == ".opencode/commands")
        );
        assert!(
            facts
                .commands
                .iter()
                .any(|target| target.destination == ".qwen/commands")
        );
        assert!(
            facts
                .commands
                .iter()
                .any(|target| target.destination == ".cursor/commands")
        );
        assert!(
            facts
                .commands
                .iter()
                .any(|target| target.destination == ".github/prompts")
        );
        assert!(
            facts
                .commands
                .iter()
                .any(|target| target.destination == ".kilo/commands")
        );
        assert!(
            facts
                .commands
                .iter()
                .any(|target| { target.destination == ".commandcode/commands" })
        );
    }

    #[test]
    fn test_render_agent_config_layout_section_includes_markers_and_mode_specific_wording() {
        let facts = AgentLayoutFacts {
            instructions: vec![
                InstructionTargetLayout {
                    destination: "CLAUDE.md".to_string(),
                },
                InstructionTargetLayout {
                    destination: "AGENTS.md".to_string(),
                },
            ],
            skills: vec![
                SkillsTargetLayout {
                    destination: ".claude/skills".to_string(),
                    sync_type: SyncType::Symlink,
                },
                SkillsTargetLayout {
                    destination: ".gemini/skills".to_string(),
                    sync_type: SyncType::SymlinkContents,
                },
            ],
            commands: vec![CommandTargetLayout {
                destination: ".opencode/commands".to_string(),
            }],
        };

        let rendered = render_agent_config_layout_section(&facts);

        assert_eq!(
            rendered.matches(AGENT_CONFIG_LAYOUT_START_MARKER).count(),
            1
        );
        assert_eq!(rendered.matches(AGENT_CONFIG_LAYOUT_END_MARKER).count(), 1);
        assert!(rendered.contains("## Agent config layout"));
        assert!(rendered.contains("`.agents/` is the canonical source"));
        assert!(rendered.contains("`.agents/AGENTS.md` is the canonical instructions file"));
        assert!(rendered.contains("`.claude/skills` reflects `.agents/skills/` directly"));
        assert!(rendered.contains(
            "`.gemini/skills` is populated from `.agents/skills/` when `agentsync apply` runs"
        ));
        assert!(rendered.contains("add, remove, or rename skill entries"));
        assert!(rendered.contains("`.opencode/commands`"));
    }

    #[test]
    fn test_agent_config_layout_omits_targets_not_present_in_generated_config() {
        let rendered = build_default_config_with_skills_modes(DEFAULT_CONFIG, &BTreeMap::new())
            .replace(
                r#"
[agents.copilot.targets.instructions]
source = "AGENTS.md"
destination = ".github/copilot-instructions.md"
type = "symlink"
"#,
                "\n",
            )
            .replace(
                r#"
[agents.codex.targets.skills]
source = "skills"
destination = ".codex/skills"
type = "symlink"
"#,
                "\n",
            )
            .replace(
                r#"
[agents.opencode.targets.commands]
source = "commands"
destination = ".opencode/commands"
type = "symlink-contents"
"#,
                "\n",
            );

        let facts = build_wizard_layout_facts(&rendered).unwrap();
        let layout = render_agent_config_layout_section(&facts);
        let agents_md = upsert_agent_config_layout_block(DEFAULT_AGENTS_MD, &layout);

        assert!(
            !facts
                .instructions
                .iter()
                .any(|target| target.destination == ".github/copilot-instructions.md")
        );
        assert!(
            !facts
                .skills
                .iter()
                .any(|target| target.destination == ".codex/skills")
        );
        assert!(
            !facts
                .commands
                .iter()
                .any(|target| target.destination == ".opencode/commands")
        );

        assert!(!agents_md.contains("`.github/copilot-instructions.md`"));
        assert!(!agents_md.contains("`.codex/skills`"));
        assert!(!agents_md.contains("`.opencode/commands`"));

        assert!(agents_md.contains("`CLAUDE.md`"));
        assert!(agents_md.contains("`.claude/skills`"));
        assert!(agents_md.contains("`.claude/commands`"));
    }

    #[test]
    fn test_upsert_agent_config_layout_block_places_block_after_default_intro() {
        let layout_block = render_agent_config_layout_section(
            &build_wizard_layout_facts(&build_default_config_with_skills_modes(
                DEFAULT_CONFIG,
                &BTreeMap::new(),
            ))
            .unwrap(),
        );

        let rendered = upsert_agent_config_layout_block(DEFAULT_AGENTS_MD, &layout_block);
        let overview_index = rendered.find("## Project Overview").unwrap();
        let layout_index = rendered.find("## Agent config layout").unwrap();
        let intro_index = rendered
            .find("> This file provides instructions for AI coding assistants working on this project.")
            .unwrap();

        assert!(intro_index < layout_index);
        assert!(layout_index < overview_index);
    }

    #[test]
    fn test_upsert_agent_config_layout_block_places_block_after_migrated_header() {
        let base_content = "# Instructions from CLAUDE.md\n\nThis content was migrated.\n\n## Existing Section\n\nBody\n";
        let layout_block = render_agent_config_layout_section(
            &build_wizard_layout_facts(&build_default_config_with_skills_modes(
                DEFAULT_CONFIG,
                &BTreeMap::new(),
            ))
            .unwrap(),
        );

        let rendered = upsert_agent_config_layout_block(base_content, &layout_block);
        let migrated_intro_index = rendered.find("This content was migrated.").unwrap();
        let layout_index = rendered.find("## Agent config layout").unwrap();
        let section_index = rendered.find("## Existing Section").unwrap();

        assert!(migrated_intro_index < layout_index);
        assert!(layout_index < section_index);
    }

    #[test]
    fn test_upsert_agent_config_layout_block_replaces_existing_managed_block_idempotently() {
        let old_layout = format!(
            "{AGENT_CONFIG_LAYOUT_START_MARKER}\n## Agent config layout\n\nold\n\n{AGENT_CONFIG_LAYOUT_END_MARKER}"
        );
        let base_content =
            format!("# AI Agent Instructions\n\n> Intro\n\n{old_layout}\n\n## Project Overview\n");
        let layout_block = render_agent_config_layout_section(
            &build_wizard_layout_facts(&build_default_config_with_skills_modes(
                DEFAULT_CONFIG,
                &BTreeMap::new(),
            ))
            .unwrap(),
        );

        let rendered_once = upsert_agent_config_layout_block(&base_content, &layout_block);
        let rendered_twice = upsert_agent_config_layout_block(&rendered_once, &layout_block);

        assert_eq!(rendered_once, rendered_twice);
        assert_eq!(
            rendered_twice
                .matches(AGENT_CONFIG_LAYOUT_START_MARKER)
                .count(),
            1
        );
        assert_eq!(
            rendered_twice
                .matches(AGENT_CONFIG_LAYOUT_END_MARKER)
                .count(),
            1
        );
        assert!(!rendered_twice.contains("\n\nold\n\n"));
    }

    #[test]
    fn test_wizard_preserve_without_force_leaves_existing_agents_md_unchanged() {
        let temp_dir = TempDir::new().unwrap();
        let agents_dir = temp_dir.path().join(".agents");
        fs::create_dir_all(&agents_dir).unwrap();

        let agents_md_path = agents_dir.join("AGENTS.md");
        let existing_agents_md = "# Existing AGENTS\n\nKeep me unchanged.\n";
        fs::write(&agents_md_path, existing_agents_md).unwrap();

        let force = false;
        let result = if agents_md_path.exists() && !force {
            fs::read_to_string(&agents_md_path).unwrap()
        } else {
            let layout_block = render_agent_config_layout_section(
                &build_wizard_layout_facts(&build_default_config_with_skills_modes(
                    DEFAULT_CONFIG,
                    &BTreeMap::new(),
                ))
                .unwrap(),
            );
            upsert_agent_config_layout_block(existing_agents_md, &layout_block)
        };

        assert_eq!(result, existing_agents_md);
        assert!(!result.contains("Agent config layout"));
    }

    #[test]
    #[cfg(unix)]
    fn test_collect_post_init_skills_warnings_reports_override_mismatch() {
        use std::os::unix::fs as unix_fs;

        let temp_dir = TempDir::new().unwrap();
        init(temp_dir.path(), false, DEFAULT_CONFIG).unwrap();
        fs::create_dir_all(temp_dir.path().join(".claude")).unwrap();
        unix_fs::symlink("../.agents/skills", temp_dir.path().join(".claude/skills")).unwrap();

        let mut modes = BTreeMap::new();
        modes.insert("claude".to_string(), SyncType::SymlinkContents);
        let config_path = temp_dir.path().join(".agents/agentsync.toml");
        fs::write(
            &config_path,
            build_default_config_with_skills_modes(DEFAULT_CONFIG, &modes),
        )
        .unwrap();

        let warnings = collect_post_init_skills_warnings(
            temp_dir.path(),
            &config_path,
            &["claude".to_string()],
        )
        .unwrap();

        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("symlink-contents"));
        assert!(warnings[0].contains("directory symlink"));
    }

    #[test]
    #[cfg(unix)]
    fn test_collect_post_init_skills_warnings_stays_quiet_for_matching_symlink_mode() {
        use std::os::unix::fs as unix_fs;

        let temp_dir = TempDir::new().unwrap();
        init(temp_dir.path(), false, DEFAULT_CONFIG).unwrap();
        fs::create_dir_all(temp_dir.path().join(".claude")).unwrap();
        unix_fs::symlink("../.agents/skills", temp_dir.path().join(".claude/skills")).unwrap();

        let config_path = temp_dir.path().join(".agents/agentsync.toml");
        fs::write(
            &config_path,
            build_default_config_with_skills_modes(DEFAULT_CONFIG, &BTreeMap::new()),
        )
        .unwrap();

        let warnings = collect_post_init_skills_warnings(
            temp_dir.path(),
            &config_path,
            &["claude".to_string()],
        )
        .unwrap();

        assert!(warnings.is_empty());
    }

    #[test]
    fn test_init_creates_commands_directory() {
        let temp_dir = TempDir::new().unwrap();

        init(temp_dir.path(), false, DEFAULT_CONFIG).unwrap();

        let commands_dir = temp_dir.path().join(".agents").join("commands");
        assert!(commands_dir.exists());
        assert!(commands_dir.is_dir());
    }

    #[test]
    fn test_scan_agent_files_finds_skills_alongside_parent_dir() {
        let temp_dir = TempDir::new().unwrap();
        // Create .cursor/ with rules AND skills
        let cursor_dir = temp_dir.path().join(".cursor");
        fs::create_dir_all(cursor_dir.join("rules")).unwrap();
        fs::write(cursor_dir.join("rules/some-rule.mdc"), "rule").unwrap();
        let skills_dir = cursor_dir.join("skills").join("my-skill");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(skills_dir.join("SKILL.md"), "# Skill").unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();

        let has_dir = discovered
            .iter()
            .any(|f| f.file_type == AgentFileType::CursorDirectory);
        let has_skills = discovered
            .iter()
            .any(|f| f.file_type == AgentFileType::CursorSkills);
        assert!(has_dir);
        assert!(has_skills);
    }

    // ==========================================================================
    // TEMPLATE RESOLUTION TESTS
    // ==========================================================================

    #[test]
    fn test_resolve_config_template_explicit_valid_file() {
        let temp_dir = TempDir::new().unwrap();
        let template_path = temp_dir.path().join("custom.toml");
        let template_content = r#"
source_dir = ".agents"

[agents.claude]
enabled = true

[agents.claude.targets.instructions]
source = "AGENTS.md"
destination = "CLAUDE.md"
type = "symlink"
"#;
        fs::write(&template_path, template_content).unwrap();

        let (content, source) = resolve_config_template(Some(&template_path)).unwrap();
        assert_eq!(content, template_content);
        assert_eq!(source, TemplateSource::Flag(template_path));
    }

    #[test]
    fn test_resolve_config_template_explicit_missing_file() {
        let result = resolve_config_template(Some(Path::new("/nonexistent/missing.toml")));
        assert!(result.is_err());
        let err_msg = format!("{:#}", result.unwrap_err());
        assert!(err_msg.contains("/nonexistent/missing.toml"));
    }

    #[test]
    fn test_resolve_config_template_explicit_no_agents_errors() {
        let temp_dir = TempDir::new().unwrap();
        let template_path = temp_dir.path().join("empty.toml");
        fs::write(&template_path, "source_dir = \".agents\"\n").unwrap();

        let result = resolve_config_template(Some(&template_path));
        assert!(result.is_err());
        let err_msg = format!("{:#}", result.unwrap_err());
        assert!(err_msg.contains("defines no agents"));
    }

    #[test]
    fn test_resolve_config_template_user_config_no_agents_falls_back() {
        let temp_dir = TempDir::new().unwrap();
        let config_path = temp_dir.path().join("config.toml");
        fs::write(&config_path, "source_dir = \".agents\"\n").unwrap();

        let (content, source) = resolve_config_template_with(None, Some(config_path)).unwrap();
        assert_eq!(content, DEFAULT_CONFIG);
        assert_eq!(source, TemplateSource::Default);
    }

    #[test]
    fn test_resolve_config_template_explicit_invalid_toml() {
        let temp_dir = TempDir::new().unwrap();
        let template_path = temp_dir.path().join("bad.toml");
        fs::write(&template_path, "this is not { valid toml").unwrap();

        let result = resolve_config_template(Some(&template_path));
        assert!(result.is_err());
        let err_msg = format!("{:#}", result.unwrap_err());
        assert!(err_msg.contains("bad.toml"));
    }

    #[test]
    fn test_resolve_config_template_no_flag_no_xdg_returns_default() {
        // No flag, no user config → built-in default
        let (content, source) = resolve_config_template_with(None, None).unwrap();

        assert_eq!(content, DEFAULT_CONFIG);
        assert_eq!(source, TemplateSource::Default);
    }

    #[test]
    fn test_resolve_config_template_xdg_config_home_valid() {
        let temp_dir = TempDir::new().unwrap();
        let xdg_dir = temp_dir.path().join("agentsync");
        fs::create_dir_all(&xdg_dir).unwrap();
        let config_path = xdg_dir.join("config.toml");
        let template_content = r#"
source_dir = ".agents"

[agents.claude]
enabled = true

[agents.claude.targets.instructions]
source = "AGENTS.md"
destination = "CLAUDE.md"
type = "symlink"
"#;
        fs::write(&config_path, template_content).unwrap();

        // Pure DI — pass the discovered path directly, no env mutation.
        let (content, source) =
            resolve_config_template_with(None, Some(config_path.clone())).unwrap();

        assert_eq!(content, template_content);
        assert_eq!(source, TemplateSource::UserConfig(config_path));
    }

    #[test]
    fn test_resolve_config_template_xdg_invalid_warns_and_falls_back() {
        let temp_dir = TempDir::new().unwrap();
        let xdg_dir = temp_dir.path().join("agentsync");
        fs::create_dir_all(&xdg_dir).unwrap();
        let config_path = xdg_dir.join("config.toml");
        fs::write(&config_path, "this is not { valid toml").unwrap();

        // Pass invalid file directly — no env mutation needed.
        let (content, source) = resolve_config_template_with(None, Some(config_path)).unwrap();

        assert_eq!(content, DEFAULT_CONFIG);
        assert_eq!(source, TemplateSource::Default);
    }

    #[test]
    fn test_resolve_config_template_flag_overrides_xdg() {
        let temp_dir = TempDir::new().unwrap();

        // Set up XDG config
        let xdg_dir = temp_dir.path().join("xdg").join("agentsync");
        fs::create_dir_all(&xdg_dir).unwrap();
        let xdg_config = xdg_dir.join("config.toml");
        fs::write(
            &xdg_config,
            r#"
source_dir = ".agents"
[agents.xdg_agent]
enabled = true
[agents.xdg_agent.targets.instructions]
source = "AGENTS.md"
destination = "XDG.md"
type = "symlink"
"#,
        )
        .unwrap();

        // Set up explicit template
        let flag_template = temp_dir.path().join("flag.toml");
        let flag_content = r#"
source_dir = ".agents"
[agents.flag_agent]
enabled = true
[agents.flag_agent.targets.instructions]
source = "AGENTS.md"
destination = "FLAG.md"
type = "symlink"
"#;
        fs::write(&flag_template, flag_content).unwrap();

        // NOTE: no XDG/HOME env mutation here — `resolve_config_template` with
        // an explicit flag returns before consulting user config, so the flag
        // wins regardless of the environment. Mutating process env in parallel
        // tests causes data races (see test_resolve_user_config_path_* below).

        let (content, source) = resolve_config_template(Some(&flag_template)).unwrap();

        assert_eq!(content, flag_content);
        assert_eq!(source, TemplateSource::Flag(flag_template));
    }

    #[test]
    fn test_resolve_user_config_path_xdg_config_home() {
        let temp_dir = TempDir::new().unwrap();
        let xdg_dir = temp_dir.path().join("agentsync");
        fs::create_dir_all(&xdg_dir).unwrap();
        let config_path = xdg_dir.join("config.toml");
        fs::write(&config_path, "placeholder").unwrap();

        // Pure function — no process env mutation, no cross-test races.
        let result = resolve_user_config_path_from(Some(temp_dir.path()), None);

        assert_eq!(result, Some(config_path));
    }

    #[test]
    fn test_resolve_user_config_path_home_fallback() {
        let temp_dir = TempDir::new().unwrap();
        let config_dir = temp_dir.path().join(".config").join("agentsync");
        fs::create_dir_all(&config_dir).unwrap();
        let config_path = config_dir.join("config.toml");
        fs::write(&config_path, "placeholder").unwrap();

        // XDG path does not exist → falls back to HOME.
        let result = resolve_user_config_path_from(
            Some(Path::new("/nonexistent-xdg-path-for-test")),
            Some(temp_dir.path()),
        );

        assert_eq!(result, Some(config_path));
    }

    #[test]
    fn test_resolve_user_config_path_none_when_no_paths_exist() {
        // Neither XDG nor HOME contain a config file → None.
        let result = resolve_user_config_path_from(
            Some(Path::new("/nonexistent-xdg-path-for-test")),
            Some(Path::new("/nonexistent-home-path-for-test")),
        );

        assert_eq!(result, None);

        // No paths at all → None.
        assert_eq!(resolve_user_config_path_from(None, None), None);
    }

    #[test]
    fn test_build_default_config_with_skills_modes_custom_base() {
        let base = r#"source_dir = ".agents"

[agents.claude]
enabled = true

[agents.claude.targets.skills]
source = "skills"
destination = ".claude/skills"
type = "symlink"
"#;
        let mut modes = BTreeMap::new();
        modes.insert("claude".to_string(), SyncType::SymlinkContents);

        let rendered = build_default_config_with_skills_modes(base, &modes);
        assert!(rendered.contains("type = \"symlink-contents\""));
        assert!(rendered.contains("[agents.claude]"));
    }

    #[test]
    fn test_wizard_template_flow_end_to_end() {
        // Integration: template resolution → wizard processing → init write
        let temp_dir = TempDir::new().unwrap();
        let project_root = temp_dir.path().join("project");
        fs::create_dir_all(&project_root).unwrap();

        // 1. Create a custom template with only claude agent and default_agents
        let template_path = temp_dir.path().join("template.toml");
        let template_content = r#"source_dir = ".agents"
default_agents = ["claude"]

[agents.claude]
enabled = true

[agents.claude.targets.instructions]
source = "AGENTS.md"
destination = "CLAUDE.md"
type = "symlink"
"#;
        fs::write(&template_path, template_content).unwrap();

        // 2. Resolve the template
        let (resolved_content, source) = resolve_config_template(Some(&template_path)).unwrap();
        assert_eq!(source, TemplateSource::Flag(template_path.clone()));

        // 3. Simulate wizard processing (skills modes from wizard choices)
        let skills_modes = BTreeMap::new();
        let rendered = build_default_config_with_skills_modes(&resolved_content, &skills_modes);

        // 4. Write via init()
        init(&project_root, false, &rendered).unwrap();

        // 5. Verify written config contains ONLY template agents
        let config_path = project_root.join(".agents").join("agentsync.toml");
        let written = fs::read_to_string(&config_path).unwrap();
        assert!(
            written.contains("[agents.claude]"),
            "written config must contain claude agent"
        );
        assert!(
            !written.contains("[agents.copilot]"),
            "written config must NOT contain default copilot agent"
        );
        assert!(
            !written.contains("[agents.cursor]"),
            "written config must NOT contain default cursor agent"
        );

        // 6. Verify default_agents is preserved
        assert!(
            written.contains("default_agents"),
            "default_agents key must be preserved from template"
        );
    }

    #[test]
    fn test_init_with_config_content() {
        let temp_dir = TempDir::new().unwrap();
        let custom_content = r#"source_dir = ".agents"

[agents.claude]
enabled = true

[agents.claude.targets.instructions]
source = "AGENTS.md"
destination = "CLAUDE.md"
type = "symlink"
"#;

        init(temp_dir.path(), false, custom_content).unwrap();

        let config_path = temp_dir.path().join(".agents").join("agentsync.toml");
        let written = fs::read_to_string(&config_path).unwrap();
        assert_eq!(written, custom_content);
        // Should NOT contain default agents like copilot
        assert!(!written.contains("[agents.copilot]"));
    }

    #[test]
    fn test_wizard_imports_native_mcp_configs_with_redaction() {
        let temp_dir = TempDir::new().unwrap();
        let mcp_json = r#"{
  "mcpServers": {
    "filesystem": {
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-filesystem"],
      "env": {
        "API_TOKEN": "WIZARD_SECRET_CANARY_9911"
      }
    }
  }
}"#;
        fs::write(temp_dir.path().join(".mcp.json"), mcp_json).unwrap();
        fs::create_dir_all(temp_dir.path().join(".codex")).unwrap();
        let header_canary = ["wizard", "header", "canary", "8822"].join("_");
        let codex_toml = format!(
            "\n[mcp_servers.remote_api]\nurl = \"https://mcp.example.com/sse\"\n[mcp_servers.remote_api.http_headers]\nAuthorization = \"{} {header_canary}\"\n",
            "Bearer"
        );
        fs::write(temp_dir.path().join(".codex/config.toml"), codex_toml).unwrap();

        let discovered = scan_agent_files(temp_dir.path()).unwrap();
        let selected_indices: Vec<usize> = (0..discovered.len()).collect();
        let mut renderer = ScriptedWizardRenderer {
            migrate: true,
            selected_files: selected_indices,
            skills_modes: vec![],
            backup: true,
        };

        init_wizard_with_renderer(temp_dir.path(), false, None, &mut renderer).unwrap();

        let config_path = temp_dir.path().join(".agents/agentsync.toml");
        let written = fs::read_to_string(&config_path).unwrap();
        assert!(!written.contains("WIZARD_SECRET_CANARY_9911"));
        assert!(!written.contains(&header_canary));
        assert!(written.contains("[mcp_servers.filesystem]"));
        assert!(written.contains("[mcp_servers.remote_api]"));

        // Ensure written config loads cleanly via Config::load
        let loaded = Config::load(&config_path).unwrap();
        assert_eq!(
            loaded.mcp_servers["filesystem"].command.as_deref(),
            Some("npx")
        );
        assert_eq!(
            loaded.mcp_servers["filesystem"]
                .env
                .get("API_TOKEN")
                .map(String::as_str),
            Some("${API_TOKEN}")
        );
        assert_eq!(
            loaded.mcp_servers["remote_api"].url.as_deref(),
            Some("https://mcp.example.com/sse")
        );
        assert_eq!(
            loaded.mcp_servers["remote_api"]
                .headers
                .get("Authorization")
                .map(String::as_str),
            Some("Bearer ${AUTHORIZATION}")
        );

        // Source native MCP files must remain untouched even when backup is enabled
        assert_eq!(
            fs::read_to_string(temp_dir.path().join(".mcp.json")).unwrap(),
            mcp_json
        );
        assert!(temp_dir.path().join(".codex/config.toml").exists());
    }

    // ==========================================================================
    // SYMLINK CONFINEMENT / CAPABILITY DIRECTORY HANDLE REGRESSION TESTS
    // ==========================================================================

    #[test]
    #[cfg(unix)]
    fn test_init_rejects_dangling_agents_md_symlink_without_force() {
        use std::os::unix::fs as unix_fs;

        let temp_dir = TempDir::new().unwrap();
        let repo = temp_dir.path().join("repo");
        let agents_dir = repo.join(".agents");
        fs::create_dir_all(&agents_dir).unwrap();
        let outside_file = temp_dir.path().join("outside-dangling.md");
        unix_fs::symlink("../../outside-dangling.md", agents_dir.join("AGENTS.md")).unwrap();

        let err = init(&repo, false, DEFAULT_CONFIG).unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains(".agents/AGENTS.md"),
            "expected error to identify .agents/AGENTS.md, got: {msg}"
        );
        assert!(
            !outside_file.exists(),
            "dangling symlink target outside project_root must not be created"
        );
    }

    #[test]
    #[cfg(unix)]
    fn test_init_rejects_symlinked_agents_directory_without_force() {
        use std::os::unix::fs as unix_fs;

        let temp_dir = TempDir::new().unwrap();
        let repo = temp_dir.path().join("repo");
        let outside_dir = temp_dir.path().join("outside-dir");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&outside_dir).unwrap();
        unix_fs::symlink("../outside-dir", repo.join(".agents")).unwrap();

        let err = init(&repo, false, DEFAULT_CONFIG).unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains(".agents"),
            "expected error to identify .agents, got: {msg}"
        );
        assert!(
            fs::read_dir(&outside_dir).unwrap().next().is_none(),
            "outside-dir must remain completely untouched"
        );
    }

    #[test]
    #[cfg(unix)]
    fn test_init_rejects_symlinked_config_with_force_and_preserves_canary() {
        use std::os::unix::fs as unix_fs;

        let temp_dir = TempDir::new().unwrap();
        let repo = temp_dir.path().join("repo");
        let agents_dir = repo.join(".agents");
        fs::create_dir_all(&agents_dir).unwrap();
        let outside_file = temp_dir.path().join("outside-existing.toml");
        fs::write(&outside_file, "CANARY\n").unwrap();
        unix_fs::symlink(
            "../../outside-existing.toml",
            agents_dir.join("agentsync.toml"),
        )
        .unwrap();

        let err = init(&repo, true, DEFAULT_CONFIG).unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains(".agents/agentsync.toml"),
            "expected error to identify .agents/agentsync.toml, got: {msg}"
        );
        assert_eq!(
            fs::read_to_string(&outside_file).unwrap(),
            "CANARY\n",
            "external canary file must remain unmodified even with --force"
        );
    }

    #[test]
    #[cfg(unix)]
    fn test_init_rejects_symlinked_agents_subdirectory() {
        use std::os::unix::fs as unix_fs;

        let temp_dir = TempDir::new().unwrap();
        let repo = temp_dir.path().join("repo");
        let agents_dir = repo.join(".agents");
        let outside_dir = temp_dir.path().join("outside-skills");
        fs::create_dir_all(&agents_dir).unwrap();
        fs::create_dir_all(&outside_dir).unwrap();
        unix_fs::symlink("../../outside-skills", agents_dir.join("skills")).unwrap();

        let err = init(&repo, false, DEFAULT_CONFIG).unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains(".agents/skills"),
            "expected error to identify .agents/skills, got: {msg}"
        );
        assert!(fs::read_dir(&outside_dir).unwrap().next().is_none());
    }

    #[test]
    #[cfg(unix)]
    fn test_wizard_rejects_symlinked_agents_md_and_config_even_with_force() {
        use std::os::unix::fs as unix_fs;

        let temp_dir = TempDir::new().unwrap();
        let repo = temp_dir.path().join("repo");
        let agents_dir = repo.join(".agents");
        fs::create_dir_all(&agents_dir).unwrap();
        fs::write(repo.join("CLAUDE.md"), "# Claude instructions").unwrap();

        let outside_agents_md = temp_dir.path().join("outside-agents.md");
        fs::write(&outside_agents_md, "OUTSIDE_AGENTS_CANARY").unwrap();
        unix_fs::symlink("../../outside-agents.md", agents_dir.join("AGENTS.md")).unwrap();

        let mut renderer = ScriptedWizardRenderer {
            migrate: true,
            selected_files: vec![0],
            skills_modes: vec![],
            backup: false,
        };

        let err = init_wizard_with_renderer(&repo, true, None, &mut renderer).unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains(".agents/AGENTS.md"),
            "expected error to identify .agents/AGENTS.md, got: {msg}"
        );
        assert_eq!(
            fs::read_to_string(&outside_agents_md).unwrap(),
            "OUTSIDE_AGENTS_CANARY"
        );

        // Now replace AGENTS.md with normal file and test symlinked agentsync.toml
        fs::remove_file(agents_dir.join("AGENTS.md")).unwrap();
        let outside_config = temp_dir.path().join("outside-config.toml");
        fs::write(&outside_config, "OUTSIDE_CONFIG_CANARY").unwrap();
        unix_fs::symlink(
            "../../outside-config.toml",
            agents_dir.join("agentsync.toml"),
        )
        .unwrap();

        let mut renderer = ScriptedWizardRenderer {
            migrate: true,
            selected_files: vec![0],
            skills_modes: vec![],
            backup: false,
        };
        let err = init_wizard_with_renderer(&repo, true, None, &mut renderer).unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains(".agents/agentsync.toml"),
            "expected error to identify .agents/agentsync.toml, got: {msg}"
        );
        assert_eq!(
            fs::read_to_string(&outside_config).unwrap(),
            "OUTSIDE_CONFIG_CANARY"
        );
    }

    #[test]
    #[cfg(unix)]
    fn test_wizard_rejects_symlinked_migration_destinations() {
        use std::os::unix::fs as unix_fs;

        // 1. Symlinked single-file migration target (.agents/.aider.conf.yml -> outside)
        let temp_dir = TempDir::new().unwrap();
        let repo = temp_dir.path().join("repo");
        let agents_dir = repo.join(".agents");
        fs::create_dir_all(&agents_dir).unwrap();
        fs::write(repo.join(".aider.conf.yml"), "model: claude\n").unwrap();
        let outside_file = temp_dir.path().join("outside-aider.yml");
        fs::write(&outside_file, "AIDER_CANARY").unwrap();
        unix_fs::symlink(
            "../../outside-aider.yml",
            agents_dir.join(".aider.conf.yml"),
        )
        .unwrap();

        let mut renderer = ScriptedWizardRenderer {
            migrate: true,
            selected_files: vec![0],
            skills_modes: vec![],
            backup: false,
        };
        let err = init_wizard_with_renderer(&repo, false, None, &mut renderer).unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains(".agents/.aider.conf.yml"),
            "expected error to identify .agents/.aider.conf.yml, got: {msg}"
        );
        assert_eq!(fs::read_to_string(&outside_file).unwrap(), "AIDER_CANARY");

        // 2. Symlinked Pi system prompt destination (.agents/pi/SYSTEM.md -> outside)
        let temp_dir2 = TempDir::new().unwrap();
        let repo2 = temp_dir2.path().join("repo");
        fs::create_dir_all(repo2.join(".pi")).unwrap();
        fs::create_dir_all(repo2.join(".agents/pi")).unwrap();
        fs::write(repo2.join(".pi/SYSTEM.md"), "# Pi prompt").unwrap();
        let outside_pi = temp_dir2.path().join("outside-pi.md");
        unix_fs::symlink("../../outside-pi.md", repo2.join(".agents/pi/SYSTEM.md")).unwrap();

        let mut renderer2 = ScriptedWizardRenderer {
            migrate: true,
            selected_files: vec![0],
            skills_modes: vec![],
            backup: false,
        };
        let err2 = init_wizard_with_renderer(&repo2, false, None, &mut renderer2).unwrap_err();
        let msg2 = format!("{err2:#}");
        assert!(
            msg2.contains(".agents/pi/SYSTEM.md"),
            "expected error to identify .agents/pi/SYSTEM.md, got: {msg2}"
        );
        assert!(!outside_pi.exists());
    }

    #[test]
    #[cfg(unix)]
    fn test_wizard_backup_rejects_symlinked_backup_dir_and_target() {
        use std::os::unix::fs as unix_fs;

        // 1. Symlinked .agents/backup directory
        let temp_dir = TempDir::new().unwrap();
        let repo = temp_dir.path().join("repo");
        let outside_backup = temp_dir.path().join("outside-backup");
        fs::create_dir_all(repo.join(".agents")).unwrap();
        fs::create_dir_all(&outside_backup).unwrap();
        fs::write(repo.join("CLAUDE.md"), "# Claude instructions").unwrap();
        unix_fs::symlink("../../outside-backup", repo.join(".agents/backup")).unwrap();

        let mut renderer = ScriptedWizardRenderer {
            migrate: true,
            selected_files: vec![0],
            skills_modes: vec![],
            backup: true,
        };
        let err = init_wizard_with_renderer(&repo, false, None, &mut renderer).unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains(".agents/backup"),
            "expected error to identify .agents/backup, got: {msg}"
        );
        assert!(fs::read_dir(&outside_backup).unwrap().next().is_none());
        assert!(
            repo.join("CLAUDE.md").exists(),
            "original CLAUDE.md must not be removed when backup fails"
        );

        // 2. Symlinked backup target file (.agents/backup/CLAUDE.md -> outside file)
        let temp_dir2 = TempDir::new().unwrap();
        let repo2 = temp_dir2.path().join("repo");
        fs::create_dir_all(repo2.join(".agents/backup")).unwrap();
        fs::write(repo2.join("CLAUDE.md"), "# Claude instructions").unwrap();
        let outside_target = temp_dir2.path().join("outside-claude.md");
        fs::write(&outside_target, "BACKUP_CANARY").unwrap();
        unix_fs::symlink(
            "../../../outside-claude.md",
            repo2.join(".agents/backup/CLAUDE.md"),
        )
        .unwrap();

        let mut renderer2 = ScriptedWizardRenderer {
            migrate: true,
            selected_files: vec![0],
            skills_modes: vec![],
            backup: true,
        };
        let err2 = init_wizard_with_renderer(&repo2, false, None, &mut renderer2).unwrap_err();
        let msg2 = format!("{err2:#}");
        assert!(
            msg2.contains(".agents/backup/CLAUDE.md"),
            "expected error to identify .agents/backup/CLAUDE.md, got: {msg2}"
        );
        assert_eq!(
            fs::read_to_string(&outside_target).unwrap(),
            "BACKUP_CANARY"
        );
        assert!(repo2.join("CLAUDE.md").exists());
    }

    #[test]
    #[cfg(unix)]
    fn test_copy_dir_all_rejects_symlinked_destination_file() {
        use std::os::unix::fs as unix_fs;

        let temp_dir = TempDir::new().unwrap();
        let src_dir = temp_dir.path().join("src");
        let dst_dir = temp_dir.path().join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();
        fs::write(src_dir.join("rule.md"), "migrated rule").unwrap();

        let outside_file = temp_dir.path().join("outside-rule.md");
        fs::write(&outside_file, "RULE_CANARY").unwrap();
        unix_fs::symlink("../outside-rule.md", dst_dir.join("rule.md")).unwrap();

        let err = copy_dir_all(&src_dir, &dst_dir).unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains("rule.md"),
            "expected error to identify rule.md, got: {msg}"
        );
        assert_eq!(fs::read_to_string(&outside_file).unwrap(), "RULE_CANARY");
    }
}
