//! Explicit generation of versioned native agent definitions.

use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

use crate::{
    adapters::{AdapterDisposition, AdapterReport, adapter_reports_for_provider},
    config::{AgentDefinition, AgentDefinitions, AgentPermissionPolicy, AgentRole},
};

const GENERATION_SCHEMA_VERSION: u32 = 1;

/// A report for a read-only adapter preview.
#[derive(Debug, Clone, Serialize)]
pub struct AdapterGenerationPlan {
    /// Schema version for the generation report.
    pub schema_version: u32,
    /// Provider selected by the user.
    pub provider: String,
    /// One preview for each canonical definition.
    pub entries: Vec<AdapterGenerationEntry>,
}

/// Preview state for one native agent file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AdapterGenerationStatus {
    /// Output can be generated without field-level review.
    Ready,
    /// At least one field needs explicit human approval.
    RequiresHumanReview,
    /// One or more configured fields cannot be represented safely.
    Incompatible,
    /// No versioned provider schema is available.
    Unknown,
    /// A schema exists, but this release has no generator for the provider.
    Unsupported,
    /// The destination is unsafe or is not owned by AgentSync.
    Conflict,
}

impl AdapterGenerationStatus {
    /// Return the stable JSON status value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::RequiresHumanReview => "requires-human-review",
            Self::Incompatible => "incompatible",
            Self::Unknown => "unknown",
            Self::Unsupported => "unsupported",
            Self::Conflict => "conflict",
        }
    }
}

/// Preview of one generated native agent definition.
#[derive(Debug, Clone, Serialize)]
pub struct AdapterGenerationEntry {
    /// Stable identifier from `agent_definitions`.
    pub definition_id: String,
    /// Project-relative target path, if this provider has a generator.
    pub destination: Option<String>,
    /// Whether this entry can be generated and which approval is required.
    pub status: AdapterGenerationStatus,
    /// Field-level compatibility evidence used to create the preview.
    pub report: AdapterReport,
    /// Exact candidate file content; absent when generation is unsafe or unsupported.
    pub content: Option<String>,
    /// Filesystem ownership and idempotence state observed during preview.
    pub destination_state: Option<DestinationState>,
    /// Why the destination cannot be written, when applicable.
    pub reason: Option<String>,
}

/// Whether a generated output path is absent, current, managed, or blocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DestinationState {
    /// No file exists at the generated path.
    Missing,
    /// The file already has the exact generated content.
    AlreadyCurrent,
    /// The file has an AgentSync ownership marker and can be updated.
    Managed,
    /// The path is unsafe or contains an unmanaged file.
    Conflict,
}

/// Summary of files created or left unchanged by explicit generation.
#[derive(Debug, Clone, Serialize)]
pub struct AdapterGenerationResult {
    /// Schema version for the generation result.
    pub schema_version: u32,
    /// Target provider.
    pub provider: String,
    /// Project-relative files written by this invocation.
    pub generated: Vec<String>,
    /// Project-relative files already containing the expected content.
    pub unchanged: Vec<String>,
    /// Field-level compatibility evidence; output contents are not repeated here.
    pub reports: Vec<AdapterReport>,
}

/// Build a deterministic preview without creating directories or writing files.
pub fn preview_adapter_generation(
    definitions: &AgentDefinitions,
    provider: &str,
    project_root: &Path,
) -> Result<AdapterGenerationPlan> {
    let reports = adapter_reports_for_provider(definitions, provider, project_root);
    let provider = reports
        .first()
        .map(|report| report.provider.clone())
        .unwrap_or_else(|| provider.to_ascii_lowercase());
    let mut entries = Vec::with_capacity(reports.len());

    for report in reports {
        let Some(definition) = definitions.definitions.get(&report.definition_id) else {
            anyhow::bail!("Missing canonical definition '{}'.", report.definition_id);
        };
        let safe_id = safe_definition_id(&report.definition_id);
        let (destination, content, mut status) = if !safe_id {
            (None, None, AdapterGenerationStatus::Incompatible)
        } else {
            match report.provider.as_str() {
                "opencode" => {
                    let destination = format!(".opencode/agents/{}.md", report.definition_id);
                    match report.disposition {
                        AdapterDisposition::Incompatible => (
                            Some(destination),
                            None,
                            AdapterGenerationStatus::Incompatible,
                        ),
                        AdapterDisposition::Unknown => {
                            (Some(destination), None, AdapterGenerationStatus::Unknown)
                        }
                        AdapterDisposition::Compatible | AdapterDisposition::ReviewRequired => {
                            let content =
                                render_opencode(definition, &report.definition_id, project_root)?;
                            let status = if report.disposition == AdapterDisposition::ReviewRequired
                            {
                                AdapterGenerationStatus::RequiresHumanReview
                            } else {
                                AdapterGenerationStatus::Ready
                            };
                            (Some(destination), Some(content), status)
                        }
                    }
                }
                "codex" => {
                    let destination = format!(".codex/agents/{}.toml", report.definition_id);
                    match report.disposition {
                        AdapterDisposition::Incompatible => (
                            Some(destination),
                            None,
                            AdapterGenerationStatus::Incompatible,
                        ),
                        AdapterDisposition::Unknown => {
                            (Some(destination), None, AdapterGenerationStatus::Unknown)
                        }
                        AdapterDisposition::Compatible | AdapterDisposition::ReviewRequired => {
                            let content =
                                render_codex(definition, &report.definition_id, project_root)?;
                            let status = if report.disposition == AdapterDisposition::ReviewRequired
                            {
                                AdapterGenerationStatus::RequiresHumanReview
                            } else {
                                AdapterGenerationStatus::Ready
                            };
                            (Some(destination), Some(content), status)
                        }
                    }
                }
                _ => {
                    let status = if report.disposition == AdapterDisposition::Unknown {
                        AdapterGenerationStatus::Unknown
                    } else {
                        AdapterGenerationStatus::Unsupported
                    };
                    (None, None, status)
                }
            }
        };

        let mut destination_state = None;
        let mut reason = (!safe_id)
            .then(|| "Agent definition ID is not a portable native filename.".to_string());
        if let (Some(destination), Some(content)) = (&destination, &content) {
            let (state, conflict_reason) =
                inspect_destination(project_root, destination, content, &report.definition_id)?;
            destination_state = Some(state);
            if state == DestinationState::Conflict {
                status = AdapterGenerationStatus::Conflict;
                reason = conflict_reason;
            }
        }

        entries.push(AdapterGenerationEntry {
            definition_id: report.definition_id.clone(),
            destination,
            status,
            report,
            content,
            destination_state,
            reason,
        });
    }

    mark_case_insensitive_collisions(&mut entries);

    Ok(AdapterGenerationPlan {
        schema_version: GENERATION_SCHEMA_VERSION,
        provider,
        entries,
    })
}

/// Write all validated native output files after checking every field and destination.
pub fn generate_adapter_files(
    definitions: &AgentDefinitions,
    provider: &str,
    project_root: &Path,
    accept_review: bool,
) -> Result<AdapterGenerationResult> {
    let plan = preview_adapter_generation(definitions, provider, project_root)?;
    ensure!(
        !plan.entries.is_empty(),
        "No canonical agent definitions are configured."
    );

    for entry in &plan.entries {
        match entry.status {
            AdapterGenerationStatus::Ready => {}
            AdapterGenerationStatus::RequiresHumanReview if accept_review => {}
            AdapterGenerationStatus::RequiresHumanReview => anyhow::bail!(
                "Definition '{}' has fields requiring human review; rerun with --accept-review after reviewing the preview.",
                entry.definition_id
            ),
            AdapterGenerationStatus::Conflict => anyhow::bail!(
                "Cannot write '{}': {}",
                entry
                    .destination
                    .as_deref()
                    .unwrap_or("unknown destination"),
                entry.reason.as_deref().unwrap_or("destination conflict")
            ),
            AdapterGenerationStatus::Incompatible => anyhow::bail!(
                "Definition '{}' has incompatible fields; no files were written.",
                entry.definition_id
            ),
            AdapterGenerationStatus::Unknown => anyhow::bail!(
                "Provider '{}' has no verified schema; no files were written.",
                plan.provider
            ),
            AdapterGenerationStatus::Unsupported => anyhow::bail!(
                "Provider '{}' has no native generator; no files were written.",
                plan.provider
            ),
        }
        ensure!(
            entry.destination_state != Some(DestinationState::Conflict),
            "Destination conflict; no files were written."
        );
    }

    let root = project_root
        .canonicalize()
        .with_context(|| format!("failed to resolve project root {}", project_root.display()))?;
    let mut unchanged = Vec::new();
    let mut staged = Vec::new();

    for entry in &plan.entries {
        let destination = entry
            .destination
            .as_deref()
            .context("validated adapter entry is missing its destination")?;
        let content = entry
            .content
            .as_deref()
            .context("validated adapter entry is missing generated content")?;
        let parent = ensure_output_parent(&root, destination)?;
        let file_name = Path::new(destination)
            .file_name()
            .context("adapter destination is missing its filename")?;
        let target = parent.join(file_name);
        let (state, reason) =
            inspect_destination(&root, destination, content, &entry.definition_id)?;
        ensure!(
            state != DestinationState::Conflict,
            "Cannot write '{}': {}",
            destination,
            reason
                .as_deref()
                .unwrap_or("destination changed after preview")
        );
        if state == DestinationState::AlreadyCurrent {
            unchanged.push(destination.to_string());
            continue;
        }

        let mut temporary = NamedTempFile::new_in(&parent)
            .with_context(|| format!("failed to stage adapter output for '{destination}'"))?;
        temporary.write_all(content.as_bytes()).with_context(|| {
            format!("failed to write staged adapter output for '{destination}'")
        })?;
        temporary
            .as_file()
            .sync_all()
            .with_context(|| format!("failed to sync staged adapter output for '{destination}'"))?;
        staged.push((temporary, target, destination.to_string(), state));
    }

    let mut generated = Vec::new();
    for (temporary, target, destination, state) in staged {
        if state == DestinationState::Managed {
            temporary
                .persist(&target)
                .map_err(|error| error.error)
                .with_context(|| format!("failed to atomically update '{destination}'"))?;
        } else {
            temporary
                .persist_noclobber(&target)
                .map_err(|error| error.error)
                .with_context(|| format!("failed to atomically create '{destination}'"))?;
        }
        generated.push(destination);
    }

    Ok(AdapterGenerationResult {
        schema_version: plan.schema_version,
        provider: plan.provider,
        generated,
        unchanged,
        reports: plan.entries.into_iter().map(|entry| entry.report).collect(),
    })
}

fn inspect_destination(
    project_root: &Path,
    destination: &str,
    expected_content: &str,
    definition_id: &str,
) -> Result<(DestinationState, Option<String>)> {
    let root = project_root
        .canonicalize()
        .with_context(|| format!("failed to resolve project root {}", project_root.display()))?;
    let components = destination.split('/').collect::<Vec<_>>();
    ensure!(
        components.len() >= 2
            && components.iter().all(|component| {
                !component.is_empty()
                    && !matches!(*component, "." | "..")
                    && !component.contains(['\\', ':'])
            }),
        "Unsafe adapter destination path."
    );

    let mut parent = root.clone();
    for component in &components[..components.len() - 1] {
        parent.push(component);
        let metadata = match fs::symlink_metadata(&parent) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok((DestinationState::Missing, None));
            }
            Err(error) => {
                return Err(error).with_context(|| {
                    format!(
                        "failed to inspect adapter output directory {}",
                        parent.display()
                    )
                });
            }
        };
        if metadata.file_type().is_symlink() {
            return Ok((
                DestinationState::Conflict,
                Some(format!("directory {} is a symlink", parent.display())),
            ));
        }
        if !metadata.is_dir() {
            return Ok((
                DestinationState::Conflict,
                Some(format!("{} is not a directory", parent.display())),
            ));
        }
    }

    let target = parent.join(components[components.len() - 1]);
    let metadata = match fs::symlink_metadata(&target) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok((DestinationState::Missing, None));
        }
        Err(error) => {
            return Err(error)
                .with_context(|| format!("failed to inspect adapter output {}", target.display()));
        }
    };
    if metadata.file_type().is_symlink() {
        return Ok((
            DestinationState::Conflict,
            Some(format!("destination {} is a symlink", target.display())),
        ));
    }
    if !metadata.is_file() {
        return Ok((
            DestinationState::Conflict,
            Some(format!(
                "destination {} is not a regular file",
                target.display()
            )),
        ));
    }

    let current = fs::read_to_string(&target)
        .with_context(|| format!("failed to read adapter output {}", target.display()))?;
    if current == expected_content {
        return Ok((DestinationState::AlreadyCurrent, None));
    }
    let ownership_marker =
        format!("# Generated by AgentSync; definition: {definition_id}; schema: ");
    if current
        .lines()
        .any(|line| line.starts_with(&ownership_marker))
    {
        return Ok((DestinationState::Managed, None));
    }
    Ok((
        DestinationState::Conflict,
        Some(format!(
            "destination {} already exists and is not marked as AgentSync-managed",
            target.display()
        )),
    ))
}

fn ensure_output_parent(project_root: &Path, destination: &str) -> Result<PathBuf> {
    let root = project_root
        .canonicalize()
        .with_context(|| format!("failed to resolve project root {}", project_root.display()))?;
    let relative_parent = Path::new(destination)
        .parent()
        .context("adapter destination is missing its parent directory")?;
    let mut parent = root.clone();
    for component in relative_parent.components() {
        let std::path::Component::Normal(component) = component else {
            anyhow::bail!("Unsafe adapter destination path.");
        };
        parent.push(component);
        match fs::symlink_metadata(&parent) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                anyhow::bail!(
                    "Adapter output directory {} is a symlink.",
                    parent.display()
                );
            }
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => anyhow::bail!(
                "Adapter output path {} is not a directory.",
                parent.display()
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&parent).with_context(|| {
                    format!(
                        "failed to create adapter output directory {}",
                        parent.display()
                    )
                })?;
            }
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("failed to inspect {}", parent.display()));
            }
        }
    }
    let canonical_parent = parent
        .canonicalize()
        .with_context(|| format!("failed to resolve output directory {}", parent.display()))?;
    ensure!(
        canonical_parent.starts_with(&root),
        "Adapter output directory escapes the project root."
    );
    Ok(canonical_parent)
}

fn render_opencode(
    definition: &AgentDefinition,
    definition_id: &str,
    project_root: &Path,
) -> Result<String> {
    let instructions = normalize_line_endings(&read_instructions(
        project_root,
        &definition.instructions_source,
    )?);
    let mut content = String::from("---\n");
    content.push_str(&format!(
        "# Generated by AgentSync; definition: {definition_id}; schema: opencode-agent-frontmatter-v2; verified: 2026-12-28\n"
    ));
    content.push_str(&format!(
        "name: {}\n",
        serde_json::to_string(&definition.name)?
    ));
    content.push_str(&format!(
        "description: {}\n",
        serde_json::to_string(&definition.description)?
    ));
    content.push_str(&format!(
        "mode: {}\n",
        serde_json::to_string(role_name(definition.role))?
    ));
    if let Some(max_steps) = definition.metadata.max_steps {
        content.push_str(&format!("steps: {max_steps}\n"));
    }
    if let Some(hidden) = definition.metadata.hidden {
        content.push_str(&format!("hidden: {hidden}\n"));
    }
    if let Some(model) = opencode_model(definition)? {
        content.push_str(&format!("model: {}\n", serde_json::to_string(&model)?));
    }
    if let Some(rules) = opencode_permission_rules(definition.permission_policy) {
        content.push_str("permissions:\n");
        for rule in rules {
            content.push_str(&format!(
                "  - action: {}\n    resource: {}\n    effect: {}\n",
                serde_json::to_string(rule.action)?,
                serde_json::to_string(rule.resource)?,
                rule.effect
            ));
        }
    }
    content.push_str("---\n");
    content.push_str(&instructions);
    if !instructions.ends_with('\n') {
        content.push('\n');
    }
    Ok(content)
}

#[derive(Serialize)]
struct CodexAgentDocument<'a> {
    name: &'a str,
    description: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model_reasoning_effort: Option<&'a str>,
    developer_instructions: String,
}

fn render_codex(
    definition: &AgentDefinition,
    definition_id: &str,
    project_root: &Path,
) -> Result<String> {
    let instructions = normalize_line_endings(&read_instructions(
        project_root,
        &definition.instructions_source,
    )?);
    let document = CodexAgentDocument {
        name: &definition.name,
        description: &definition.description,
        model: definition.metadata.model.as_deref(),
        model_reasoning_effort: definition.metadata.reasoning_effort.as_deref(),
        developer_instructions: instructions,
    };
    Ok(format!(
        "# Generated by AgentSync; definition: {definition_id}; schema: codex-custom-agent-toml-2026-12-28; verified: 2026-12-28\n{}",
        toml::to_string(&document).context("failed to serialize Codex agent definition")?
    ))
}

struct OpenCodePermissionRule {
    action: &'static str,
    resource: &'static str,
    effect: &'static str,
}

fn opencode_permission_rules(policy: AgentPermissionPolicy) -> Option<Vec<OpenCodePermissionRule>> {
    if policy == AgentPermissionPolicy::Inherit {
        return None;
    }

    let mut rules = vec![
        OpenCodePermissionRule {
            action: "*",
            resource: "*",
            effect: "deny",
        },
        OpenCodePermissionRule {
            action: "external_directory",
            resource: "*",
            effect: "deny",
        },
    ];
    for action in ["read", "glob", "grep"] {
        rules.push(OpenCodePermissionRule {
            action,
            resource: "*",
            effect: "allow",
        });
    }
    if policy == AgentPermissionPolicy::WorkspaceWrite {
        rules.push(OpenCodePermissionRule {
            action: "edit",
            resource: "*",
            effect: "allow",
        });
    }
    Some(rules)
}

fn opencode_model(definition: &AgentDefinition) -> Result<Option<String>> {
    let Some(reasoning_effort) = definition.metadata.reasoning_effort.as_deref() else {
        return Ok(definition.metadata.model.clone());
    };
    let Some(model) = definition.metadata.model.as_deref() else {
        anyhow::bail!("OpenCode reasoning effort requires a model identifier.");
    };
    ensure!(
        !model.contains('#'),
        "OpenCode model already has a variant; cannot also apply reasoning_effort."
    );
    Ok(Some(format!("{model}#{reasoning_effort}")))
}

fn role_name(role: AgentRole) -> &'static str {
    match role {
        AgentRole::Primary => "primary",
        AgentRole::Subagent => "subagent",
        AgentRole::Either => "all",
    }
}

fn read_instructions(project_root: &Path, relative_path: &str) -> Result<String> {
    ensure!(
        !relative_path.is_empty()
            && !relative_path.starts_with(['/', '\\'])
            && !relative_path.contains(['\\', ':'])
            && relative_path.split('/').all(|component| {
                !component.is_empty()
                    && !matches!(component, "." | "..")
                    && !component.ends_with([' ', '.'])
                    && !component.chars().any(char::is_control)
            }),
        "Unsafe instruction source path."
    );

    let root = project_root
        .canonicalize()
        .with_context(|| format!("failed to resolve project root {}", project_root.display()))?;
    let mut path = root.clone();
    for component in relative_path.split('/') {
        path.push(component);
        let metadata = fs::symlink_metadata(&path)
            .with_context(|| format!("failed to inspect instruction source {}", path.display()))?;
        ensure!(
            !metadata.file_type().is_symlink(),
            "Instruction source must not traverse symlinks: {}",
            path.display()
        );
    }
    let canonical_path = path
        .canonicalize()
        .with_context(|| format!("failed to resolve instruction source {}", path.display()))?;
    ensure!(
        canonical_path.starts_with(&root) && canonical_path.is_file(),
        "Instruction source must be a regular file inside the project."
    );
    fs::read_to_string(&canonical_path).with_context(|| {
        format!(
            "failed to read instruction source {}",
            canonical_path.display()
        )
    })
}

fn normalize_line_endings(value: &str) -> String {
    value.replace("\r\n", "\n").replace('\r', "\n")
}

fn safe_definition_id(value: &str) -> bool {
    let device_name = value
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let windows_device_name = matches!(
        device_name.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
            | "COM¹"
            | "COM²"
            | "COM³"
            | "LPT¹"
            | "LPT²"
            | "LPT³"
    );
    !value.is_empty()
        && !matches!(value, "." | "..")
        && !value.ends_with('.')
        && !windows_device_name
        && value.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
}

fn mark_case_insensitive_collisions(entries: &mut [AdapterGenerationEntry]) {
    let mut destinations = BTreeMap::<String, usize>::new();
    for entry in entries.iter() {
        if let Some(destination) = &entry.destination {
            *destinations.entry(destination.to_lowercase()).or_default() += 1;
        }
    }

    for entry in entries {
        let Some(destination) = &entry.destination else {
            continue;
        };
        if destinations
            .get(&destination.to_lowercase())
            .is_some_and(|count| *count > 1)
        {
            entry.status = AdapterGenerationStatus::Conflict;
            entry.destination_state = Some(DestinationState::Conflict);
            entry.reason = Some(
                "Multiple definitions map to a case-insensitive filesystem destination."
                    .to_string(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_rules_deny_all_before_granting_only_the_selected_scope() {
        let rules = opencode_permission_rules(AgentPermissionPolicy::ReadOnly).unwrap();
        assert_eq!(rules[0].action, "*");
        assert_eq!(rules[0].effect, "deny");
        assert_eq!(rules[1].action, "external_directory");
        assert_eq!(rules[1].effect, "deny");
        assert!(rules[2..].iter().all(|rule| rule.effect == "allow"));
        assert!(rules.iter().all(|rule| rule.action != "shell"));
    }
}
