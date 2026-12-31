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
runs apply, starts MCP servers or uploads reports. Project checks run only
after successful inspection. The selected directory must contain its own
`agentsync.toml` or `.agents/agentsync.toml`.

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
- `offline: "true"` requires `archive` and fails before downloading anything.
  The default permits fetching the pinned binary. All checks disable update checks.
- `checks` defaults to `none`. Use a comma-separated list such as `audit,plugins,status`.
  Checks run once each in that order and stop at the first failure. They cover
  the project, even though inspection selects one agent.
- `audit` runs static `audit --all --format json` (schema 2). `fail-on` accepts
  `warning` or `error` (default). Incomplete scans always fail. Annotations
  contain counts by severity and allowlisted rule, with unknown rules grouped as `other`.
- `plugins` checks `plugin status --json` using local snapshots only.
  `status` checks all managed destinations via `status --json`. Select it
  only when those destinations already exist. Never run apply on an untrusted PR.
- `sarif: "true"` requires `audit`. The `sarif-file` output points to a local
  SARIF 2.1.0 file in runner temp even when completed findings fail the threshold.
  Each aggregate points to the project config, not the affected skill. The
  repository-relative config path is included. Raw paths to findings, messages,
  snippets and credentials are omitted. Use a disposable runner.
- The pinned CLI lacks JSON for lock verification and does not provide
  `policy check`. Neither is accepted in `checks`.

Use a fresh runner without secrets. Keep the Action reference, version and
digest in trusted workflow configuration. Never derive them from PR files.
Avoid pull_request_target with untrusted checkouts. The workspace path check
does not sandbox file references within the configuration.

## Optional code scanning upload

Keep PR validation read-only. For a separate trusted push workflow on a
protected branch, grant the job `contents: read`, `actions: read` and
`security-events: write` only if code scanning is enabled and authorized.
Set the repository variable `ALLOW_AGENTSYNC_SARIF` to `true` only for that job.
After checkout, use the following steps. Without the upload step, the Action
has no upload capability or token input.

```yaml
- uses: dallay/agentsync/.github/actions/validate@REVIEWED_COMMIT_SHA
  id: validate
  with:
    agent: opencode
    checks: audit,plugins
    fail-on: warning
    sarif: "true"
- uses: github/codeql-action/upload-sarif@536ab0cf61cdc964bbc218ac93b5274e7c297b2c # v4
  if: >-
    !cancelled() && github.event_name == 'push' && github.ref_protected &&
    vars.ALLOW_AGENTSYNC_SARIF == 'true' && steps.validate.outputs.sarif-file != ''
  with:
    sarif_file: ${{ steps.validate.outputs.sarif-file }}
    category: agentsync-audit
```

## Failures

| Condition | Result |
| --- | --- |
| Unsupported runner, download, digest or version mismatch | Installation fails before inspection |
| Malformed TOML, invalid report or unknown schema | Generic inspection error |
| Unknown, disabled or empty agent | Action fails even when the CLI only warns |
| Missing source or collision | Strict inspection fails with a diagnostic code |
| Missing generated link alone | Pass unless status is selected |
| Missing plugin snapshot | Plugin check fails without restoring |
| Audit reaches threshold | CLI exit 1, local report available if requested |
| Unsupported schema or invalid input | Action fails without printing raw data |

The Action preserves nonzero CLI exit codes for the additional checks.
To validate fixture output against the SARIF schema, set `AS_SARIF_SCHEMA`
to a trusted local copy of the SARIF 2.1.0 JSON schema and install Python
`jsonschema` before running `bash test.sh ARCHIVE VERSION INTEGRITY`.

Raw reports and stderr stay in a temporary directory cleaned on exit.
Reproduce locally with `agentsync inspect --agent opencode --strict --json`.
Review diagnostics privately before sharing them.
