---
title: "ADR-001: ResolvedConfiguration Contract, Provenance, and Capability Boundaries"
description: "Defines the ResolvedConfiguration contract for inspection, profiles, and policy features."
---

# ADR-001: ResolvedConfiguration Contract, Provenance, and Capability Boundaries

**Status:** Accepted — maintainer ratification received 2026-12-14; independent inspection security review completed, with issue follow-ups remaining.  
**Date:** 2026-11-23  
**Issue:** #701  
**Epic:** #686  
**Unblocks:** #689, #690, #693, #694, #696, #698

## Context

AgentSync needs a shared, read-only, provenance-aware representation of what it **intends** to manage. This contract enables inspection (#689), profiles (#690), native adapters (#693), policy packs (#694), and imports (#696) to share deterministic semantics without premature vendor-specific implementation.

The existing `src/inspect.rs` module already implements a working `ResolvedConfiguration` type. This ADR ratifies that implementation as the basis for the canonical contract, with the rules below.

## Decision

### ResolvedConfiguration Schema

The `ResolvedConfiguration` struct in `src/inspect.rs` is the canonical representation:

```rust
pub struct ResolvedConfiguration {
    pub schema_version: u32,      // Currently 3
    pub scope: String,            // "agentsync-managed"
    pub agent: String,            // Agent identifier
    pub items: Vec<ManagedItem>, // Configured targets
    pub mcp: McpReport,          // MCP server status
    pub diagnostics: Vec<Diagnostic>, // Issues found
    pub scope_notice: String,    // Scope disclaimer
}
```

### Item States

Each managed item has one of five states:

| State | Meaning |
|-------|---------|
| `configured` | Source does not exist yet |
| `projected` | Source exists, destination not materialized |
| `observed` | Source exists, destination matches projection |
| `unsupported` | AgentSync has no projection for the capability; this does not assert provider support |
| `conflicted` | Observed destination differs from projection, or a declaration collision exists |

### Provenance Model

Every item carries explicit provenance:
- `origin`: Where the configuration came from (`"config"` or `"plugin"`)
- `profile`: Optional selected profile that contributed the effective value; it does not replace `origin`
- `owner`: Who owns the configuration (`"agentsync"` or plugin identifier)
- `provider_support`: Whether the provider supports this target (`"unknown"` means not asserted)

### Capability Boundaries

**Config-internal fields** (no cross-agent semantic mapping needed):
- `kind`, `target`, `sync_mode`, `source`, `destination`
- `state`, `observed`, `children`

**Fields requiring future typed capability adapter** (#693):
- Agent roles/subagents
- Permissions
- Hooks
- Provider-specific semantics

### Source-of-Truth and Merge Precedence

1. Explicit `agentsync.toml` declarations form the base set of AgentSync-managed intent.
2. Plugin contributions are namespaced and included only when approved by the configured allowlist.
3. If an explicit declaration and an approved plugin contribution have the same MCP name and
   identical server configurations, `apply` generates one server and `inspect` reports only the
   explicit `config` row. If their configurations differ, `inspect` reports a collision and marks
   the plugin row `conflicted` and `included: false`; `apply` returns a collision error rather than
   continuing with the explicit server.
4. Agent filters and disabled entries are respected; disabled MCP servers are not generated.
5. The configured MCP merge strategy controls how `apply` interacts with entries already present in
   the destination. Materialized files are observed state, not a source of truth that overrides
   declarations or projections. Inspection may report destination interactions but does not emit
   unmanaged server values.

### Contract Examples and Test Traceability

| Case | Expected contract | Existing evidence |
|------|-------------------|-------------------|
| OpenCode projection and plugin approval | Report managed targets and include plugin MCP only when approved. | `tests/contracts/test_inspect_output.rs::inspect_projects_approved_plugin_mcp_and_reports_pending_plugin_mcp` |
| Codex projection | Report canonical project-relative source and destination paths. | `tests/contracts/test_inspect_output.rs::inspect_codex_projects_canonical_sources_and_destinations` |
| Different explicit/plugin MCP configurations with the same name | `inspect` reports a collision and marks the plugin row `conflicted` and `included: false`; `apply` fails before materializing MCP output. | `tests/contracts/test_inspect_output.rs::inspect_reports_plugin_mcp_collision_with_explicit_server`; `tests/plugins_mcp.rs::apply_rejects_differing_explicit_and_plugin_mcp_servers` |
| Unsupported plugin component | Report an `unsupported-plugin-component` warning without claiming provider capability. | `tests/contracts/test_inspect_output.rs::inspect_reports_plugin_error_when_lockfile_is_missing` |
| Identical explicit/plugin MCP configurations with the same name | `apply` accepts equal declarations as one server; `inspect` deduplicates the plugin contribution and keeps one included `config` row. | `tests/plugins_mcp.rs::apply_accepts_identical_explicit_and_plugin_mcp_servers` checks dry-run acceptance; `tests/contracts/test_inspect_output.rs::inspect_deduplicates_identical_explicit_and_plugin_mcp_declarations` checks inspection. |

### Error/Warning Behavior

| Condition | Severity | Code |
|-----------|----------|------|
| Agent not configured | Warning | `AgentNotConfigured` |
| Missing source | Error | `MissingSource` |
| Drifted symlink | Warning | `DriftedSymlink` |
| Broken symlink | Error | `BrokenSymlink` |
| Destination collision | Error | `DestinationCollision` |
| MCP name collision | Error | `McpNameCollision` |
| Unsupported target | Warning | `UnsupportedTarget` |
| Missing plugin snapshot | Warning | `MissingPluginSnapshot` |
| Disabled MCP server | Info | `DisabledMcpServer` |
| Pending plugin approval | Warning | `PendingPluginApproval` |
| Unsupported plugin component | Warning | `UnsupportedPluginComponent` |
| Existing MCP server | Info/Warning | `ExistingMcpServer` |
| Disabled agent | Info | `DisabledAgent` |

### Relative-Path Portability

Configured source, destination, and diagnostic paths are made project-relative with forward slashes.
Lexical parent traversal is normalized; paths that escape the project root are represented as
`"<outside-project>"`. Observed symlink target text remains relative to its destination when it
resolves lexically inside the project, and is represented as `"<outside-project>"` when it escapes.

### Schema Versioning

The `schema_version` field allows future breaking changes while maintaining backward compatibility for consumers. Current version is 3. Version 2 anonymizes MCP environment/header map keys with deterministic `entry_N` labels; consumers must not interpret those labels as configured names. Version 3 adds optional profile provenance to managed items and explicit MCP server rows while keeping `origin` values limited to `config` and `plugin`.

### Redaction Hooks

Inspection applies redaction before serializing sensitive values, with known limitations documented
in ADR-002:
- Environment variables: classified as `"environment-reference"` or `"redacted-literal"`
- Headers: same classification
- URLs: authority credentials, non-empty paths, fragments, and queries containing raw semicolons
  are redacted; other query keys are percent-decoded before sensitive-key matching
- MCP command args: recognized sensitive flags and URL-valued arguments are redacted through the
  shared secret-handling implementation
- Observed symlink targets: targets inside the project retain destination-relative text or become
  project-relative paths; targets outside the project are represented as `"<outside-project>"`

Environment and header map keys are replaced with deterministic `entry_N` labels in inspection
output; the report retains only value classifications. Unclassified positional command arguments
may remain visible; inspection is not a general secret scanner. These limitations do not expose
values classified as sensitive by the documented rules.

See ADR-002 for the complete redaction contract.

## Scope Notice

**AgentSync-managed effective configuration is NOT vendor runtime-effective configuration.** User, global, organization, and session controls may be outside project ownership. The `scope_notice` field always contains this disclaimer.

## Dependency Map

| Feature | Can Implement Now | Belongs to Future |
|---------|-------------------|-------------------|
| `inspect` command | ✅ Uses ResolvedConfiguration directly | - |
| Profiles (#690) | ✅ Can layer on ResolvedConfiguration | - |
| Native adapters (#693) | ❌ Requires capability adapter contract | Full translation |
| Imports (#696) | ✅ Can use ResolvedConfiguration for diffs | Provider-specific parsing |
| Policy packs (#694) | ✅ Can validate against ResolvedConfiguration | - |

### Policy Pack Inheritance (#868)

Policy pack inheritance does not change the `ResolvedConfiguration` contract. `policy check` reads
local packs under `.agents/policies/`, resolves schema-3 parents by exact version and SHA-256, and
evaluates the monotonic effective rules offline. Child packs cannot relax inherited requirements,
denials, allowlists or limits; incompatible effective rules fail closed.

The schema-2 `policy check --json` report exposes normalized, secret-redacted effective rules and
relative pack provenance. It omits policy source text and `guidance` values. Parent resolution does
not fetch content, execute files, write locks or alter project configuration.

## Security Review

An independent review of inspection and its regression tests found and prompted fixes for URL
signature query values, semicolon-delimited queries, fragments, protocol-relative userinfo, sensitive
values in URL paths and MCP arguments, and observed symlink targets outside the project. The contract test
`tests/contracts/test_inspect_output.rs::inspect_json_is_stable_read_only_and_secret_safe` now
checks canaries for these cases, including inline and protocol-relative argument URLs.

- No sensitive environment or literal secret values are exposed in diagnostic material
- All redaction happens before serialization
- Plugin MCP contributions are checked against approval lists
- No network access during resolution
- No script execution during resolution

The review confirmed redaction occurs before serialization for these structured fields. Environment
and header map keys are anonymized as deterministic `entry_N` labels; project-path traversal and
relative outside symlink targets are masked before serialization. Unclassified positional argument
values remain a limitation because inspection does not attempt general-purpose secret detection.

## Ratification and Follow-ups

**Ratification:** approved by the maintainer on 2026-12-14. The accepted decision is the versioned,
read-only `ResolvedConfiguration` contract and its provenance/capability boundaries, including the
MCP precedence rules above. Identical explicit and approved plugin declarations represent one
effective server for `apply`, while inspection keeps one explicit `config` row. Differing
declarations are a collision: inspection reports the plugin row as conflicted and not included,
while `apply` fails rather than continuing with the explicit server. Materialized destinations are
observed state, not an authority over declared intent.

Before closing #701, maintainers should:

- [x] Review and ratify this contract, keeping it aligned with the companion SDD specification.
- [x] Complete the independent inspection security review required by #701.
- [x] Link this decision from follow-up issues #689, #690, and #693.
- [x] Confirm the OpenCode, Codex, unsupported-component, identical-declaration, and differing-
  collision inspection cases remain covered by their cited tests.
- [x] Add regression coverage for the `apply` collision failure.
- [x] Add a dry-run regression test confirming identical declarations are accepted by `apply`.

## Consequences

This ADR records the accepted contract and distinguishes it from current behavior. Tests cover
inspection deduplication for identical declarations, dry-run acceptance of identical declarations
by `apply`, inspection of differing collisions, and `apply` rejection of differing collisions. The
independent inspection security review is complete; documented redaction limitations remain.

### Positive
- All inspection, profiling, and policy features share one deterministic model
- Clear separation between AgentSync-managed and vendor runtime configuration
- Versioned schema allows evolution without breaking consumers
- Provenance tracking enables audit trails

### Negative
- Consumers must handle all five item states
- Redaction means some values cannot be used directly for runtime configuration
- Scope limitations mean this cannot replace vendor runtime introspection

## References

- `src/inspect.rs` - Implementation
- `src/config.rs` - Configuration types
- `src/plugins.rs` - Plugin provenance
- `src/mcp.rs` - MCP formatting
- `src/commands/inspect.rs` - CLI command
- ADR-002 - Secret reference and redaction contract
