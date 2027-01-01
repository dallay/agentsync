# AgentSync

[![CI](https://github.com/dallay/agentsync/actions/workflows/ci.yml/badge.svg)](https://github.com/dallay/agentsync/actions/workflows/ci.yml)
[![Release](https://github.com/dallay/agentsync/actions/workflows/release.yml/badge.svg)](https://github.com/dallay/agentsync/actions/workflows/release.yml)
[![Catalog E2E](https://github.com/dallay/agentsync/actions/workflows/catalog-e2e.yml/badge.svg)](https://github.com/dallay/agentsync/actions/workflows/catalog-e2e.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)
[![GitHub release](https://img.shields.io/github/v/release/dallay/agentsync)](https://github.com/dallay/agentsync/releases)
[![Ask DeepWiki](https://deepwiki.com/badge.svg)](https://deepwiki.com/dallay/agentsync)
[![Codecov](https://codecov.io/gh/dallay/agentsync/graph/badge.svg)](https://codecov.io/gh/dallay/agentsync)
[![Quality Gate Status](https://sonarcloud.io/api/project_badges/measure?project=dallay_agentsync&metric=alert_status)](https://sonarcloud.io/summary/new_code?id=dallay_agentsync)
[![Bugs](https://sonarcloud.io/api/project_badges/measure?project=dallay_agentsync&metric=bugs)](https://sonarcloud.io/summary/new_code?id=dallay_agentsync)
[![Code Smells](https://sonarcloud.io/api/project_badges/measure?project=dallay_agentsync&metric=code_smells)](https://sonarcloud.io/summary/new_code?id=dallay_agentsync)
[![Coverage](https://sonarcloud.io/api/project_badges/measure?project=dallay_agentsync&metric=coverage)](https://sonarcloud.io/summary/new_code?id=dallay_agentsync)
[![Duplicated Lines (%)](https://sonarcloud.io/api/project_badges/measure?project=dallay_agentsync&metric=duplicated_lines_density)](https://sonarcloud.io/summary/new_code?id=dallay_agentsync)
[![Lines of Code](https://sonarcloud.io/api/project_badges/measure?project=dallay_agentsync&metric=ncloc)](https://sonarcloud.io/summary/new_code?id=dallay_agentsync)
[![Reliability Rating](https://sonarcloud.io/api/project_badges/measure?project=dallay_agentsync&metric=reliability_rating)](https://sonarcloud.io/summary/new_code?id=dallay_agentsync)
[![Security Rating](https://sonarcloud.io/api/project_badges/measure?project=dallay_agentsync&metric=security_rating)](https://sonarcloud.io/summary/new_code?id=dallay_agentsync)
[![Technical Debt](https://sonarcloud.io/api/project_badges/measure?project=dallay_agentsync&metric=sqale_index)](https://sonarcloud.io/summary/new_code?id=dallay_agentsync)
[![Maintainability Rating](https://sonarcloud.io/api/project_badges/measure?project=dallay_agentsync&metric=sqale_rating)](https://sonarcloud.io/summary/new_code?id=dallay_agentsync)
[![Vulnerabilities](https://sonarcloud.io/api/project_badges/measure?project=dallay_agentsync&metric=vulnerabilities)](https://sonarcloud.io/summary/new_code?id=dallay_agentsync)

A fast, portable CLI tool for synchronizing AI agent configurations and MCP servers across multiple
AI coding assistants using symbolic links.
<img src="website/docs/src/assets/synchro.webp" alt="AgentSync mascot" width="200" />

**How AgentSync works at a glance:** many AI tools expect different config locations, so AgentSync turns `.agents/` into one source of truth and syncs it everywhere.

```mermaid
flowchart LR
    subgraph Problem[Problem: fragmented AI tool setup]
        Claude[Claude Code]
        Gemini[Gemini CLI]
        Cursor[Cursor]
        Copilot[GitHub Copilot]
        Codex[OpenAI Codex]
        OpenCode[OpenCode]
    end

    Chaos[Scattered config files<br/>Duplication and drift]
    Source[.agents/<br/>Single source of truth]
    Sync[AgentSync<br/>Rust CLI + npm wrapper]
    Output[Symlinks + MCP config<br/>for each assistant]
    Result[Update once<br/>Sync everywhere]

    Claude --> Chaos
    Gemini --> Chaos
    Cursor --> Chaos
    Copilot --> Chaos
    Codex --> Chaos
    OpenCode --> Chaos

    Chaos -->|replace with| Source
    Source --> Sync
    Sync --> Output
    Output --> Result

    classDef tools fill:#fff7ed,stroke:#f97316,color:#7c2d12,stroke-width:1px;
    classDef pain fill:#fef2f2,stroke:#ef4444,color:#7f1d1d,stroke-width:1px;
    classDef core fill:#eff6ff,stroke:#2563eb,color:#1e3a8a,stroke-width:1px;
    classDef success fill:#ecfdf5,stroke:#22c55e,color:#14532d,stroke-width:1px;

    class Claude,Gemini,Cursor,Copilot,Codex,OpenCode tools;
    class Chaos pain;
    class Source,Sync,Output core;
    class Result success;
```

### Typical workflow

```mermaid
flowchart LR
    Init[agentsync init<br/>Create or migrate config] --> Apply[agentsync apply<br/>Create or refresh symlinks]
    Apply --> Status[agentsync status<br/>Inspect sync state]
    Status --> Skill[agentsync skill ...<br/>Manage installed skills]

    classDef action fill:#f8fafc,stroke:#475569,color:#0f172a,stroke-width:1px;
    class Init,Apply,Status,Skill action;
```

## Why AgentSync?

Different AI coding tools expect configuration files in various locations:

| Tool               | Instructions                      | Commands             | Agents              | Skills             |
|--------------------|-----------------------------------|----------------------|---------------------|--------------------|
| **Claude Code**    | `CLAUDE.md`, `.claude/rules/`     | `.claude/commands/` (legacy) | `.claude/agents/` | `.claude/skills/`  |
| **GitHub Copilot** | `AGENTS.md`, `.github/copilot-instructions.md`, `.github/instructions/*.instructions.md` | `.github/prompts/*.prompt.md` | `.github/agents/*.agent.md` | Native `.agents/skills/` |
| **Gemini CLI**     | `GEMINI.md`                       | `.gemini/commands/**/*.toml` | `.gemini/agents/*.md` | Native `.agents/skills/` (also `.gemini/skills/`) |
| **Cursor**         | `AGENTS.md`, `.cursor/rules/*.mdc` | `.cursor/commands/*.md` (legacy) | `.cursor/agents/*.md` | Native `.agents/skills/` (also `.cursor/skills/`) |
| **VS Code**        | -                                 | -                    | -                   | -                  |
| **OpenCode**       | `AGENTS.md`                       | `.opencode/commands/` | `.opencode/agents/` | `.opencode/skills/` |
| **Z-Code**         | `AGENTS.md`                       | `.zcode/commands/`   | -                   | `.agents/skills/`  |
| **MiniMax Code**   | `AGENTS.md`                       | skills as `/commands` | -                  | `.agents/skills/` |
| **OpenAI Codex**   | `AGENTS.md`                       | -                    | `.codex/agents/*.toml` | Native `.agents/skills/` |
| **Pi Coding Agent** | `AGENTS.md`                      | `.pi/prompts/`, `.pi/SYSTEM.md`, `.pi/APPEND_SYSTEM.md` | - | `.agents/skills/` |
| **Qwen Code**      | `AGENTS.md`                       | `.qwen/commands/**/*.md` | `.qwen/agents/*.md` | Native `.agents/skills/` |
| **Kiro IDE**       | `AGENTS.md`, `.kiro/steering/*.md` | Slash commands from skills and agents | `.kiro/agents/*.{md,json}` | `.kiro/skills/` |
| **Kimi Code CLI**  | `AGENTS.md`, `.kimi-code/AGENTS.md` | Skills as `/skill:<name>` | `.kimi-code/agents/*.md` | `.kimi-code/skills/` (also `.agents/skills/`) |
| **Kilo Code**      | `AGENTS.md`, `.kilocode/rules/*.md` | `.kilo/commands/*.md` | `.kilo/agents/*.md` | Native `.agents/skills/` |
| **Command Code**  | `AGENTS.md` (or `.commandcode/AGENTS.md` fallback) | `.commandcode/commands/**/*.md` | `.commandcode/agents/*.md` | Native `.agents/skills/` |

AgentSync maintains a **single source of truth** in `.agents/` and creates symlinks where an agent
needs an agent-specific path. When an agent supports native discovery, such as Gemini CLI's
`.agents/skills/` alias, AgentSync avoids a redundant link.

For Gemini CLI, commands are project TOML files, subagents are Markdown files with YAML frontmatter,
and MCP servers are registered in `.gemini/settings.json`. AgentSync syncs only project-scoped
commands and subagents, uses native `.agents/skills/` discovery, and preserves unrelated settings
when merging MCP configuration. If Trusted Folders is enabled, project settings require a trusted
workspace. See Gemini
CLI's official [configuration](https://geminicli.com/docs/reference/configuration),
[skills](https://geminicli.com/docs/cli/skills), [custom commands](https://geminicli.com/docs/cli/custom-commands),
[subagents](https://geminicli.com/docs/core/subagents), and [MCP](https://geminicli.com/docs/tools/mcp-server)
documentation.

**Availability:** Google stopped serving Gemini CLI requests for Google AI Pro/Ultra and free
Gemini Code Assist for individual users on June 18, 2026. Gemini Code Assist Standard/Enterprise
organizations and paid Gemini or Gemini Enterprise Agent Platform API keys retain access. See
Google's [transition announcement](https://developers.googleblog.com/an-important-update-transitioning-gemini-cli-to-antigravity-cli).

Codex discovers project instructions from `AGENTS.md` and skills from `.agents/skills/` natively.
AgentSync syncs custom agent TOML files from `.agents/agents/` to `.codex/agents/` and generates
MCP server entries in `.codex/config.toml`. Codex custom prompts are deprecated in favor of skills;
AgentSync does not create project command files. Project `.codex/` configuration is loaded only for
trusted projects. See OpenAI's official [AGENTS.md guide](https://developers.openai.com/codex/agent-configuration/agents-md),
[skills](https://developers.openai.com/codex/build-skills), [subagents](https://developers.openai.com/codex/agent-configuration/subagents),
[custom prompts](https://developers.openai.com/codex/custom-prompts), [configuration](https://developers.openai.com/codex/config-file/config-basic),
and [MCP](https://developers.openai.com/codex/mcp) documentation.

Antigravity CLI reads root `AGENTS.md`, project skills, rules, and custom agents from their native
`.agents/` locations. AgentSync leaves those resources in place and generates workspace MCP servers
in `.agents/mcp_config.json`; it does not modify the global `~/.gemini/config/mcp_config.json`.
See Google's official [skills](https://antigravity.google/docs/skills),
[rules](https://antigravity.google/docs/rules), [custom agents](https://antigravity.google/docs/subagents),
and [MCP](https://antigravity.google/docs/mcp) documentation.

Qwen Code reads project context from `AGENTS.md` (and supports `QWEN.md`), Markdown commands from
`.qwen/commands/`, and Markdown subagents from `.qwen/agents/`. AgentSync links the canonical
`.agents/commands/` and `.agents/agents/` resources to those paths; Qwen discovers project skills
from `.agents/skills/` natively, so no duplicate skills target is created. MCP servers are written
to project `.qwen/settings.json` while unrelated settings and unmanaged servers are preserved; the
user-level `~/.qwen/settings.json` is not modified. See Qwen Code's official [context and settings](https://github.com/QwenLM/qwen-code/blob/main/docs/users/configuration/settings.md),
[commands](https://github.com/QwenLM/qwen-code/blob/main/docs/users/features/commands.md),
[skills](https://github.com/QwenLM/qwen-code/blob/main/docs/users/features/skills.md),
[subagents](https://github.com/QwenLM/qwen-code/blob/main/docs/users/features/sub-agents.md), and
[MCP](https://github.com/QwenLM/qwen-code/blob/main/docs/users/features/mcp.md) documentation.

Kiro IDE reads root and nested `AGENTS.md` files natively, loads workspace steering from
`.kiro/steering/`, skills from `.kiro/skills/`, and custom agents from `.kiro/agents/` as Markdown
or JSON. AgentSync links `.agents/rules/`, `.agents/skills/`, and supported `.agents/agents/` files
to those project locations; skills and agents appear as slash commands, so no separate command-file
target is configured. MCP servers use `.kiro/settings/mcp.json`; merge preserves unmanaged servers,
and AgentSync does not modify user-level `~/.kiro/` configuration. See Kiro's official
[steering](https://kiro.dev/docs/steering), [skills](https://kiro.dev/docs/skills),
[custom agents](https://kiro.dev/docs/custom-agents/creating), [slash commands](https://kiro.dev/docs/ide/chat/slash-commands),
and [MCP](https://kiro.dev/docs/mcp/configuration) documentation. Kiro workspace hooks live in
`.kiro/hooks/*.json` (global hooks are available to CLI V3 under `~/.kiro/hooks/`), but AgentSync
does not synchronize them because it has no canonical hooks source; see Kiro's official
[hooks documentation](https://kiro.dev/docs/hooks). Kiro-only MCP options such as `autoApprove`,
`disabledTools`, and `oauthScopes` are not represented by AgentSync's shared MCP schema.

Kimi Code CLI discovers project instructions and resources under `.kimi-code/` and also supports
shared `.agents/skills/` and `.agents/agents/` directories. AgentSync links canonical instructions,
skills, and Markdown subagents to `.kimi-code/AGENTS.md`, `.kimi-code/skills/`, and
`.kimi-code/agents/`; skills are invoked as slash commands, and there is no separate command
directory. Project MCP servers use `.kimi-code/mcp.json` (`mcpServers`), preserving unmanaged
servers and other project settings. The user data root defaults to `~/.kimi-code/` and moves when
`KIMI_CODE_HOME` is set; AgentSync never writes user-global files, and project-level MCP entries
override same-named user entries. See Kimi Code CLI's official
[data locations](https://www.kimi.com/code/docs/en/kimi-code-cli/configuration/data-locations.html),
[Agent Skills](https://www.kimi.com/code/docs/en/kimi-code-cli/customization/skills.html),
[agents](https://www.kimi.com/code/docs/en/kimi-code-cli/customization/agents.html), and
[MCP](https://www.kimi.com/code/docs/en/kimi-code-cli/customization/mcp.html) documentation.

Cursor reads `AGENTS.md` and `.agents/skills/` natively. AgentSync syncs `.agents/rules/*.mdc`,
Markdown subagents, and legacy Markdown slash commands to `.cursor/rules/`, `.cursor/agents/`, and
`.cursor/commands/`; skills are not duplicated. Project MCP servers use `.cursor/mcp.json`, while
user-level configuration remains untouched. Cursor recommends skills for reusable workflows in
place of legacy slash commands. See the official [rules](https://cursor.com/docs/rules),
[skills](https://cursor.com/docs/skills), [subagents](https://cursor.com/docs/subagents),
[MCP](https://cursor.com/docs/mcp), and [agent workflow](https://cursor.com/blog/agent-best-practices)
documentation.

GitHub Copilot in VS Code reads `AGENTS.md` and project skills from `.agents/skills/` natively.
AgentSync syncs shared instructions to `.github/copilot-instructions.md`, path-specific instruction
files (`*.instructions.md`), custom agents (`*.agent.md`), and prompt files (`*.prompt.md`) to
`.github/instructions/`, `.github/agents/`, and `.github/prompts/`. Keep the native suffixes and
`applyTo` frontmatter on targeted instruction files; AgentSync does not duplicate skills or modify
user-profile configuration. See the official [custom instructions](https://code.visualstudio.com/docs/agent-customization/custom-instructions),
[custom agents](https://code.visualstudio.com/docs/agent-customization/custom-agents),
[prompt files](https://code.visualstudio.com/docs/agent-customization/prompt-files), and
[Agent Skills](https://code.visualstudio.com/docs/agent-customization/agent-skills) documentation.

Kilo Code reads `AGENTS.md` and `.agents/skills/` natively. AgentSync syncs Markdown agents and
commands to `.kilo/agents/` and `.kilo/commands/`, and rules to `.kilocode/rules/`, which Kilo still
loads for backwards compatibility. MCP servers use an existing project `kilo.json` or `kilo.jsonc`
in the root or `.kilo/` directory, otherwise `.kilo/kilo.json`; other project settings and unmanaged servers are
preserved, while global `~/.config/kilo/kilo.jsonc` is not modified. See
Kilo Code's official [AGENTS.md](https://kilo.ai/docs/customize/agents-md),
[skills](https://kilo.ai/docs/customize/skills), [custom agents](https://kilo.ai/docs/customize/custom-subagents),
[workflows](https://kilo.ai/docs/customize/workflows), [rules](https://kilo.ai/docs/advanced-usage/custom-rules),
and [MCP](https://kilo.ai/docs/automate/mcp/using-in-kilo-code) documentation.

Command Code reads project `AGENTS.md` instructions, including nested files, and also checks
`.commandcode/AGENTS.md` as a project fallback. AgentSync uses root `AGENTS.md` as the canonical
instruction source; `init --wizard` warns if the fallback exists because its content should be
merged into `.agents/AGENTS.md` before applying. AgentSync syncs Markdown subagents from
`.agents/agents/` to `.commandcode/agents/` and preserves nested slash-command paths from
`.agents/commands/` under `.commandcode/commands/`.
Command Code discovers `.agents/skills/` natively, so AgentSync does not create a duplicate skills
target; a same-named skill in `.commandcode/skills/` takes precedence. Project MCP uses `.mcp.json`,
shared with Claude Code, while `~/.commandcode/mcp.json` remains untouched. See the official
[memory](https://commandcode.ai/docs/memory), [custom agents](https://commandcode.ai/docs/agents),
[skills](https://commandcode.ai/docs/skills), [MCP](https://commandcode.ai/docs/mcp), and
[settings](https://commandcode.ai/docs/settings) documentation.

OpenCode custom agent definitions in `.agents/agents/` are synced to `.opencode/agents/`, its
project-level discovery directory ([official documentation](https://opencode.ai/docs/agents)).

Claude Code reads project instructions from `CLAUDE.md` and `.claude/rules/**/*.md`, skills from
`.claude/skills/`, subagents from `.claude/agents/`, legacy slash commands from
`.claude/commands/`, and project MCP servers from `.mcp.json`. AgentSync links `.agents/rules/`
and `.agents/agents/` to the corresponding project directories; it does not install plugins or
modify `~/.claude/`. Skills are the recommended successor to custom commands, but existing command
files remain supported. All applicable `CLAUDE.md` instructions are loaded, so keep conflicting
instructions consistent; for duplicate subagent names in nested project directories, Claude Code
uses the definition nearest the working directory. See the official [directory guide](https://code.claude.com/docs/en/claude-directory),
[skills](https://code.claude.com/docs/en/skills), [subagents](https://code.claude.com/docs/en/sub-agents),
[MCP](https://code.claude.com/docs/en/mcp), and [features overview](https://code.claude.com/docs/en/features-overview).

Pi reads the root `AGENTS.md` as context without requiring trust; project `.agents/skills/` are
trust-gated. Pi also supports `.pi/skills/`, but its official skill discovery includes
`.agents/skills/` from the working directory through the repository root, so AgentSync uses the
canonical directory directly rather than creating a duplicate link. AgentSync syncs Markdown
commands as Pi prompt templates in `.pi/prompts/`, extensions to `.pi/extensions/`, and MCP
servers to `.pi/mcp.json`. Extensions execute inside Pi's process, so review them before trusting
a project. Optional `.agents/pi/SYSTEM.md` and
`.agents/pi/APPEND_SYSTEM.md` sources link to the project prompt files: the first replaces Pi's
default system prompt and the second appends to it. Pi loads project `.pi/` configuration only
after project trust is granted; a trusted project prompt file takes precedence over its matching
user-level file. AgentSync does not modify `~/.pi/agent/`, and Pi has no built-in subagent facility.
See Pi's official [configuration](https://docs.pi.dev/latest/configuration),
[skills](https://docs.pi.dev/latest/skills), [extensions](https://docs.pi.dev/latest/extensions),
[security and project trust](https://docs.pi.dev/latest/security), and
[MCP](https://docs.pi.dev/latest/mcp) documentation.

## Features

- 🔗 **Symlinks over copies** - Changes propagate instantly
- 📝 **TOML configuration** - Human-readable, easy to maintain
- 📋 **Gitignore management** - Automatically updates `.gitignore`
- 🛡️ **Safe** - Automatically backs up existing files before replacing them
- 🖥️ **Cross-platform** - Linux, macOS, Windows
- 🚀 **CI-friendly** - Gracefully skips when binary unavailable
- ⚡ **Fast** - Single static binary, no runtime dependencies
- 🧩 **Curated skills** - Install from the [dallay/agents-skills](https://github.com/dallay/agents-skills) collection or external providers

### Catalog validation

AgentSync ships a full catalog installation E2E check that validates every skill entry can still be
resolved, installed, and registered correctly.

- GitHub Actions workflow: `Catalog E2E`
- Manual run: Actions → **Catalog E2E** → **Run workflow**
- Scheduled run: every Monday at 08:00 UTC
- Local run:

```bash
git clone https://github.com/dallay/agents-skills ../agents-skills
export AGENTSYNC_LOCAL_SKILLS_REPO="$(pwd)/../agents-skills"
RUN_E2E=1 cargo test --test test_catalog_integration -- --ignored --nocapture
```

If you already keep `agents-skills` as a sibling checkout next to this repository, you can skip the
environment variable and let the test auto-discover that sibling path instead.

This check is intentionally separate from normal CI because it depends on external networks and
third-party skill repositories.

## Installation

### Node.js Package Managers (Recommended)

If you have Node.js (>=18) installed, the easiest way to install AgentSync is through a package manager.

#### Global Installation

```bash
# Using npm
npm install -g @dallay/agentsync

# Using pnpm
pnpm add -g @dallay/agentsync

# Using yarn (Classic v1)
yarn global add @dallay/agentsync

# Using bun
bun i -g @dallay/agentsync
```

#### One-off Execution

If you want to run AgentSync without a permanent global installation:

```bash
# Using npx (npm)
npx @dallay/agentsync apply

# Using dlx (pnpm)
pnpm dlx @dallay/agentsync apply

# Using dlx (yarn v2+)
yarn dlx @dallay/agentsync apply

# Using bunx (bun)
bunx @dallay/agentsync apply
```

#### Local Installation (Dev Dependency)

```bash
# Using npm
npm install --save-dev @dallay/agentsync

# Using pnpm
pnpm add -D @dallay/agentsync

# Using yarn
yarn add -D @dallay/agentsync

# Using bun
bun add -d @dallay/agentsync
```

### From crates.io (Rust)

If you have Rust installed, you can install AgentSync directly from [crates.io](https://crates.io/crates/agentsync):

```bash
cargo install agentsync
```

### From GitHub Releases (Pre-built Binaries)

Visit the [GitHub Releases](https://github.com/dallay/agentsync/releases) page to find the latest version number and correct platform identifier for your system.

To install via terminal, you can use the following script (be sure to replace the `<version>` placeholder with a real tag, e.g., `1.28.0`):

```bash
# Define version and platform
VERSION="<version>"
# Detect architecture (macOS)
PLATFORM=$([ "$(uname -m)" = "arm64" ] && echo "aarch64-apple-darwin" || echo "x86_64-apple-darwin")
# Or specify manually for Linux, e.g., x86_64-unknown-linux-gnu
# PLATFORM="x86_64-unknown-linux-gnu"
TARBALL="agentsync-${VERSION}-${PLATFORM}.tar.gz"

# Download binary and checksum
curl -LO "https://github.com/dallay/agentsync/releases/download/v${VERSION}/${TARBALL}"
curl -LO "https://github.com/dallay/agentsync/releases/download/v${VERSION}/${TARBALL}.sha256"

# Verify integrity
if command -v sha256sum >/dev/null; then
  sha256sum --check "${TARBALL}.sha256"
else
  shasum -a 256 --check "${TARBALL}.sha256"
fi

if [ $? -ne 0 ]; then
  echo "Error: Checksum verification failed!"
  exit 1
fi

# Extract and install
tar xzf "${TARBALL}"
sudo mv agentsync-*/agentsync /usr/local/bin/
```

### From Source (Requires Rust 1.89+)

Install directly from the GitHub repository (requires only Rust 1.89+; Node.js is not required):

```bash
cargo install --git https://github.com/dallay/agentsync
```

Or clone and build manually:

```bash
git clone https://github.com/dallay/agentsync
cd agentsync
cargo build --release

# The binary will be available at ./target/release/agentsync

```

## Quick Start

### New Projects

1. **Initialize configuration** in your project:

```bash
cd your-project
agentsync init
```

This creates `.agents/agentsync.toml` with a default configuration.

### Existing Projects with Agent Files

If you already have agent configuration files scattered across your project (like `CLAUDE.md`, `.cursor/rules/`, `.cursor/agents/`, `.cursor/commands/`, or `.github/copilot-instructions.md`), use the interactive wizard:

```bash
cd your-project
agentsync init --wizard
```

The wizard will scan for existing files, let you select which to migrate, and set up everything automatically.

---

1. **Edit the configuration** to match your needs (see [Configuration](#configuration))

2. **Apply the configuration**:

```bash
agentsync apply
```

1. **Add to your project setup** (e.g., `package.json`):

```json
{
  "scripts": {
    "prepare": "agentsync apply || true"
  }
}
```

### Team workflow note

AgentSync defaults to managed `.gitignore` mode (`[gitignore].enabled = true`), which is the recommended starting point for most teams. If your team intentionally wants to commit AgentSync-managed destinations instead, treat `[gitignore].enabled = false` as an explicit opt-out workflow. See the canonical guide: <https://dallay.github.io/agentsync/guides/gitignore-team-workflows/>

If you run AgentSync from Windows and need native symlink prerequisites, WSL guidance, or recovery steps, use the dedicated setup guide: <https://dallay.github.io/agentsync/guides/windows-symlink-setup/>

If your team wants `agentsync apply` to run after branch switches, merges, or rebases, use the Git hook automation guide for Lefthook, Husky, simple-git-hooks, and native hook examples: <https://dallay.github.io/agentsync/guides/git-hook-automation/>

## Usage

```bash
# Initialize a new configuration
agentsync init

# Initialize with interactive wizard (for existing projects with agent files)
agentsync init --wizard

# Apply configuration (create symlinks)
agentsync apply

# Clean existing symlinks before applying
agentsync apply --clean

# Remove all managed symlinks
agentsync clean

# Restore pre-apply state (remove managed symlinks, restore .bak backups)
agentsync revert

# Preview a revert, revert one agent, or keep .bak files for inspection
agentsync revert --dry-run
agentsync revert --agents claude
agentsync revert --keep-backups

# Use a custom config file
agentsync apply --config /path/to/config.toml

# Dry run (show what would be done without making changes)
agentsync apply --dry-run

# Skip gitignore reconciliation for this run only
agentsync apply --no-gitignore

# Filter by agent
agentsync apply --agents claude,copilot

# Verbose output
agentsync apply --verbose

# Show status of managed symlinks
agentsync status

# Run diagnostic and health check
agentsync doctor [--project-root <path>]

# Manage skills
agentsync skill install <skill-id>
agentsync skill update <skill-id>
agentsync skill uninstall <skill-id>
```

### Status

Verify the state of AgentSync-managed targets. Useful for local verification and CI.

```bash
agentsync status [--project-root <path>] [--json]
```

- `--project-root <path>`: Optional. Path to the project root to locate the agentsync config.
- `--json`: Output machine-readable JSON (pretty-printed).

`status` is sync-type aware:

- `symlink` targets are checked as one managed destination symlink.
- `symlink-contents` targets are checked as destination directories whose managed child entries are the symlinks.
- An existing empty `.agents/commands/` source directory is valid, so an empty destination like `.claude/commands/` is not reported as missing or "not a symlink" just because it currently has `0` managed entries.

Exit codes: 0 = no problems, 1 = problems detected (CI-friendly)

## Configuration

Configuration is stored in `.agents/agentsync.toml`:

```toml
# Source directory (relative to this config file)
source_dir = "."

# Optional: compress AGENTS.md and point symlinks to the compressed file
# compress_agents_md = false

# Default agents to run when --agents is not specified.
# If empty, all enabled agents will be processed.
default_agents = ["claude", "copilot"]

# Gitignore management
[gitignore]
enabled = true
marker = "AI Agent Symlinks"
# Additional entries to add to .gitignore (target destinations are added automatically)
entries = []

# Agent definitions
[agents.claude]
enabled = true
description = "Claude Code - Anthropic's AI coding assistant"

[agents.claude.targets.instructions]
source = "AGENTS.md"
destination = "CLAUDE.md"
type = "symlink"

[agents.claude.targets.commands]
source = "commands"
destination = ".claude/commands"
type = "symlink-contents"
pattern = "*.agent.md"
```

### MCP Support (Model Context Protocol)

AgentSync can automatically generate MCP configuration files for supported agents (Claude Code,
Command Code, GitHub Copilot, OpenAI Codex CLI, Gemini CLI, Kilo Code, Cursor, VS Code, OpenCode,
Z-Code, MiniMax Code, and Junie).

This allows you to define MCP servers once in `agentsync.toml` and have them synchronized to all
agent-specific config files.

```toml
[mcp]
enabled = true

# Strategy for existing files: "merge" (default) or "overwrite"
# "merge" preserves existing servers but overwrites conflicts with TOML config
merge_strategy = "merge"

# Define servers once
[mcp_servers.filesystem]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-filesystem", "."]

[mcp_servers.git]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-git", "--repository", "."]

# Optional fields:
# env = { "KEY" = "VALUE" }
# disabled = false
```

#### Supported Agents (canonical)

<!-- agentsync:mcp:start -->
- **Claude Code** — `.mcp.json` (agent id: `claude`) — JSON; Standard format
- **Command Code** — `.mcp.json` (agent id: `commandcode`) — JSON; Project-level standard format; shared with Claude Code
- **Claude Desktop** — `Global OS-dependent config` (agent id: `claude-desktop`) — JSON; Global; disabled by default
- **GitHub Copilot** — `.vscode/mcp.json` (agent id: `copilot`) — JSON; Shared with VS Code
- **OpenAI Codex CLI** — `.codex/config.toml` (agent id: `codex`) — TOML; Maps headers to http_headers
- **Gemini CLI** — `.gemini/settings.json` (agent id: `gemini`) — JSON; Adds trust: true
- **Qwen Code** — `.qwen/settings.json` (agent id: `qwen`) — JSON; Standard MCP format; preserves other project settings
- **Kiro IDE** — `.kiro/settings/mcp.json` (agent id: `kiro`) — JSON; Standard MCP format
- **Kimi Code CLI** — `.kimi-code/mcp.json` (agent id: `kimi`) — JSON; Standard MCP format; preserves other project settings
- **Kilo Code** — `.kilo/kilo.json` (agent id: `kilocode`) — JSON; Uses mcp, reuses existing project kilo.json or kilo.jsonc, preserves other settings
- **Antigravity CLI** — `.agents/mcp_config.json` (agent id: `antigravity`) — JSON; Project-level standard format; uses native .agents/ resources
- **VS Code** — `.vscode/mcp.json` (agent id: `vscode`) — JSON; Shared with GitHub Copilot
- **Cursor** — `.cursor/mcp.json` (agent id: `cursor`) — JSON; Standard format
- **OpenCode** — `opencode.json` (agent id: `opencode`) — JSON; Standard format
- **Pi Coding Agent** — `.pi/mcp.json` (agent id: `pi`) — JSON; Project-level standard format; preserves other project settings
- **Z-Code** — `.zcode/config.json` (agent id: `zcode`) — JSON; Uses the mcp.servers object and preserves other Z-Code settings
- **MiniMax Code** — `.mcp.json` (agent id: `minimax`) — JSON; Project-level standard format
- **Junie** — `.junie/mcp/mcp.json` (agent id: `junie`) — JSON; Standard format; preserves other project settings
<!-- agentsync:mcp:end -->

AgentSync supports the native MCP agents above. Command Code and Claude Code share the project `.mcp.json` destination. The typed registry and focused CI validator are authoritative.

AgentSync also supports 32+ configurable agents including Windsurf, Cline, Amazon Q, Aider, RooCode, Trae, and more. See the [full list in the documentation](https://dallay.github.io/agentsync/reference/configuration/).

See the [MCP Integration Guide](https://dallay.github.io/agentsync/guides/mcp/) for formatter details and merge behavior.

`agentsync revert` restores MCP configs from a whole-file snapshot stored outside the repository. Original configs may contain credentials, and snapshots have no automatic expiry; see the [MCP journal and restore guide](https://dallay.github.io/agentsync/guides/mcp/#reverting-mcp-configurations) for details.

#### Merge Behavior

When `merge_strategy = "merge"`:

1. AgentSync reads the existing config file (if it exists).
2. It adds servers defined in `agentsync.toml`.
3. **Conflict Resolution**: If a server name exists in both, the definition in `agentsync.toml` **wins** and overwrites the existing one.
4. Existing unmanaged servers are preserved. For Pi, Qwen Code, Kiro IDE, Kimi Code CLI, Kilo Code, and Junie, the journal tracks AgentSync-managed server names separately from the restore snapshot, so merge also preserves unmanaged servers added after the first apply and removes previously managed servers that are no longer declared. If no servers remain enabled, apply cleans up only a Junie destination already recorded in the journal.

### Target Types

| Type               | Description                                                   |
|--------------------|---------------------------------------------------------------|
| `symlink`          | Create a symlink to the source file/directory                 |
| `symlink-contents` | Create symlinks for each item in the source directory         |
| `nested-glob`      | Recursively discover files and create symlinks for each match |
| `module-map`       | Map centrally-managed source files to module directories      |

The `symlink-contents` type optionally supports a `pattern` field (glob pattern like `*.md`) to
filter which items to link. AgentSync treats the destination as a managed directory container, so
`agentsync status` validates the child links inside that directory instead of expecting the
directory itself to be a symlink.

#### Nested Glob Target (`nested-glob`)

The `nested-glob` type discovers files matching a recursive glob pattern and creates a symlink
for each discovered file.  This is ideal for **monorepos and multi-module projects** where
different subdirectories contain their own `AGENTS.md` files.

```toml
[agents.claude.targets.nested]
# Root directory to search (relative to the project root)
source = "."

# Glob pattern – supports ** for multi-level directory matching
pattern = "**/AGENTS.md"

# Paths to exclude (matched against each file's path relative to source)
exclude = [
    ".agents/**",
    "node_modules/**",
    "**/target/**",
    "**/build/**",
    "**/dist/**",
    "**/.git/**",
]

# Destination template – placeholders replaced for each discovered file:
#   {relative_path}  parent directory relative to `source`  (e.g. clients/agent-runtime)
#                    For files at the root of `source`, this is "." (not empty)
#   {file_name}      file name                               (e.g. AGENTS.md)
#   {stem}           file name without extension             (e.g. AGENTS)
#   {ext}            file extension without leading dot      (e.g. md)
destination = "{relative_path}/CLAUDE.md"

type = "nested-glob"
```

Given the structure:

```
project-root/
├── .agents/
│   └── AGENTS.md          # excluded by .agents/**
├── clients/
│   └── agent-runtime/
│       └── AGENTS.md      # → clients/agent-runtime/CLAUDE.md
└── modules/
    └── core-kmp/
        └── AGENTS.md      # → modules/core-kmp/CLAUDE.md
```

AgentSync would create:

- `clients/agent-runtime/CLAUDE.md` → symlink to `clients/agent-runtime/AGENTS.md`
- `modules/core-kmp/CLAUDE.md` → symlink to `modules/core-kmp/AGENTS.md`

## Project Structure

```
.agents/
├── agentsync.toml      # Configuration file (source of truth for MCP)
├── AGENTS.md           # Main agent instructions (single source)
├── commands/           # Canonical agent commands source
│   ├── review.agent.md
│   └── test.agent.md
├── skills/             # Shared knowledge/skills
│   └── kotlin/
│       └── SKILL.md
└── prompts/            # Reusable prompts
    └── code-review.prompt.md
```

After running `agentsync apply`:

```
project-root/
├── CLAUDE.md           → .agents/AGENTS.md
├── GEMINI.md           → .agents/AGENTS.md
├── AGENTS.md           → .agents/AGENTS.md
├── .mcp.json           (Generated from agentsync.toml)
├── .claude/
│   ├── commands/       → managed directory with symlinks to .agents/commands/*.agent.md
│   └── skills/         → symlinks to .agents/skills/*
├── .gemini/
│   ├── settings.json   (Generated from agentsync.toml)
│   ├── commands/       → managed directory with symlinks to .agents/commands/*.agent.md
│   └── skills/         → symlinks to .agents/skills/*
└── .github/
    ├── copilot-instructions.md → .agents/AGENTS.md
    └── agents/         → symlinks to .agents/commands/*.agent.md
```

## CI/CD Integration

AgentSync gracefully handles CI environments where the binary isn't available:

```json
{
  "scripts": {
    "agents:sync": "pnpm exec agentsync apply",
    "prepare": "lefthook install && pnpm run agents:sync"
  }
}
```

The symlinks are primarily for local development. CI builds typically don't need them.

### Installing in CI

If you need agentsync in CI, you can download the latest version automatically using `jq` for robust parsing:

```yaml
- name: Install agentsync
  env:
    GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}
  run: |
    # Fetch latest version using GitHub API and jq
    LATEST_TAG=$(curl -s -H "Authorization: Bearer $GH_TOKEN" \
      https://api.github.com/repos/dallay/agentsync/releases/latest | jq -r '.tag_name')
    
    if [ "$LATEST_TAG" == "null" ] || [ -z "$LATEST_TAG" ]; then
      echo "Error: Failed to fetch latest release tag"
      exit 1
    fi
    
    VERSION=${LATEST_TAG#v}
    PLATFORM="x86_64-unknown-linux-gnu"
    
    curl -LO "https://github.com/dallay/agentsync/releases/download/${LATEST_TAG}/agentsync-${VERSION}-${PLATFORM}.tar.gz"
    tar xzf agentsync-${VERSION}-${PLATFORM}.tar.gz
    sudo mv agentsync-*/agentsync /usr/local/bin/
```

## Skills

AgentSync includes a curated skill catalog with 200+ skills across 110+ technologies. Skills are small bundles of AI-agent instructions that can be installed into your project.

- **[dallay/agents-skills](https://github.com/dallay/agents-skills)** — Canonical home for all dallay-maintained skills. Community contributions welcome via PR.
- **External providers** — Skills from Angular, Vercel, Cloudflare, Expo, Stripe, and many more are resolved from their respective repositories.

```bash
# Detect project technologies and get skill recommendations
agentsync skill suggest

# Install a skill
agentsync skill install docker-expert

# Install all recommended skills non-interactively
agentsync skill suggest --install --all
```

See the [Skills Guide](https://dallay.github.io/agentsync/guides/skills/) for full documentation.

## Getting Started (Development)

This project is a monorepo containing a Rust core and a JavaScript/TypeScript wrapper.

### Repository Structure

- `src/`: Core logic and CLI implementation in **Rust**.
- `npm/agentsync/`: **TypeScript** wrapper used for NPM distribution.
- `website/docs/`: Documentation site built with **Starlight**.
- `tests/`: Integration tests for the CLI.

### Prerequisites

- [**Rust**](https://www.rust-lang.org/tools/install) (1.89+ recommended)
- [**Node.js**](https://nodejs.org/) (match `.nvmrc` — `26.15.1` — for development; runtime minimum for the npm wrapper is `>=18`)
- [**pnpm**](https://pnpm.io/installation)

### Setup

1. **Install JavaScript dependencies:**

    ```bash
    pnpm install
    ```

2. **Build the Rust binary:**

    ```bash
    cargo build
    ```

### Common Commands

This project uses a `Makefile` to orchestrate common tasks.

- **Run Rust tests:**

    ```bash
    make rust-test
    ```

- **Run JavaScript tests:**

    ```bash
    make js-test
    ```

- **Build all components:**

    ```bash
    make all
    ```

- **Run full verification (lint + build + test):**

    ```bash
    make verify-all
    ```

- **Lint the code:**

    ```bash
    # Rust
    cargo clippy
    # JavaScript/TypeScript
    pnpm run biome:check
    ```

- **Format the code:**

    ```bash
    make fmt
    ```

### Release Process

Releases are automated with [`release-please`](https://github.com/googleapis/release-please-action) in [`.github/workflows/release.yml`](.github/workflows/release.yml) using [`release-please-config.json`](release-please-config.json). Pushing Conventional Commits to `main` opens or updates a release PR; merging that PR tags the release and publishes cross-platform binaries, npm packages, the crates.io crate, and Docker images.

To preview a release build without creating a tag or publishing artifacts, trigger the **Release** workflow manually in GitHub Actions via `workflow_dispatch` with the `dry_run` input set to `true`.

## Troubleshooting

### `PNPM_NO_MATURE_MATCHING_VERSION`

If `pnpm install` fails with this error, it's likely due to a strict package release age policy. You can try installing with `--ignore-scripts` or wait for the package to "mature" in the registry.

### Lefthook installation failure

If `pnpm install` fails during the `lefthook` setup, you can try:

```bash
pnpm install --ignore-scripts
```

### Build failures (Rust)

Ensure you have the latest stable Rust toolchain installed. You can update with `rustup update stable`.

### Symlink creation fails on Windows

Use the dedicated Windows setup guide for native prerequisites, WSL positioning, verification, and recovery steps: <https://dallay.github.io/agentsync/guides/windows-symlink-setup/>

## Inspiration

- [Ruler](https://github.com/intellectronica/ruler) - Similar concept but copies files instead of
  using symlinks

## Contributing

Contributions are welcome! Please see [CONTRIBUTING.md](CONTRIBUTING.md) for guidelines on how to get started.

## License

MIT License - see [LICENSE](LICENSE) for details.
