---
title: "ADR-002: Secret Reference, Redaction, and Reproducibility Contract"
description: "Defines the contract for secret references, redaction, and reproducibility in AgentSync."
---

# ADR-002: Secret Reference, Redaction, and Reproducibility Contract

**Status:** Accepted — maintainer ratification received 2026-12-14; formal security review remains pending before issue closure.
**Date:** 2026-11-23  
**Issue:** #702  
**Epic:** #686  
**Unblocks:** #688, #689, #690, #691, #694, #696, #699

## Context

AgentSync handles MCP server configurations that may contain secrets (API keys, tokens, credentials).
Resolved secret values must never be persisted in lockfiles, diagnostics, logs, or generated
artifacts. Configurations may contain references and legacy plaintext values while users migrate;
those literals must be treated as sensitive and redacted outside the source configuration. This ADR
defines a single contract for secret references, redaction, and reproducibility.

## Decision

### Secret Reference Syntax

`${ENV_NAME}` is the canonical late-bound reference syntax, where `ENV_NAME` is a valid environment
variable name (alphanumeric and underscores, starting with a letter or underscore). For backward
compatibility, `$ENV_NAME` remains a recognized legacy form while the parser accepts it; it must not
be silently rewritten to a literal value. Any future removal requires an explicit migration policy.

**Escaping Rules:**
- To represent a literal `${` in configuration, use `$$` as an escape prefix: `$$${ENV_NAME}` produces the literal string `${ENV_NAME}`
- The `$$` escape is only recognized at the start of a `${...}` pattern

**Unsupported Provider Behavior:**
- If a provider does not support environment variable expansion, the reference is passed through as-is
- No automatic fallback to literal values

### SecretRef vs Opaque Sensitive Literal Distinction

**SecretRef:** A string matching a supported reference syntax where the identifier is valid. The
reference may be preserved in configuration and lock data, but its identifier is not automatically
safe to expose in diagnostics or logs.

**Opaque Sensitive Literal:** Any string that does not match the SecretRef pattern but appears in a sensitive context (env values, headers, command args for sensitive flags). These must be redacted.

**Classification Rules:**
- Never classify an arbitrary string as safe without evidence
- Sensitive keys are identified by pattern matching against known sensitive key names (see `is_sensitive_mcp_key` in `src/plugins.rs`)
- All other values in sensitive contexts are treated as opaque and redacted

### Redaction Matrix

| Channel or Artifact | SecretRef | Opaque Sensitive Literal |
|---------------------|-----------|--------------------------|
| Configuration input | Preserve as authored; never resolve while parsing | Continue accepting for compatibility; treat as sensitive |
| stdout (human/JSON) | Emit classification only in sensitive fields; omit the reference identifier | `<redacted>` |
| stderr, errors, tracing logs | Do not emit the identifier or resolved value from sensitive fields | `<redacted>` |
| Lockfiles | A reference may be stored; a resolved value must never be stored | Never include the literal |
| Hashing | Hash the reference representation only when required; never resolve it first | Never hash the literal |
| Dry-run previews | Apply the same redaction rules as stdout | `<redacted>` |

URL userinfo and sensitive query values, and command arguments associated with sensitive flags, are
redacted independently of whether a reference is present. Inspection may retain a classification,
but must not reveal environment-variable or header values or their reference identifiers.

### Legacy Plaintext Value Handling

**Backward-Compatible Parse:**
- Existing configurations with plaintext secrets continue to work
- These values are treated as opaque sensitive literals

**Privacy-Safe Diagnostics:**
- When detecting plaintext secrets in sensitive contexts, emit a warning diagnostic
- Never include the actual secret value in the diagnostic message

**Explicit Remediation:**
- Provide clear migration guidance: replace `sk-abc123` with `${MY_API_KEY}`
- No automatic rewriting of existing configurations

### Profile Merge Constraints

**Security Rule:** A lower-trust profile cannot weaken secret-handling or MCP approval restrictions.

**Merge Semantics:**
- Secret references from base config are preserved
- A profile cannot replace a base reference with a plaintext literal
- Replacing a base reference with a different reference is rejected unless a future explicit policy
  defines and validates that operation; until then, preserve the original reference
- MCP approval restrictions from base config cannot be relaxed by profiles

### Resolution Boundary

Configuration parsing, inspection, validation, audit, import, and lock generation are reference-only
and MUST NOT resolve environment variables or call secret managers. Resolution, if needed by a
runtime operation, belongs at an explicit runtime boundary; the resolved value must not be
serializable, included in `Debug` output, or written to logs or diagnostics. This ADR does not add
runtime secret injection or provider-specific expansion behavior.

### Threat Examples

1. **Credentials in headers:** `Authorization: Bearer sk-abc123` → redacted
2. **URL query strings:** `https://api.example.com?token=sk-abc123` → `https://api.example.com?token=<redacted>`
3. **Command arguments:** `--api-key sk-abc123` → `--api-key=<redacted>`
4. **Malformed references:** `${INVALID-NAME}` → treated as opaque literal, redacted
5. **Environment references in URLs:** `https://${API_HOST}/path` → preserved as reference

### Test Fixture Plan

**Secret Canaries:**
- Use distinct, non-functional test values: `TEST_SECRET_CANARY_12345`
- Verify these values never appear in:
  - stdout output
  - stderr output
  - JSON output
  - Log files
  - Lockfile data
  - Error messages

**Test Scenarios:**
1. Explicit MCP with `${ENV}` reference → reference preserved
2. Explicit MCP with plaintext secret → redacted in output
3. Legacy `$ENV` reference → parsed compatibly, never resolved during read-only operations
4. Plugin MCP with sensitive headers → values and reference identifiers omitted from inspection
5. Inspect, import, error, and log output → canary values never emitted
6. Profile overlay replacing a base reference with a literal or different reference → rejected
7. Lock generation with secrets → references only, never resolved values
8. Escaped and malformed reference forms → preserved or redacted according to the parser contract

### Existing Implementation Evidence

These tests support maintainer review; they do not replace the required security review:

| Area | Existing evidence |
|------|-------------------|
| Inspection output stability and redaction | `tests/contracts/test_inspect_output.rs::inspect_json_is_stable_read_only_and_secret_safe` |
| Import serialization and `Debug` redaction | `src/import.rs::test_import_outputs_redact_mcp_secrets_and_references` |
| Profile replacement and preservation rules | `src/profile.rs::test_profile_cannot_replace_base_secret_reference`, `test_profile_cannot_replace_base_reference_with_another_reference`, and `test_profile_preserves_omitted_base_secret_reference` |
| Tracing a resolved value | `src/logging.rs::tracing_output_redacts_resolved_secret_canary` |
| Lock hashing and persisted data | `src/lock.rs::test_lock_hashes_secret_references_but_not_literal_values` |
| Escaped literal references in generated MCP config | `src/mcp.rs::generated_mcp_config_unescapes_literal_secret_reference_syntax` |

### Network/Secret Manager Calls

**Read-Only Flows:**
- No network calls during inspection, validation, or audit
- No secret manager API calls during read-only operations
- Environment variable resolution happens at runtime, not during configuration processing

## Consequences

Profile enforcement, MCP-generation escape handling, and a non-serializable resolution type with
redacted `Debug` output are implemented and covered by focused tests. Import, tracing, and lock
canaries cover their output and hashing behavior; formal security review and the listed issue
follow-ups remain before #702 can be closed.

### Positive
- Secrets never leak through any output channel
- Deterministic output for testing and CI
- Clear migration path from plaintext secrets
- Profile merges cannot weaken security

### Negative
- Users must manage environment variables externally
- No built-in secret storage or rotation
- Legacy configs require manual migration

### Neutral
- `ResolvedSecret` redacts its `Debug` representation; `src/logging.rs::tracing_output_redacts_resolved_secret_canary`
  verifies that tracing this type does not emit the resolved value or reference identifier. This
  does not sanitize arbitrary strings, so callers must not log raw secret values.
- The `is_sensitive_mcp_key` function in `src/plugins.rs` provides the key classification

## Ratification and Follow-ups

**Ratification:** approved by the maintainer on 2026-12-14. The accepted decision covers the
reference syntax and escaping rules, channel-specific redaction matrix, profile merge restrictions,
and reference-only boundary for configuration processing. No read-only or serialization path may
resolve a reference; an explicitly resolved value must remain non-serializable and redacted in
`Debug` output.

Before closing #702, maintainers should:

- [x] Review and ratify the policy, including compatibility for legacy `$ENV_NAME` references.
- [ ] Complete the formal security review required by #702, checking the listed output channels and
  threat examples against the implementation.
- [ ] Link or confirm the cross-issue decisions from #688, #689, #690, and #691 before treating the
  shared interfaces as frozen.
- [ ] Confirm the cited implementation/tests cover import, profile overrides, tracing, locks,
  escaped literals, and reference-only processing; keep secret-manager integration out of scope.

## References

- `src/inspect.rs` - Redaction functions (`redact_args`, `redact_url`, `classify_values`)
- `src/plugins.rs` - Key classification (`is_sensitive_mcp_key`, `is_environment_reference`)
- `src/config.rs` - MCP server configuration types
- ADR-001 - ResolvedConfiguration contract
