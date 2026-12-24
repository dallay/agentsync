---
title: "ADR-002: Secret Reference, Redaction, and Reproducibility Contract"
description: "Defines the contract for secret references, redaction, and reproducibility in AgentSync."
---

# ADR-002: Secret Reference, Redaction, and Reproducibility Contract

**Status:** Accepted — maintainer ratification received 2026-12-14; independent security sign-off pending.<br />
**Date:** 2026-11-23  
**Issue:** #702  
**Epic:** #686  
**Unblocks:** #688, #689, #690, #691, #694, #696, #699

## Context

AgentSync handles MCP server configurations that may contain secrets (API keys, tokens, credentials).
The accepted policy is to keep resolved secret values out of diagnostics, logs, and persisted
artifacts, and to treat legacy plaintext values as sensitive. This policy does not mean generated
agent configuration is redacted: at the `main` base reviewed for PR #805 (`c7474fc`), MCP
environment literals can be copied into generated configuration. The same revision also hashes
source configuration bytes and MCP command arguments into lock entries. Do not treat generated
configuration or lock hashes as secret-free.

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

| Channel or Artifact | Accepted policy | Observed behavior at base `c7474fc` |
|---------------------|-----------------|------------------------------------|
| Configuration input | Preserve as authored; never resolve while parsing. | Legacy plaintext values remain accepted. |
| Generated MCP configuration | Do not serialize resolved values; references remain references. | MCP environment values are copied as configured, including plaintext literals; generated files may contain secrets. |
| stdout (human/JSON) | Emit classifications for sensitive fields without exposing secret values or reference identifiers. | Environment/header values are classified, but their map keys remain visible and may reveal identifiers. Encoded sensitive URL query keys may evade redaction. |
| stderr, errors, tracing logs | Do not emit identifiers or resolved values from sensitive fields. | Import results can serialize raw MCP values; `SecretResolution` contains a value and derives `Debug` and `Serialize`. These protections are not implemented at the PR base. |
| Lockfiles | Configuration/MCP hashes retain URL scheme, authority, and reference identity in the authority/query, while omitting paths, fragments, credentials, and sensitive query values; path-only URL changes do not produce drift. Stable symlinks are excluded. **Content-integrity exception:** plugin trees and all regular files under `.agents/skills`, including locally authored skills, may have deterministic SHA-256 fingerprints. These are not redaction and may enable offline confirmation of guessed content; no secrets may be stored in those files. | Environment-lock URL fingerprints use a separate normalized representation; content fingerprints are deterministic SHA-256. |
| Hashing | Never resolve secrets. Hash reference representations for sensitive configuration fields. Plugin and all regular `.agents/skills` content hashes are an explicit integrity exception, not a secrecy control. | Plugin trees and all regular skill files are hashed byte-for-byte; the digest does not make those inputs secret-free. |
| Dry-run previews | Apply diagnostic redaction rules; treat generated configuration previews as sensitive. | Do not assume all generated or previewed MCP values are redacted. |

At the reviewed PR base, inspection checked URL query keys without URL-decoding, so a key such as
`api%5Fkey` could allow its value through. The current implementation uses the shared redactor to
decode query keys before matching, recognizes bare `key` and signature parameters, redacts authority
credentials (including protocol-relative URLs), hides non-empty URL paths and fragments, and
redacts ambiguous semicolon-containing queries wholesale. MCP command arguments use the same
redaction implementation, including inline and protocol-relative URL arguments and attached
sensitive short-option values such as `-pVALUE`. Hash redaction also preserves the established
environment-reference behavior while redacting attached sensitive values and protocol-relative
URLs. The inspect contract test checks output canaries; dedicated unit and lock tests for these
argument forms are cited below. At the reviewed PR base, environment and header values were
represented by classifications, but their map keys remained visible; unclassified positional
arguments may also remain visible because inspection is not a general secret scanner. The current
implementation replaces environment and header keys with deterministic `entry_N` labels; current
evidence is recorded below.

URL handling is purpose-specific: human/diagnostic output redacts URL references and paths, while
lock hashing preserves only scheme, authority, and environment-reference identity in included URL
components. Paths, fragments, credentials, and sensitive query values are omitted; changing only a
path does not change the URL fingerprint. Symlinks and their targets are excluded from environment
lock traversal. Stable-link checks are not race-proof against concurrent local filesystem
replacement.

### Current Implementation Evidence

The following implementation and regression coverage were checked on 2026-12-16:

- `inspect` and native-config import classify environment/header values under deterministic
  `entry_N` labels, without emitting the original keys or values. Inspect's redaction contract was
  published in schema version 2; schema version 3 later adds profile provenance without changing
  that boundary. Import's JSON and `Debug` output use the same redaction boundary.
- `McpServerConfig::Debug` redacts command arguments and URLs and omits environment/header keys and
  values. Plaintext-secret warnings describe the affected configuration generically, without the
  key, reference identifier, or literal value.
- `SecretResolution` is not serializable and its `Debug` output omits the resolved value;
  `ResolvedSecret` has redacted `Debug` output and no serialization implementation.
- Profile merges preserve omitted references in command, URL, argument, and map fields and reject
  replacements; `src/profile.rs::tests::test_profile_preserves_and_rejects_references_in_all_mcp_fields`
  covers these branches. Config/profile lock hashing redacts opaque sensitive values, preserves
  reference representations, and skips environment/header values in MCP-specific hashes.
- MCP URL lock hashing preserves scheme, authority, non-sensitive query values, and reference identity
  while omitting paths, fragments, credentials, and sensitive query values.
  `src/secrets.rs::tests::test_redact_url_for_hash_preserves_identity_without_sensitive_values`
  and `src/lock.rs::tests::test_lock_hashes_redacted_mcp_url_identity` cover canary invariance,
  path invariance, and drift on host/reference changes. Existing locks may need regeneration once
  after this normalization change; the lock JSON schema is unchanged. The unkeyed digest can permit
  offline guesses of low-entropy non-sensitive query values; only the digest is persisted, not the
  normalized URL. Do not put secret values in URL queries, even under unclassified parameter names.
- The maintainer explicitly accepted SHA-256 fingerprints for every regular file under
  `.agents/skills`, including locally authored skills, in addition to plugin source trees. These
  hashes can enable offline guesses of low-entropy content; users must not store secrets in plugin
  files or any skill file. Symlinks are excluded, so linked content is not covered by drift checks.
  `src/lock.rs::tests::test_lock_hashes_large_and_lock_named_skill_files` confirms that files larger
  than 10 MiB and names ending in `.lock` are fingerprinted and drift-checked; file contents are
  streamed to avoid unbounded memory use. Metadata/read checks are path-based and not race-proof
  against concurrent local replacement.
- Plugin source and content fingerprints are calculated while streaming files in 64 KiB chunks;
  plugin trees larger than 500 MiB are rejected. Static audit captures no more than 10 MiB and 1,000
  files total across selected plugin snapshots; skipped content is represented in scan coverage and
  errors. `src/plugins.rs::tests::plugin_tree_hash_streams_large_files_and_captures_audit_within_bounds`
  and `plugin_audit_capture_budget_is_shared_across_snapshots` cover streaming and global bounds.
- Attached sensitive short-option values are covered by
  `src/secrets.rs::tests::test_redact_args_attached_sensitive_short_value` and
  `test_redact_args_for_hash_attached_sensitive_short_value`. Protocol-relative URL redaction and
  invariance of lock hashes across changed canaries are covered by
  `test_redact_args_for_hash_protocol_relative_url` and
  `src/lock.rs::tests::test_lock_hashes_attached_short_options_and_protocol_relative_urls_safely`.
- `logging::redact_url` delegates URLs containing environment references to the shared redactor;
  authority, path, and query identifiers are not emitted in skill-source logs. Regression coverage
  is in `src/logging.rs::tests::redact_url_hides_environment_references_in_authority`.
- Sensitive URL query detection treats both `&` and `;` as delimiters. Audit and plugin-add tests
  cover semicolon-delimited credentials, short/long command-argument forms, generic findings, and
  the plugin-snapshot aggregation filter without serializing canary values.
- Environment-lock traversal rejects symlink components and skips symlink entries for config,
  skills, plugins, and profiles. Tests cover a symlinked config, skills files/directories, plugin and
  profile roots, and a symlinked `.agents` root. Symlinked content is excluded from drift detection;
  path-based metadata/read operations are not race-proof against concurrent local filesystem
  replacement, which is outside the static-link guarantee.
- Plugin status serializes redacted command/argument/URL values and classifies environment/header
  maps without exposing their keys or contents; `tests/plugins_cli.rs` covers human and JSON output.
  Plugin MCP declarations reject detected literal secrets in commands, sensitive arguments, URL
  credentials/query parameters, and sensitive environment/header entries before a plugin lock is
  written. Generic errors and the rejection boundary have regression coverage in `src/plugins.rs`
  and `tests/plugins_cli.rs`.
- MCP generation does not resolve environment references, but it can copy authored plaintext
  configuration values to provider files. Those generated files must still be treated as sensitive;
  this change does not add secret-manager integration or alter provider configuration semantics.
- Canary coverage includes inspect JSON/stdout/stderr, import JSON and `Debug`, generic plaintext
  warnings, redacted `McpServerConfig::Debug`, configuration/MCP lock hashing, profile replacement
  errors, logging, audit output, and plugin snapshot aggregation. Implementation and regression
  evidence were gathered on 2026-12-16, but no independent reviewer, review record, or reviewed
  commit is recorded; independent sign-off remains pending. The maintainer explicitly accepted
  deterministic SHA-256 content fingerprints for plugin trees and all regular files under `.agents/skills`, including locally
  authored skills. These hashes are integrity metadata, not redaction, and may support offline
  guesses; users must not store secrets in plugin or skill files. The reviewed implementation also
  uses a redacted URL identity in environment locks and streams plugin hashing with globally bounded
  audit capture. The broader #691 lock issue remains open beyond these ADR-002 policy decisions.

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

**Implementation status at the PR base:** Profile merging replaces MCP server definitions without
enforcing these reference-preservation rules. A profile can therefore replace a base reference with
a literal or another reference; the accepted rule is not yet implemented there.

### Resolution Boundary

Configuration parsing, inspection, validation, audit, import, and lock generation are reference-only
and MUST NOT resolve environment variables or call secret managers. Resolution, if needed by a
runtime operation, belongs at an explicit runtime boundary; the resolved value must not be
serializable, included in `Debug` output, or written to logs or diagnostics. This ADR does not add
runtime secret injection or provider-specific expansion behavior.

At the PR base, `SecretResolution` stores `value: Option<String>` and derives `Debug` and
`Serialize`; it does not provide the non-serializable, redacted resolved-value wrapper required by
this policy. That protection and its regression coverage remain pending.

### Threat Examples

1. **Credentials in headers:** `Authorization: Bearer sk-abc123` → redacted
2. **URL query strings:** `https://api.example.com?token=sk-abc123` → `https://api.example.com?token=<redacted>`
3. **Command arguments:** `--api-key sk-abc123` → `--api-key=<redacted>`
4. **Malformed references:** `${INVALID-NAME}` → treated as opaque literal, redacted
5. **Environment references in URLs:** `https://${API_HOST}/path` → preserved in authored configuration; the identifier is redacted in diagnostics and logs.

### Required Test Coverage and Review Evidence

The following are acceptance criteria for coverage and review. The evidence above covers the listed
cases for the current implementation where tests exist; this evidence does not establish an
independent review. Sign-off remains pending until a reviewer, review record, and reviewed commit
are documented.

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
2. Legacy `$ENV` reference → parsed compatibly, never resolved during read-only operations
3. Explicit MCP with plaintext secret → redacted in output
4. Plugin MCP with sensitive headers → values and reference identifiers omitted from inspection
5. Inspect, import, error, and log output → canary values never emitted
6. Profile overlay replacing a base reference with a literal or different reference → rejected
7. Configuration/MCP lock generation with sensitive values → safe URL identity and reference representations only; opaque sensitive values are redacted/omitted, never resolved. **Content-hash exception:** plugin trees and all regular files under `.agents/skills`, including locally authored skills, may influence deterministic SHA-256 integrity fingerprints; do not store secrets in any of those files and do not treat the fingerprints as redaction.
8. Escaped and malformed reference forms → preserved or redacted according to the parser contract

### Implementation Gaps at the PR Base (Historical)

No test names are claimed as evidence here. At `main` base `c7474fc`, generated MCP configuration
can retain plaintext environment values; lock hashes include source bytes and MCP command/argument
values; encoded sensitive query keys and environment-map identifiers can remain visible; profile
replacement is not restricted; import results can expose raw MCP values; and `SecretResolution` is
serializable and not redacted. These gaps require implementation and regression tests before the
corresponding protections can be considered verified.

### Network/Secret Manager Calls

**Read-Only Flows:**
- No network calls during inspection, validation, or audit
- No secret manager API calls during read-only operations
- Environment variable resolution happens at runtime, not during configuration processing

## Consequences

This ADR records the maintainer-ratified policy; independent security sign-off remains pending
because no verifiable review record or reviewed commit is available. The historical PR-base gaps
above are not all current: identifier redaction,
import/debug redaction, profile reference preservation, secret-safe configuration/MCP lock hashing,
and the non-serializable resolved-value wrapper are implemented and covered by tests. Plugin source
trees and all regular files under `.agents/skills` (including locally authored skills) have
deterministic SHA-256 integrity fingerprints and may enable offline guesses; users must not store
secrets in any of those files. Environment-lock URL fingerprints preserve scheme, authority,
non-sensitive query values, and reference identity while omitting paths, fragments, credentials, and
sensitive query values, so path-only changes do not produce drift. Symlinked content is excluded, and
the path-based checks are not race-proof against concurrent local replacement. Generated MCP files
can still contain authored plaintext values and must be treated as sensitive; read-only flows do not
resolve references. The residual risks are documented and maintainer-accepted; independent security
sign-off remains pending.

### Positive
- Provides consistent rules intended to prevent secrets leaking through output channels
- Deterministic output for testing and CI
- Clear migration path from plaintext secrets
- Makes profile restrictions explicit and testable

### Negative
- Users must manage environment variables externally
- No built-in secret storage or rotation
- Legacy configs require manual migration

### Neutral
- `SecretResolution` now has redacted `Debug` and no `Serialize` implementation; its resolved value
  is held by a non-serializable `ResolvedSecret` with redacted `Debug`.
- The `is_sensitive_mcp_key` function in `src/plugins.rs` provides the key classification

## Ratification and Follow-ups

**Ratification:** policy approved by the maintainer on 2026-12-14; independent security sign-off is
pending. No reviewer identity, review record, or reviewed commit has been recorded. The accepted
residual risks are documented above, but must be verified by an independent review before the
security prerequisite of #702 is complete.

Before closing #702, maintainers should:

- [x] Review and ratify the policy, including compatibility for legacy `$ENV_NAME` references.
- [ ] Complete the formal security review required by #702, checking the listed output channels and
  threat examples against the implementation; record the reviewer, date, and reviewed commit before
  marking independent sign-off complete.
- [x] Confirm the shared-interface decision: #688 and #689 are closed; #690 and #691 remain open.
  The URL identity and content-hash policies that blocked ADR-002 are resolved; the broader #691
  environment-lock scope remains open.
- [x] Implement and add regression coverage for lock hashing, encoded URL keys, visible identifiers,
  import output, profile overrides, and resolved-value serialization/`Debug`; keep secret-manager
  integration out of scope.
- [x] Confirm the generated-configuration treatment of authored plaintext values is explicit in the
  English and Spanish MCP guides; generated provider files may contain such values and must be
  treated as sensitive.

## References

- `src/secrets.rs` - Redaction and classification helpers (`redact_args`, `redact_url`, `classify_values`)
- `src/plugins.rs` - Key classification (`is_sensitive_mcp_key`, `is_environment_reference`)
- `src/config.rs` - MCP server configuration types
- ADR-001 - ResolvedConfiguration contract
