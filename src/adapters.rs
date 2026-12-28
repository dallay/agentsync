//! Cross-agent capability adapters.
//!
//! Defines typed adapters for cross-agent capability mapping with loss reporting.
//! Each agent has a capability profile that describes what features it supports.
//! When mapping configuration between agents, the adapter reports any capabilities
//! that cannot be mapped (loss reporting).

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::config::{AgentDefinition, AgentDefinitions, AgentPermissionPolicy, AgentRole};

/// A capability that an agent may support.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    /// Agent supports MCP server configuration
    McpServers,
    /// Agent supports skill/instruction files
    Skills,
    /// Agent supports command definitions
    Commands,
    /// Agent supports custom rules
    Rules,
    /// Agent supports environment variables
    EnvironmentVariables,
    /// Agent supports model selection
    ModelSelection,
    /// Agent supports system prompts
    SystemPrompts,
    /// Agent supports file-based configuration
    FileConfig,
    /// Agent supports directory-based configuration
    DirectoryConfig,
    /// Agent supports nested configuration
    NestedConfig,
}

/// A capability adapter maps capabilities between agents.
pub trait CapabilityAdapter: Send + Sync {
    /// Return the canonical agent ID this adapter supports.
    fn agent_id(&self) -> &str;

    /// Return the set of capabilities this agent supports.
    fn supported_capabilities(&self) -> BTreeSet<Capability>;

    /// Check if this agent supports a specific capability.
    fn supports(&self, capability: &Capability) -> bool {
        self.supported_capabilities().contains(capability)
    }
}

/// Result of mapping capabilities between agents.
#[derive(Debug, Clone, Serialize)]
pub struct MappingResult {
    /// Source agent ID.
    pub source: String,
    /// Target agent ID.
    pub target: String,
    /// Capabilities that were successfully mapped.
    pub mapped: Vec<Capability>,
    /// Capabilities that could not be mapped (loss).
    pub unmapped: Vec<Capability>,
    /// Warnings about partial mappings.
    pub warnings: Vec<String>,
}

impl MappingResult {
    /// Create a new mapping result.
    pub fn new(source: String, target: String) -> Self {
        Self {
            source,
            target,
            mapped: Vec::new(),
            unmapped: Vec::new(),
            warnings: Vec::new(),
        }
    }

    /// Add a successfully mapped capability.
    pub fn add_mapped(&mut self, capability: Capability) {
        self.mapped.push(capability);
    }

    /// Add an unmapped capability (loss).
    pub fn add_unmapped(&mut self, capability: Capability, reason: String) {
        self.unmapped.push(capability);
        self.warnings.push(reason);
    }

    /// Check if all capabilities were mapped successfully.
    pub fn is_complete(&self) -> bool {
        self.unmapped.is_empty()
    }

    /// Get the number of capabilities that were lost.
    pub fn loss_count(&self) -> usize {
        self.unmapped.len()
    }
}

/// A capability adapter for Claude Code.
pub struct ClaudeAdapter;

impl CapabilityAdapter for ClaudeAdapter {
    fn agent_id(&self) -> &str {
        "claude"
    }

    fn supported_capabilities(&self) -> BTreeSet<Capability> {
        let mut caps = BTreeSet::new();
        caps.insert(Capability::McpServers);
        caps.insert(Capability::Skills);
        caps.insert(Capability::Commands);
        caps.insert(Capability::SystemPrompts);
        caps.insert(Capability::FileConfig);
        caps
    }
}

/// A capability adapter for GitHub Copilot.
pub struct CopilotAdapter;

impl CapabilityAdapter for CopilotAdapter {
    fn agent_id(&self) -> &str {
        "copilot"
    }

    fn supported_capabilities(&self) -> BTreeSet<Capability> {
        let mut caps = BTreeSet::new();
        caps.insert(Capability::McpServers);
        caps.insert(Capability::SystemPrompts);
        caps.insert(Capability::FileConfig);
        caps.insert(Capability::DirectoryConfig);
        caps
    }
}

/// A capability adapter for Codex.
pub struct CodexAdapter;

impl CapabilityAdapter for CodexAdapter {
    fn agent_id(&self) -> &str {
        "codex"
    }

    fn supported_capabilities(&self) -> BTreeSet<Capability> {
        let mut caps = BTreeSet::new();
        caps.insert(Capability::McpServers);
        caps.insert(Capability::Skills);
        caps.insert(Capability::Commands);
        caps.insert(Capability::SystemPrompts);
        caps.insert(Capability::FileConfig);
        caps.insert(Capability::EnvironmentVariables);
        caps.insert(Capability::ModelSelection);
        caps
    }
}

/// A capability adapter for Gemini CLI.
pub struct GeminiAdapter;

impl CapabilityAdapter for GeminiAdapter {
    fn agent_id(&self) -> &str {
        "gemini"
    }

    fn supported_capabilities(&self) -> BTreeSet<Capability> {
        let mut caps = BTreeSet::new();
        caps.insert(Capability::McpServers);
        caps.insert(Capability::Skills);
        caps.insert(Capability::Commands);
        caps.insert(Capability::SystemPrompts);
        caps.insert(Capability::FileConfig);
        caps.insert(Capability::DirectoryConfig);
        caps
    }
}

/// A capability adapter for Cursor.
pub struct CursorAdapter;

impl CapabilityAdapter for CursorAdapter {
    fn agent_id(&self) -> &str {
        "cursor"
    }

    fn supported_capabilities(&self) -> BTreeSet<Capability> {
        let mut caps = BTreeSet::new();
        caps.insert(Capability::McpServers);
        caps.insert(Capability::Skills);
        caps.insert(Capability::Rules);
        caps.insert(Capability::SystemPrompts);
        caps.insert(Capability::FileConfig);
        caps.insert(Capability::DirectoryConfig);
        caps
    }
}

/// A capability adapter for OpenCode.
pub struct OpenCodeAdapter;

impl CapabilityAdapter for OpenCodeAdapter {
    fn agent_id(&self) -> &str {
        "opencode"
    }

    fn supported_capabilities(&self) -> BTreeSet<Capability> {
        let mut caps = BTreeSet::new();
        caps.insert(Capability::McpServers);
        caps.insert(Capability::Skills);
        caps.insert(Capability::Commands);
        caps.insert(Capability::SystemPrompts);
        caps.insert(Capability::FileConfig);
        caps
    }
}

/// A capability adapter for VS Code.
pub struct VsCodeAdapter;

impl CapabilityAdapter for VsCodeAdapter {
    fn agent_id(&self) -> &str {
        "vscode"
    }

    fn supported_capabilities(&self) -> BTreeSet<Capability> {
        let mut caps = BTreeSet::new();
        caps.insert(Capability::McpServers);
        caps.insert(Capability::FileConfig);
        caps.insert(Capability::DirectoryConfig);
        caps
    }
}

/// A capability adapter for Windsurf.
pub struct WindsurfAdapter;

impl CapabilityAdapter for WindsurfAdapter {
    fn agent_id(&self) -> &str {
        "windsurf"
    }

    fn supported_capabilities(&self) -> BTreeSet<Capability> {
        let mut caps = BTreeSet::new();
        caps.insert(Capability::McpServers);
        caps.insert(Capability::Rules);
        caps.insert(Capability::SystemPrompts);
        caps.insert(Capability::FileConfig);
        caps
    }
}

/// A capability adapter for Cline.
pub struct ClineAdapter;

impl CapabilityAdapter for ClineAdapter {
    fn agent_id(&self) -> &str {
        "cline"
    }

    fn supported_capabilities(&self) -> BTreeSet<Capability> {
        let mut caps = BTreeSet::new();
        caps.insert(Capability::Rules);
        caps.insert(Capability::SystemPrompts);
        caps.insert(Capability::FileConfig);
        caps
    }
}

/// A capability adapter for Roo Code.
pub struct RooAdapter;

impl CapabilityAdapter for RooAdapter {
    fn agent_id(&self) -> &str {
        "roo"
    }

    fn supported_capabilities(&self) -> BTreeSet<Capability> {
        let mut caps = BTreeSet::new();
        caps.insert(Capability::McpServers);
        caps.insert(Capability::Skills);
        caps.insert(Capability::Rules);
        caps.insert(Capability::SystemPrompts);
        caps.insert(Capability::FileConfig);
        caps.insert(Capability::DirectoryConfig);
        caps
    }
}

/// Get a capability adapter for a given agent ID.
pub fn get_adapter(agent_id: &str) -> Option<Box<dyn CapabilityAdapter>> {
    match agent_id {
        "claude" => Some(Box::new(ClaudeAdapter)),
        "copilot" => Some(Box::new(CopilotAdapter)),
        "codex" => Some(Box::new(CodexAdapter)),
        "gemini" => Some(Box::new(GeminiAdapter)),
        "cursor" => Some(Box::new(CursorAdapter)),
        "opencode" => Some(Box::new(OpenCodeAdapter)),
        "vscode" => Some(Box::new(VsCodeAdapter)),
        "windsurf" => Some(Box::new(WindsurfAdapter)),
        "cline" => Some(Box::new(ClineAdapter)),
        "roo" => Some(Box::new(RooAdapter)),
        _ => None,
    }
}

/// Map capabilities from a source agent to a target agent.
///
/// Returns a `MappingResult` that describes which capabilities were mapped
/// successfully and which were lost.
pub fn map_capabilities(source_id: &str, target_id: &str) -> MappingResult {
    let source_adapter = get_adapter(source_id);
    let target_adapter = get_adapter(target_id);

    let mut result = MappingResult::new(source_id.to_string(), target_id.to_string());

    // If we don't have adapters for both agents, report all capabilities as unmapped
    let (source, target) = match (source_adapter, target_adapter) {
        (Some(s), Some(t)) => (s, t),
        (Some(source), None) => {
            for cap in source.supported_capabilities() {
                result.add_unmapped(
                    cap,
                    format!("No adapter available for target agent: {}", target_id),
                );
            }
            return result;
        }
        (None, _) => {
            result.warnings.push(format!(
                "No adapter available for source agent: {}",
                source_id
            ));
            return result;
        }
    };

    // Map each source capability to the target
    for cap in source.supported_capabilities() {
        if target.supports(&cap) {
            result.add_mapped(cap);
        } else {
            result.add_unmapped(
                cap.clone(),
                format!("Target agent '{}' does not support {:?}", target_id, cap),
            );
        }
    }

    result
}

/// Get all available agent IDs that have adapters.
pub fn available_agents() -> Vec<&'static str> {
    vec![
        "claude", "copilot", "codex", "gemini", "cursor", "opencode", "vscode", "windsurf",
        "cline", "roo",
    ]
}

/// A canonical field that can be assessed for a provider-specific agent schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentField {
    /// Canonical agent display name.
    Name,
    /// Short human-readable agent description.
    Description,
    /// Primary-agent or subagent role.
    Role,
    /// Project-relative source of agent instructions.
    Instructions,
    /// Canonical permission policy.
    Permissions,
    /// Provider-qualified model identifier.
    Model,
    /// Provider-specific reasoning effort.
    ReasoningEffort,
    /// Maximum agent steps or turns.
    MaxSteps,
    /// Whether the agent is hidden from normal listings.
    Hidden,
}

impl AgentField {
    /// Return the stable JSON field name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Description => "description",
            Self::Role => "role",
            Self::Instructions => "instructions",
            Self::Permissions => "permissions",
            Self::Model => "model",
            Self::ReasoningEffort => "reasoning_effort",
            Self::MaxSteps => "max_steps",
            Self::Hidden => "hidden",
        }
    }
}

/// The compatibility decision for one configured field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FieldDisposition {
    /// Mapped without a known semantic change.
    Translated,
    /// Represented by the provider's documented default.
    Defaulted,
    /// Not emitted to the target.
    Omitted,
    /// The target cannot represent the configured value.
    Incompatible,
    /// The mapping may alter behavior and requires user review.
    RequiresHumanReview,
    /// The target capability or runtime behavior is not known.
    Unknown,
}

impl FieldDisposition {
    /// Return the stable JSON disposition name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Translated => "translated",
            Self::Defaulted => "defaulted",
            Self::Omitted => "omitted",
            Self::Incompatible => "incompatible",
            Self::RequiresHumanReview => "requires-human-review",
            Self::Unknown => "unknown",
        }
    }
}

/// How a provider-specific schema represents one canonical field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilitySupport {
    /// The provider has a direct equivalent for the canonical field.
    Exact,
    /// The provider uses an implicit default for the field.
    Defaulted,
    /// A target field exists, but semantic equivalence requires review.
    RequiresHumanReview,
    /// The provider schema has no equivalent field.
    Unsupported,
}

/// A field capability in a documented, dated provider schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderFieldCapability {
    /// Canonical field being evaluated.
    pub field: AgentField,
    /// Native provider field, or `None` when the schema represents it implicitly.
    pub native_field: Option<&'static str>,
    /// Static capability information for the provider schema.
    pub support: CapabilitySupport,
}

/// A provider schema profile, distinct from an installed runtime version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderSchema {
    /// Canonical provider identifier.
    pub provider: &'static str,
    /// Stable identifier for the documented provider schema.
    pub schema_id: &'static str,
    /// Date when this schema profile was checked against official documentation.
    pub verified_on: &'static str,
    /// Official documentation used to verify this schema profile.
    pub documentation_url: &'static str,
    /// Per-field capability table for this provider schema.
    pub fields: &'static [ProviderFieldCapability],
}

const VERIFIED_ON: &str = "2026-12-28";

const OPENCODE_FIELDS: &[ProviderFieldCapability] = &[
    ProviderFieldCapability {
        field: AgentField::Name,
        native_field: Some("name"),
        support: CapabilitySupport::Exact,
    },
    ProviderFieldCapability {
        field: AgentField::Description,
        native_field: Some("description"),
        support: CapabilitySupport::Exact,
    },
    ProviderFieldCapability {
        field: AgentField::Role,
        native_field: Some("mode"),
        support: CapabilitySupport::Exact,
    },
    ProviderFieldCapability {
        field: AgentField::Instructions,
        native_field: Some("markdown_body"),
        support: CapabilitySupport::RequiresHumanReview,
    },
    ProviderFieldCapability {
        field: AgentField::Permissions,
        native_field: Some("permissions"),
        support: CapabilitySupport::RequiresHumanReview,
    },
    ProviderFieldCapability {
        field: AgentField::Model,
        native_field: Some("model"),
        support: CapabilitySupport::RequiresHumanReview,
    },
    ProviderFieldCapability {
        field: AgentField::ReasoningEffort,
        native_field: Some("model.variant"),
        support: CapabilitySupport::RequiresHumanReview,
    },
    ProviderFieldCapability {
        field: AgentField::MaxSteps,
        native_field: Some("steps"),
        support: CapabilitySupport::Exact,
    },
    ProviderFieldCapability {
        field: AgentField::Hidden,
        native_field: Some("hidden"),
        support: CapabilitySupport::Exact,
    },
];

const CODEX_FIELDS: &[ProviderFieldCapability] = &[
    ProviderFieldCapability {
        field: AgentField::Name,
        native_field: Some("name"),
        support: CapabilitySupport::Exact,
    },
    ProviderFieldCapability {
        field: AgentField::Description,
        native_field: Some("description"),
        support: CapabilitySupport::Exact,
    },
    ProviderFieldCapability {
        field: AgentField::Role,
        native_field: None,
        support: CapabilitySupport::Defaulted,
    },
    ProviderFieldCapability {
        field: AgentField::Instructions,
        native_field: Some("developer_instructions"),
        support: CapabilitySupport::RequiresHumanReview,
    },
    ProviderFieldCapability {
        field: AgentField::Permissions,
        native_field: None,
        support: CapabilitySupport::Defaulted,
    },
    ProviderFieldCapability {
        field: AgentField::Model,
        native_field: Some("model"),
        support: CapabilitySupport::RequiresHumanReview,
    },
    ProviderFieldCapability {
        field: AgentField::ReasoningEffort,
        native_field: Some("model_reasoning_effort"),
        support: CapabilitySupport::RequiresHumanReview,
    },
    ProviderFieldCapability {
        field: AgentField::MaxSteps,
        native_field: None,
        support: CapabilitySupport::Unsupported,
    },
    ProviderFieldCapability {
        field: AgentField::Hidden,
        native_field: None,
        support: CapabilitySupport::Unsupported,
    },
];

const CLAUDE_FIELDS: &[ProviderFieldCapability] = &[
    ProviderFieldCapability {
        field: AgentField::Name,
        native_field: Some("name"),
        support: CapabilitySupport::Exact,
    },
    ProviderFieldCapability {
        field: AgentField::Description,
        native_field: Some("description"),
        support: CapabilitySupport::Exact,
    },
    ProviderFieldCapability {
        field: AgentField::Role,
        native_field: None,
        support: CapabilitySupport::Defaulted,
    },
    ProviderFieldCapability {
        field: AgentField::Instructions,
        native_field: Some("markdown_body"),
        support: CapabilitySupport::RequiresHumanReview,
    },
    ProviderFieldCapability {
        field: AgentField::Permissions,
        native_field: Some("tools/disallowedTools/permissionMode"),
        support: CapabilitySupport::RequiresHumanReview,
    },
    ProviderFieldCapability {
        field: AgentField::Model,
        native_field: Some("model"),
        support: CapabilitySupport::RequiresHumanReview,
    },
    ProviderFieldCapability {
        field: AgentField::ReasoningEffort,
        native_field: Some("effort"),
        support: CapabilitySupport::RequiresHumanReview,
    },
    ProviderFieldCapability {
        field: AgentField::MaxSteps,
        native_field: Some("maxTurns"),
        support: CapabilitySupport::RequiresHumanReview,
    },
    ProviderFieldCapability {
        field: AgentField::Hidden,
        native_field: None,
        support: CapabilitySupport::Unsupported,
    },
];

const PROVIDER_SCHEMAS: &[ProviderSchema] = &[
    ProviderSchema {
        provider: "opencode",
        schema_id: "opencode-agent-frontmatter-v2",
        verified_on: VERIFIED_ON,
        documentation_url: "https://opencode.ai/docs/agents",
        fields: OPENCODE_FIELDS,
    },
    ProviderSchema {
        provider: "codex",
        schema_id: "codex-custom-agent-toml-2026-12-28",
        verified_on: VERIFIED_ON,
        documentation_url: "https://developers.openai.com/codex/agent-configuration/subagents",
        fields: CODEX_FIELDS,
    },
    ProviderSchema {
        provider: "claude",
        schema_id: "claude-code-subagent-frontmatter-2026-12-28",
        verified_on: VERIFIED_ON,
        documentation_url: "https://docs.anthropic.com/en/docs/claude-code/sub-agents",
        fields: CLAUDE_FIELDS,
    },
];

/// The aggregate compatibility status for one canonical agent and provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AdapterDisposition {
    /// All configured fields map exactly or use documented defaults.
    Compatible,
    /// At least one configured field requires human review.
    ReviewRequired,
    /// At least one configured field cannot be represented safely.
    Incompatible,
    /// No documented schema profile is available for this provider.
    Unknown,
}

impl AdapterDisposition {
    /// Return the stable JSON disposition name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Compatible => "compatible",
            Self::ReviewRequired => "review-required",
            Self::Incompatible => "incompatible",
            Self::Unknown => "unknown",
        }
    }
}

/// One field-level compatibility result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FieldAssessment {
    /// Canonical field being assessed.
    pub field: AgentField,
    /// Target provider field, if one exists.
    pub target_field: Option<String>,
    /// Mapping result for this field.
    pub disposition: FieldDisposition,
    /// Concise reason for a loss or review requirement.
    pub reason: Option<String>,
}

/// A provider-specific report for one canonical agent definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdapterReport {
    /// Stable identifier from the canonical definitions map.
    pub definition_id: String,
    /// Version of the canonical agent-definition section.
    pub definition_schema_version: u32,
    /// Canonical target provider identifier.
    pub provider: String,
    /// Dated provider schema profile used for evaluation, if known.
    pub schema_id: Option<String>,
    /// Date the provider schema profile was verified, if known.
    pub verified_on: Option<String>,
    /// Official documentation URL for the provider schema, if known.
    pub documentation_url: Option<String>,
    /// Runtime version is not detected by offline inspection.
    pub runtime_version: Option<String>,
    /// Aggregate compatibility for this definition and provider schema.
    pub disposition: AdapterDisposition,
    /// Number of omitted, incompatible, review, or unknown field results.
    pub loss_count: usize,
    /// Stable field-by-field compatibility results.
    pub fields: Vec<FieldAssessment>,
}

/// Return the known, date-verified schema profile for a provider.
pub fn provider_schema(provider: &str) -> Option<&'static ProviderSchema> {
    let provider = canonical_provider_id(provider);
    PROVIDER_SCHEMAS
        .iter()
        .find(|schema| schema.provider.eq_ignore_ascii_case(provider))
}

fn canonical_provider_id(provider: &str) -> &str {
    crate::agent_ids::canonical_mcp_agent_id(provider)
        .or_else(|| crate::agent_ids::canonical_configurable_agent_id(provider))
        .unwrap_or(provider)
}

/// Assess all canonical definitions against one provider without network access or writes.
pub fn adapter_reports_for_provider(
    definitions: &AgentDefinitions,
    provider: &str,
    project_root: &Path,
) -> Vec<AdapterReport> {
    let provider = canonical_provider_id(provider);
    let Some(schema) = provider_schema(provider) else {
        return definitions
            .definitions
            .iter()
            .map(|(id, definition)| {
                unknown_adapter_report(id, definitions.schema_version, definition, provider)
            })
            .collect();
    };

    definitions
        .definitions
        .iter()
        .map(|(id, definition)| {
            adapter_report(
                id,
                definitions.schema_version,
                definition,
                schema,
                project_root,
            )
        })
        .collect()
}

/// Render field losses in a stable human-readable format.
pub fn render_adapter_reports(reports: &[AdapterReport]) -> Vec<String> {
    if reports.is_empty() {
        return Vec::new();
    }

    let mut lines = vec!["Adapter compatibility".to_string()];
    for report in reports {
        lines.push(format!(
            "  {} -> {} ({})",
            report.definition_id,
            report.provider,
            report.schema_id.as_deref().unwrap_or("unknown schema")
        ));
        lines.push(format!(
            "    Verified: {}; runtime version: not detected",
            report.verified_on.as_deref().unwrap_or("not verified")
        ));
        lines.push(format!(
            "    Result: {} ({} field loss/review item(s))",
            report.disposition.as_str(),
            report.loss_count
        ));
        for field in &report.fields {
            if matches!(
                field.disposition,
                FieldDisposition::Translated | FieldDisposition::Defaulted
            ) {
                continue;
            }
            let mut line = format!(
                "    - {}{}: {}",
                field.field.as_str(),
                field
                    .target_field
                    .as_deref()
                    .map(|target| format!(" -> {target}"))
                    .unwrap_or_default(),
                field.disposition.as_str()
            );
            if let Some(reason) = &field.reason {
                line.push_str(" — ");
                line.push_str(reason);
            }
            lines.push(line);
        }
    }
    lines.push(String::new());
    lines
}

fn unknown_adapter_report(
    definition_id: &str,
    definition_schema_version: u32,
    definition: &AgentDefinition,
    provider: &str,
) -> AdapterReport {
    let fields = [
        AgentField::Name,
        AgentField::Description,
        AgentField::Role,
        AgentField::Instructions,
        AgentField::Permissions,
        AgentField::Model,
        AgentField::ReasoningEffort,
        AgentField::MaxSteps,
        AgentField::Hidden,
    ]
    .into_iter()
    .filter(|field| field_is_configured(definition, *field))
    .map(|field| FieldAssessment {
        field,
        target_field: None,
        disposition: FieldDisposition::Unknown,
        reason: Some("No versioned adapter schema is available for this provider.".to_string()),
    })
    .collect::<Vec<_>>();

    AdapterReport {
        definition_id: definition_id.to_string(),
        definition_schema_version,
        provider: provider.to_string(),
        schema_id: None,
        verified_on: None,
        documentation_url: None,
        runtime_version: None,
        disposition: AdapterDisposition::Unknown,
        loss_count: fields.len(),
        fields,
    }
}

fn adapter_report(
    definition_id: &str,
    definition_schema_version: u32,
    definition: &AgentDefinition,
    schema: &ProviderSchema,
    project_root: &Path,
) -> AdapterReport {
    let instructions_source_exists =
        regular_project_file(project_root, &definition.instructions_source);
    let mut fields = Vec::new();
    for capability in schema.fields {
        if !field_is_configured(definition, capability.field) {
            continue;
        }
        fields.push(assess_field(
            definition,
            capability,
            instructions_source_exists,
            schema.provider,
        ));
    }
    let loss_count = fields
        .iter()
        .filter(|field| {
            !matches!(
                field.disposition,
                FieldDisposition::Translated | FieldDisposition::Defaulted
            )
        })
        .count();
    let disposition = if fields
        .iter()
        .any(|field| field.disposition == FieldDisposition::Incompatible)
    {
        AdapterDisposition::Incompatible
    } else if fields.iter().any(|field| {
        matches!(
            field.disposition,
            FieldDisposition::RequiresHumanReview | FieldDisposition::Unknown
        )
    }) {
        AdapterDisposition::ReviewRequired
    } else {
        AdapterDisposition::Compatible
    };

    AdapterReport {
        definition_id: definition_id.to_string(),
        definition_schema_version,
        provider: schema.provider.to_string(),
        schema_id: Some(schema.schema_id.to_string()),
        verified_on: Some(schema.verified_on.to_string()),
        documentation_url: Some(schema.documentation_url.to_string()),
        runtime_version: None,
        disposition,
        loss_count,
        fields,
    }
}

fn field_is_configured(definition: &AgentDefinition, field: AgentField) -> bool {
    match field {
        AgentField::Name
        | AgentField::Description
        | AgentField::Role
        | AgentField::Instructions
        | AgentField::Permissions => true,
        AgentField::Model => definition.metadata.model.is_some(),
        AgentField::ReasoningEffort => definition.metadata.reasoning_effort.is_some(),
        AgentField::MaxSteps => definition.metadata.max_steps.is_some(),
        AgentField::Hidden => definition.metadata.hidden.is_some(),
    }
}

fn assess_field(
    definition: &AgentDefinition,
    capability: &ProviderFieldCapability,
    instructions_source_exists: bool,
    provider: &str,
) -> FieldAssessment {
    let (disposition, reason) = match capability.field {
        AgentField::Name if provider == "claude" && !valid_claude_name(&definition.name) => (
            FieldDisposition::Incompatible,
            Some(
                "Claude Code skips names that start with '-', contain ':', or exceed 256 characters.",
            ),
        ),
        AgentField::Name | AgentField::Description => (FieldDisposition::Translated, None),
        AgentField::Role => match (definition.role, capability.support) {
            (_, CapabilitySupport::Exact) => (FieldDisposition::Translated, None),
            (AgentRole::Subagent, CapabilitySupport::Defaulted) => (
                FieldDisposition::Defaulted,
                Some("The native agent file is a subagent by definition."),
            ),
            _ => (
                FieldDisposition::Incompatible,
                Some("The target schema cannot represent this agent role."),
            ),
        },
        AgentField::Instructions => {
            if !instructions_source_exists {
                (
                    FieldDisposition::Incompatible,
                    Some("The instruction source is not a regular file inside the project."),
                )
            } else {
                (
                    FieldDisposition::RequiresHumanReview,
                    Some("Instruction placement and precedence differ between provider schemas."),
                )
            }
        }
        AgentField::Permissions => match (definition.permission_policy, provider) {
            (AgentPermissionPolicy::Inherit, "codex") => (
                FieldDisposition::Defaulted,
                Some("Codex agents inherit the parent permission and sandbox settings."),
            ),
            (AgentPermissionPolicy::Inherit, _) => (
                FieldDisposition::RequiresHumanReview,
                Some(
                    "The target's inherited permission behavior is not established by this schema.",
                ),
            ),
            (AgentPermissionPolicy::ReadOnly | AgentPermissionPolicy::WorkspaceWrite, "codex") => (
                FieldDisposition::Incompatible,
                Some("Codex agents cannot override the parent permission or sandbox settings."),
            ),
            (AgentPermissionPolicy::ReadOnly | AgentPermissionPolicy::WorkspaceWrite, _) => (
                FieldDisposition::RequiresHumanReview,
                Some("The target permission rules require review to preserve scope and ordering."),
            ),
        },
        AgentField::Model => {
            let model = definition.metadata.model.as_deref().unwrap_or_default();
            match provider {
                "opencode" => (
                    FieldDisposition::RequiresHumanReview,
                    Some(
                        "Model availability is not detected offline for the installed OpenCode runtime.",
                    ),
                ),
                "codex" if model.contains('/') => (
                    FieldDisposition::Incompatible,
                    Some("Provider-qualified model IDs are not Codex model identifiers."),
                ),
                "codex" => (
                    FieldDisposition::RequiresHumanReview,
                    Some("The installed Codex model catalog is not detected offline."),
                ),
                _ => (
                    FieldDisposition::RequiresHumanReview,
                    Some(
                        "The provider model alias and installed runtime version are not verified.",
                    ),
                ),
            }
        }
        AgentField::ReasoningEffort
            if provider == "opencode" && definition.metadata.model.is_none() =>
        {
            (
                FieldDisposition::Incompatible,
                Some("OpenCode model variants require a model identifier."),
            )
        }
        AgentField::ReasoningEffort
            if provider == "opencode"
                && definition
                    .metadata
                    .model
                    .as_deref()
                    .is_some_and(|model| model.contains('#')) =>
        {
            (
                FieldDisposition::Incompatible,
                Some("OpenCode reasoning effort cannot replace an existing model variant."),
            )
        }
        AgentField::ReasoningEffort => match (provider, capability.support) {
            (_, CapabilitySupport::Unsupported) => (
                FieldDisposition::Incompatible,
                Some("The target schema has no equivalent reasoning-effort field."),
            ),
            ("codex", _) => (
                FieldDisposition::RequiresHumanReview,
                Some(
                    "Codex reasoning effort is model-specific and runtime availability is unknown.",
                ),
            ),
            _ => (
                FieldDisposition::RequiresHumanReview,
                Some("Reasoning-effort values are provider-specific."),
            ),
        },
        AgentField::MaxSteps => match (provider, definition.metadata.max_steps) {
            ("opencode", Some(0)) => (
                FieldDisposition::Incompatible,
                Some("OpenCode steps must be a positive maximum."),
            ),
            ("opencode", _) => (FieldDisposition::Translated, None),
            ("codex", _) => (
                FieldDisposition::Incompatible,
                Some("Codex custom agents have no equivalent maximum-steps field."),
            ),
            _ => (
                FieldDisposition::RequiresHumanReview,
                Some("Claude maxTurns counts turns and is not equivalent to model steps."),
            ),
        },
        AgentField::Hidden => match (provider, definition.metadata.hidden) {
            ("opencode", _) => (FieldDisposition::Translated, None),
            (_, Some(false)) => (
                FieldDisposition::Defaulted,
                Some("The target provider lists custom agents by default."),
            ),
            _ => (
                FieldDisposition::Incompatible,
                Some("The target schema has no equivalent hidden-agent control."),
            ),
        },
    };

    FieldAssessment {
        field: capability.field,
        target_field: capability.native_field.map(str::to_string),
        disposition,
        reason: reason.map(str::to_string),
    }
}

fn valid_claude_name(name: &str) -> bool {
    !name.starts_with('-') && !name.contains(':') && name.chars().count() <= 256
}

fn regular_project_file(project_root: &Path, relative_path: &str) -> bool {
    if relative_path.is_empty()
        || relative_path.starts_with('/')
        || relative_path.starts_with('\\')
        || relative_path.contains(['\\', ':'])
        || relative_path.split('/').any(|component| {
            component.is_empty()
                || matches!(component, "." | "..")
                || component.ends_with(' ')
                || component.ends_with('.')
                || component.chars().any(char::is_control)
        })
    {
        return false;
    }
    let Ok(root) = project_root.canonicalize() else {
        return false;
    };
    let mut path = root.clone();
    for component in relative_path.split('/') {
        path.push(component);
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            return false;
        };
        if metadata.file_type().is_symlink() {
            return false;
        }
    }
    let Ok(canonical_path) = path.canonicalize() else {
        return false;
    };
    canonical_path.starts_with(root) && canonical_path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_claud_adapter_capabilities() {
        let adapter = ClaudeAdapter;
        assert_eq!(adapter.agent_id(), "claude");
        assert!(adapter.supports(&Capability::McpServers));
        assert!(adapter.supports(&Capability::Skills));
        assert!(adapter.supports(&Capability::Commands));
        assert!(!adapter.supports(&Capability::Rules));
    }

    #[test]
    fn test_codex_adapter_capabilities() {
        let adapter = CodexAdapter;
        assert_eq!(adapter.agent_id(), "codex");
        assert!(adapter.supports(&Capability::McpServers));
        assert!(adapter.supports(&Capability::Skills));
        assert!(adapter.supports(&Capability::EnvironmentVariables));
        assert!(adapter.supports(&Capability::ModelSelection));
    }

    #[test]
    fn test_cursor_adapter_capabilities() {
        let adapter = CursorAdapter;
        assert_eq!(adapter.agent_id(), "cursor");
        assert!(adapter.supports(&Capability::McpServers));
        assert!(adapter.supports(&Capability::Skills));
        assert!(adapter.supports(&Capability::Rules));
    }

    #[test]
    fn test_mapping_claud_to_codex() {
        let result = map_capabilities("claude", "codex");
        assert!(result.is_complete());
        assert_eq!(result.loss_count(), 0);
        assert_eq!(result.source, "claude");
        assert_eq!(result.target, "codex");
    }

    #[test]
    fn test_mapping_codex_to_claud() {
        // Codex has more capabilities than Claude, so there should be loss
        let result = map_capabilities("codex", "claude");
        assert!(!result.is_complete());
        assert!(result.loss_count() > 0);
    }

    #[test]
    fn test_mapping_unknown_agent() {
        let result = map_capabilities("unknown", "claude");
        // When source is unknown, there's nothing to map, so it's "complete" but with warnings
        assert!(result.warnings.iter().any(|w| w.contains("No adapter")));
        assert!(result.mapped.is_empty());
    }

    #[test]
    fn test_mapping_both_unknown() {
        let result = map_capabilities("unknown1", "unknown2");
        // When both are unknown, there's nothing to map
        assert!(result.warnings.iter().any(|w| w.contains("No adapter")));
        assert!(result.mapped.is_empty());
    }

    #[test]
    fn test_mapping_known_to_unknown() {
        let result = map_capabilities("codex", "unknown");
        // When target is unknown, all source capabilities are unmapped
        assert!(!result.is_complete());
        assert!(result.loss_count() > 0);
        assert!(result.warnings.iter().any(|w| w.contains("No adapter")));
    }

    #[test]
    fn test_get_adapter() {
        assert!(get_adapter("claude").is_some());
        assert!(get_adapter("codex").is_some());
        assert!(get_adapter("cursor").is_some());
        assert!(get_adapter("unknown").is_none());
    }

    #[test]
    fn test_available_agents() {
        let agents = available_agents();
        assert!(agents.contains(&"claude"));
        assert!(agents.contains(&"codex"));
        assert!(agents.contains(&"cursor"));
        assert!(agents.len() >= 10);
    }

    #[test]
    fn test_mapping_result_serialization() {
        let mut result = MappingResult::new("source".to_string(), "target".to_string());
        result.add_mapped(Capability::McpServers);
        result.add_unmapped(Capability::Skills, "Not supported".to_string());

        let json = serde_json::to_string(&result).unwrap();
        assert!(json.contains("mcp-servers"));
        assert!(json.contains("skills"));
    }

    #[test]
    fn test_round_trip_mapping() {
        // Map from codex to opencode and back
        let forward = map_capabilities("codex", "opencode");
        let backward = map_capabilities("opencode", "codex");

        // Forward mapping is valid
        let _ = forward.loss_count();

        // Backward should be complete (opencode is a subset of codex)
        assert!(backward.is_complete());
    }

    #[test]
    fn test_windsurf_adapter() {
        let adapter = WindsurfAdapter;
        assert_eq!(adapter.agent_id(), "windsurf");
        assert!(adapter.supports(&Capability::McpServers));
        assert!(adapter.supports(&Capability::Rules));
        assert!(!adapter.supports(&Capability::Skills));
    }

    #[test]
    fn test_cline_adapter() {
        let adapter = ClineAdapter;
        assert_eq!(adapter.agent_id(), "cline");
        assert!(adapter.supports(&Capability::Rules));
        assert!(!adapter.supports(&Capability::McpServers));
        assert!(!adapter.supports(&Capability::Skills));
    }

    #[test]
    fn test_roo_adapter() {
        let adapter = RooAdapter;
        assert_eq!(adapter.agent_id(), "roo");
        assert!(adapter.supports(&Capability::McpServers));
        assert!(adapter.supports(&Capability::Skills));
        assert!(adapter.supports(&Capability::Rules));
    }

    #[test]
    fn test_mapping_with_loss_reporting() {
        // Map from codex (full capabilities) to cline (limited)
        let result = map_capabilities("codex", "cline");

        // Should have significant loss
        assert!(!result.is_complete());
        assert!(result.loss_count() > 2);

        // Warnings should explain the loss
        for warning in &result.warnings {
            assert!(warning.contains("does not support"));
        }
    }

    #[test]
    fn dated_provider_fixtures_match_versioned_schema_profiles() {
        let opencode =
            include_str!("../tests/fixtures/adapters/2026-12-27/opencode-agent-frontmatter-v2.md");
        let codex = include_str!("../tests/fixtures/adapters/2026-12-27/codex-custom-agent.toml");
        let claude = include_str!("../tests/fixtures/adapters/2026-12-27/claude-code-subagent.md");

        let opencode_schema = provider_schema("opencode").unwrap();
        let opencode_permissions = opencode_schema
            .fields
            .iter()
            .find(|field| field.field == AgentField::Permissions)
            .unwrap();
        assert_eq!(opencode_schema.schema_id, "opencode-agent-frontmatter-v2");
        assert_eq!(opencode_schema.verified_on, "2026-12-28");
        assert_eq!(opencode_permissions.native_field, Some("permissions"));
        assert!(opencode.contains("permissions:"));
        assert!(opencode.contains("steps: 8"));

        let codex_schema = provider_schema("codex").unwrap();
        let codex_document: toml::Value = toml::from_str(codex).unwrap();
        assert_eq!(codex_schema.verified_on, "2026-12-28");
        assert!(codex_document.get("developer_instructions").is_some());
        assert!(codex_document.get("permissions").is_none());

        let claude_schema = provider_schema("claude").unwrap();
        assert_eq!(claude_schema.verified_on, "2026-12-28");
        assert!(claude.contains("permissionMode: plan"));
        assert!(claude.contains("maxTurns: 8"));
    }
}
