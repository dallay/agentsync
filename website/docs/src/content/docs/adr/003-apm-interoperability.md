---
title: "ADR-003: Microsoft APM interoperability"
description: "Which OpenAPM declarations AgentSync can inspect, which need approval and how to verify the boundary."
---

**Status** Proposed for review in [#728](https://github.com/dallay/agentsync/issues/728).
Delivery belongs to [#859](https://github.com/dallay/agentsync/issues/859).

## Decision

Start with read-only reports for teams migrating from Microsoft Agent Package Manager.
Keep `agentsync.toml` authoritative. Let APM manage existing installations until a
maintainer explicitly transfers responsibility. Never let both tools update the
same destination. Teams that need transitive installation today can keep using
APM and inspect separate AgentSync-managed paths.

Limit offline `agentsync apm export` to canonical targets from the base configuration.
Use the same target mapping in both directions. Report omitted subtrees without
exposing private values. Require a reviewed preview fingerprint before creating
a new manifest. Never transfer approvals or replace an existing APM manifest.

Keep `agentsync apm inspect` and `agentsync apm inspect --lock` strictly offline.
Allow network access only in the separate, explicit
`agentsync apm marketplace search <query> --source <github-url> --ref <revision>`
command. It accepts HTTPS GitHub repositories, resolves the requested ref to a full
commit, reads one supported `marketplace.json` location and previews matching
components from a temporary archive. It never installs packages, approves MCP
servers, executes scripts, or writes project configuration or locks. A declared
publisher comes only from the catalog; do not infer one from repository ownership.

The comparison pins AgentSync [v1.57.0](https://github.com/dallay/agentsync/tree/dc2ba18919159ff33ad392fe4c6963687f1ebab0)
and Microsoft APM [v1.0.2](https://github.com/microsoft/apm/tree/c4c9fcdd194174e9fa0079ce7183516e1d837d62).
The following mapping is a design for future readers. No APM files are loaded by
AgentSync v1.57.0.

## Capability and loss matrix

| APM input | Existing AgentSync capability | Proposed interpretation |
| --- | --- | --- |
| Explicit target IDs | [Adapter reports](https://github.com/dallay/agentsync/pull/843) | Equivalent ID for a known assistant. Report unsupported IDs individually. Dynamic target detection and `all` are lossy. |
| Instructions, prompts, commands and agent definitions | [Native generation](https://github.com/dallay/agentsync/pull/845) and managed links | Lossy. Scoping and compilation depend on the target. Preserve the original source. |
| Git dependencies, selected skills and marketplace plugins | [Inventory](https://github.com/dallay/agentsync/issues/687), [skill validation](https://github.com/dallay/agentsync/issues/695) and plugin pins | Lossy. A branch is mutable. A skill subset is not a complete package. Marketplace preview requires an explicit source and ref; it does not install. |
| MCP declarations | [Import](https://github.com/dallay/agentsync/pull/853) and [registry search](https://github.com/dallay/agentsync/pull/858) | Approval required. Keep references opaque under ADR-002. Never resolve credentials or contact a server. |
| Development dependencies and target restrictions | [Profiles](https://github.com/dallay/agentsync/pull/831) | Lossy. Do not select a profile implicitly. |
| Transitive graph, package hashes and deployed file receipts | [Environment lock](https://github.com/dallay/agentsync/pull/840) and plugin lock | Unsupported as native pins. Preserve evidence separately. A receipt grants no permission to overwrite or revert. |
| Policies and provenance | [Policy packs](https://github.com/dallay/agentsync/pull/841), [audit](https://github.com/dallay/agentsync/issues/688) and ADR-001 | Lossy. Imported rules cannot weaken local policy. CI integration is tracked in #697. |
| Hooks, scripts and unknown extensions | Static inspection only | Unsupported. Never evaluate commands or emit arbitrary values. |

The [target matrix](https://github.com/microsoft/apm/blob/c4c9fcdd194174e9fa0079ce7183516e1d837d62/docs/src/content/docs/reference/targets-matrix.md)
lists skills and MCP for Claude, Codex and OpenCode, but only Claude and Codex
among those three have hooks. Codex lacks the commands column supported by the
other two. Codex and OpenCode can share `.agents/skills`, which can overlap an
AgentSync source directory. Report overlaps before any future import.
Treat the [target catalog](https://github.com/microsoft/apm/blob/c4c9fcdd194174e9fa0079ce7183516e1d837d62/src/apm_cli/core/target_catalog.py)
as implementation detail. A stable third-party compiler extension API remains unverified.

## Alternatives

| Option | Cost and maintenance | Trust boundary and decision |
| --- | --- | --- |
| Coexist only | Low | Separate paths work today. Manual migration remains. |
| Offline readers | Medium, pinned schema fixtures | Keep the manifest and lock readers offline. The separate explicit marketplace preview has no write authority. |
| Import and export | High, bidirectional version matrix | Allow reviewed target-only export. Defer dependency conversion and import. |
| Delegate to APM | High, subprocess and installer lifecycle | Defer. The [Python project](https://github.com/microsoft/apm/blob/c4c9fcdd194174e9fa0079ce7183516e1d837d62/pyproject.toml) requires Python 3.11 or later. Keep the Rust CLI independent. |
| Upstream collaboration | Variable | Report confirmed schema gaps with minimal fixtures. No release dependency. |

## Offline acceptance example

These synthetic inputs exercise the
[manifest schema](https://github.com/microsoft/apm/blob/c4c9fcdd194174e9fa0079ce7183516e1d837d62/docs/public/specs/schemas/manifest-1.0.0-rc.1.schema.json)
and [proposed lock schema](https://github.com/microsoft/apm/blob/c4c9fcdd194174e9fa0079ce7183516e1d837d62/docs/public/specs/schemas/lockfile-v0.1.68.schema.json).
They demonstrate schema shape only. The revision is fictitious and the lock
intentionally lacks MCP evidence.

```yaml
name: review-demo
version: "1.0.0"
targets: [claude, codex]
dependencies:
  apm:
    - git: example/tools
      ref: main
      skills: [review]
  mcp:
    - name: io.example/review
      transport: http
```

```yaml
lockfile_version: "1"
dependencies:
  - repo_url: example/tools
    resolved_ref: main
    resolved_commit: "1111111111111111111111111111111111111111"
    depth: 1
```

Expect two recognized IDs, a lossy package selection, an unapproved MCP
declaration and incomplete evidence. Never claim a verified installation.
The [lock reference](https://github.com/microsoft/apm/blob/c4c9fcdd194174e9fa0079ce7183516e1d837d62/docs/src/content/docs/reference/lockfile-spec.md)
describes candidate version 3 for replacements. The pinned schema admits only
strings 1, 2 and 4. Refuse other versions until reviewed. Version 4 changes
the content hash input, so comparing digest strings alone cannot verify a tree.

For #862 and #861, repeat inspection with networking disabled and compare JSON
and directory contents byte for byte. Reject duplicate keys, escaping paths and
oversized inputs. Add a shared transitive dependency, an unsupported hook and
a secret canary. Require deterministic diagnostics with no child process,
secret disclosure, approval, lock rewrite or ownership change. Test actual
APM-generated samples before claiming runtime interoperability.
