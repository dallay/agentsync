# Validate an AgentSync project

Use this composite Action on a GitHub-hosted Ubuntu x64 runner. Replace
`REVIEWED_COMMIT_SHA` with the full reviewed AgentSync commit containing the Action.

```yaml
name: AgentSync
on: pull_request
permissions:
  contents: read
jobs:
  inspect:
    runs-on: ubuntu-24.04
    timeout-minutes: 5
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7
        with:
          persist-credentials: false
      - uses: dallay/agentsync/.github/actions/validate@REVIEWED_COMMIT_SHA
        with:
          agent: opencode
          path: .
```

The check runs `agentsync inspect --strict --json` on one enabled agent.
Missing generated links are expected on a clean checkout. The Action never
runs apply, starts MCP servers, uploads reports or checks materialized status.
It does not enforce audit, lock or policy checks.

## Inputs and trust

- `agent` is required. Use one invocation per assistant.
- `path` defaults to the workspace root. Subdirectories must resolve inside it.
- `version` and `integrity` pin the Linux x64 npm tarball and its SHA-512 SRI.
  Update both together from a reviewed release. The default CLI is 1.54.0
  (inspect schema 1). It predates profiles. For profile-aware validation,
  supply a reviewed compatible release with profile support. The Action
  accepts inspect schemas 1 through 4.
- `archive` accepts an absolute path to a preloaded platform tarball for
  fully offline operation. Otherwise the only intended network request is
  the package download from registry.npmjs.org. No npm scripts run.

Use a fresh runner without secrets. Keep the Action reference, version and
digest in trusted workflow configuration. Never derive them from PR files.
Avoid pull_request_target with untrusted checkouts. The workspace path check
does not sandbox file references within the configuration.

## Failures

| Condition | Result |
| --- | --- |
| Unsupported runner, download, digest or version mismatch | Installation fails before inspection |
| Malformed TOML, invalid report or unknown schema | Generic inspection error |
| Unknown, disabled or empty agent | Action fails even when the CLI only warns |
| Missing source or collision | Strict inspection fails with a diagnostic code |
| Missing generated link alone | Pass |

Raw reports and stderr stay in a temporary directory cleaned on exit.
Reproduce locally with `agentsync inspect --agent opencode --strict --json`.
Review diagnostics privately before sharing them.
