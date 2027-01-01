# @dallay/agentsync

[![npm version](https://img.shields.io/npm/v/@dallay/agentsync.svg)](https://www.npmjs.com/package/@dallay/agentsync)  
[![license](https://img.shields.io/npm/l/@dallay/agentsync.svg)](https://github.com/dallay/agentsync/blob/main/LICENSE)  
[![repository](https://img.shields.io/badge/repo-dallay%2Fagentsync-blue)](https://github.com/dallay/agentsync)

Effortlessly synchronize AI agent configurations across tools like Copilot, Claude, Cursor, and other MCP-compatible servers using symbolic links and an intuitive CLI.

🌟 **[Explore the Full Documentation Here](https://dallay.github.io/agentsync/)**

---

## ✨ Key Features

- **Simple CLI**: Manage symbolic links with minimal setup.
- **Multi-assistant support**: Compatible across Copilot, Claude, Gemini, Cursor, VS Code, OpenCode and 32+ more assistants.
    See the full list and file locations in the main documentation: https://dallay.github.io/agentsync/ (or the repo README).
- **Cross-platform binaries**: Available for Linux, MacOS, and Windows.
- **Node.js integration**: Use programmatically within your applications.

---

## 🚀 Installation

Make sure you have Node.js (>=18) installed.

### Using `pnpm` (recommended):

```bash
pnpm install -g @dallay/agentsync
```

### Using `npm`:

```bash
npm install -g @dallay/agentsync
```

### Using `yarn`:

```bash
yarn global add @dallay/agentsync
```

### Using `bun`:

```bash
bun add -g @dallay/agentsync
```

Verify installation:

```bash
agentsync --help
```

---

## 🛠️ Usage

### Managing Configurations

#### Sync Configurations:

Run the following to create symbolic links across your AI coding assistants:

```bash
agentsync apply
```

AgentSync defaults to managed `.gitignore` mode (`[gitignore].enabled = true`), which is the recommended starting point for most teams. If your team intentionally wants to commit AgentSync-managed destinations, treat `[gitignore].enabled = false` as an opt-out workflow instead of a new default. Full guide: https://dallay.github.io/agentsync/guides/gitignore-team-workflows/

Running from Windows? Use the setup guide for native symlink prerequisites, WSL as an optional lower-friction path, and verification steps: https://dallay.github.io/agentsync/guides/windows-symlink-setup/

#### Clean Configurations:

Remove previously created symbolic links:

```bash
agentsync clean
```

🎯 **Example Workflows**:

- **Programmatic Usage in Node.js**:

   ```javascript
   const { main } = require('@dallay/agentsync');

   main(['apply']).catch((error) => {
      console.error(error);
      process.exit(1);
   });
   ```

- **Integrate with npm scripts**:
   Add configuration syncing to your npm scripts to automate process workflows.
   For example, in your `package.json`:

   ```json
   {
     "scripts": {
       "precommit": "pnpm exec agentsync apply --dry-run",
       "prepare": "pnpm exec agentsync apply"
    }
   }
   ```

   If your team also wants `agentsync apply` to run after branch switches, merges, or rebases, see the Git hook automation guide for Lefthook, Husky, `simple-git-hooks`, and native Git hook examples: https://dallay.github.io/agentsync/guides/git-hook-automation/

- For complex workflows, see the [detailed API documentation](https://dallay.github.io/agentsync/).

## MCP & Skills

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
- The typed registry and focused CI validator govern this list.
- Skills live under `.agents/skills/` in the project.

---

## 👷 Development

This package is part of the [AgentSync mono-repo](https://github.com/dallay/agentsync). It serves as a Node.js wrapper for the high-performance Rust core.

### Prerequisites

- [pnpm](https://pnpm.io/): Dependency manager.
- [Node.js](https://nodejs.org/): Match `.nvmrc` (`26.15.1`) for development (runtime minimum is `>=18`).
- [TypeScript](https://www.typescriptlang.org/): `npm/agentsync/package.json` uses `tsc --noEmit` for `typecheck`, `tsc` plus setting executable permissions on `lib/cli.js` for `build`, and `typecheck`, `build`, and `node --test test/*.test.js` for `test`.
- [Rust](https://www.rust-lang.org/): For building the core CLI.

### Steps

1. Clone the repository:

   ```bash
   git clone https://github.com/dallay/agentsync.git
   cd agentsync
   ```

2. Install dependencies:

   ```bash
   pnpm install
   ```

3. Build (compiles TypeScript with `tsc` and marks `lib/cli.js` executable):

   ```bash
   make js-build
   # or
   pnpm --filter @dallay/agentsync run build
   ```

4. Run tests and type checks (`typecheck`, `build`, and `node --test test/*.test.js`):

   ```bash
   make js-test
   # or
   pnpm --filter @dallay/agentsync run test
   # or type check only:
   pnpm --filter @dallay/agentsync run typecheck
   ```

5. Format:

   ```bash
   make fmt
   ```

---

## 🛠️ Troubleshooting

### `PNPM_NO_MATURE_MATCHING_VERSION`

If `pnpm install` fails with this error, it's likely due to a strict package release age policy. You can try installing with `--ignore-scripts` or wait for the package to "mature" in the registry.

### Lefthook installation failure

If `pnpm install` fails during the `lefthook` setup, you can try:

```bash
pnpm install --ignore-scripts
```

---

## 🌐 Resources

- **Project Repository**: [GitHub Repository](https://github.com/dallay/agentsync)
- **Submit Issues**: [GitHub Issues](https://github.com/dallay/agentsync/issues)
- **Explore Full Documentation**: [Documentation Website](https://dallay.github.io/agentsync/)

---

## 📜 License

MIT License. See the [LICENSE](https://github.com/dallay/agentsync/blob/main/LICENSE) for details.

---

## 🙏 Acknowledgments

Special thanks to the developer community for their contributions and feedback. For suggestions and improvements, feel free to open a pull request!

---

📣 Ready? Start syncing agent configs today with `@dallay/agentsync`!
