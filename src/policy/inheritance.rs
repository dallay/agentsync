use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::{ParentPolicyReference, PolicyPack};

const MAX_POLICY_DEPTH: usize = 32;

pub(super) struct ResolvedPolicy {
    pub(super) layers: Vec<ResolvedLayer>,
}

pub(super) struct ResolvedLayer {
    pub(super) name: String,
    pub(super) pack: PolicyPack,
}

pub(super) struct EffectivePolicy {
    pub(super) pack: PolicyPack,
    pub(super) effective_rules: Vec<super::EffectiveRule>,
}

#[derive(Debug)]
pub(super) struct PolicyConflict {
    message: String,
}

impl PolicyConflict {
    fn new(message: &str) -> Self {
        Self {
            message: message.to_string(),
        }
    }
}

impl std::fmt::Display for PolicyConflict {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for PolicyConflict {}

struct ResolvedIdentity {
    version: String,
    sha256: String,
}

struct Resolver<'a> {
    policies_dir: &'a Path,
    visiting: Vec<String>,
    resolved: BTreeMap<String, ResolvedIdentity>,
    layers: Vec<ResolvedLayer>,
}

pub(super) fn resolve_policy(
    policies_dir: &Path,
    root_name: &str,
    root: PolicyPack,
) -> Result<ResolvedPolicy> {
    let mut resolver = Resolver {
        policies_dir,
        visiting: vec![root_name.to_string()],
        resolved: BTreeMap::new(),
        layers: Vec::new(),
    };
    let mut parents = root.extends.clone().unwrap_or_default();
    parents.sort_by(|left, right| left.name.cmp(&right.name));
    for parent in &parents {
        resolver.resolve_parent(parent)?;
    }
    resolver.layers.push(ResolvedLayer {
        name: root_name.to_string(),
        pack: root,
    });
    Ok(ResolvedPolicy {
        layers: resolver.layers,
    })
}

pub(super) fn merge_policies(
    resolved: ResolvedPolicy,
) -> std::result::Result<EffectivePolicy, PolicyConflict> {
    let root = resolved
        .layers
        .last()
        .ok_or_else(|| PolicyConflict::new("Policy inheritance has no root pack"))?;
    let enforce_conflicts = root.pack.schema_version == super::INHERITANCE_SCHEMA;
    let mut required_skills = std::collections::BTreeSet::new();
    let mut required_instructions = std::collections::BTreeSet::new();
    let mut required_targets = std::collections::BTreeSet::new();
    let mut expected_destinations = BTreeMap::new();
    let mut allowed_source_hosts = None;
    let mut allowed_agents = None;
    let mut denied_agents = std::collections::BTreeSet::new();
    let mut allowed_skills = None;
    let mut denied_skills = std::collections::BTreeSet::new();
    let mut allowed_mcp_servers = None;
    let mut denied_mcp_servers = std::collections::BTreeSet::new();
    let mut max_agents = None;
    let mut max_mcp_servers = None;
    let mut require_agent_descriptions = false;
    let mut require_agent_targets = false;
    let mut sources = BTreeMap::new();

    for layer in &resolved.layers {
        let pack = &layer.pack;
        let source = super::PolicySource {
            policy_name: layer.name.clone(),
            pack_version: pack.pack_version.clone(),
            source_path: format!(".agents/policies/{}.toml", layer.name),
        };
        merge_union(&mut required_skills, &pack.required_skills);
        record_if_nonempty(
            &mut sources,
            "required_skills",
            &source,
            &pack.required_skills,
        );
        merge_union(&mut required_instructions, &pack.required_instructions);
        record_if_nonempty(
            &mut sources,
            "required_instructions",
            &source,
            &pack.required_instructions,
        );
        merge_union(&mut required_targets, &pack.required_targets);
        record_if_nonempty(
            &mut sources,
            "required_targets",
            &source,
            &pack.required_targets,
        );
        merge_destinations(&mut expected_destinations, &pack.expected_destinations)?;
        if !pack.expected_destinations.is_empty() {
            record_source(&mut sources, "expected_destinations", &source);
        }
        intersect_allowlist(&mut allowed_source_hosts, &pack.allowed_source_hosts, true);
        record_if_nonempty(
            &mut sources,
            "allowed_source_hosts",
            &source,
            &pack.allowed_source_hosts,
        );
        intersect_allowlist(&mut allowed_agents, &pack.allowed_agents, false);
        record_if_nonempty(
            &mut sources,
            "allowed_agents",
            &source,
            &pack.allowed_agents,
        );
        merge_union(&mut denied_agents, &pack.denied_agents);
        record_if_nonempty(&mut sources, "denied_agents", &source, &pack.denied_agents);
        intersect_allowlist(&mut allowed_skills, &pack.allowed_skills, false);
        record_if_nonempty(
            &mut sources,
            "allowed_skills",
            &source,
            &pack.allowed_skills,
        );
        merge_union(&mut denied_skills, &pack.denied_skills);
        record_if_nonempty(&mut sources, "denied_skills", &source, &pack.denied_skills);
        intersect_allowlist(&mut allowed_mcp_servers, &pack.allowed_mcp_servers, false);
        record_if_nonempty(
            &mut sources,
            "allowed_mcp_servers",
            &source,
            &pack.allowed_mcp_servers,
        );
        merge_union(&mut denied_mcp_servers, &pack.denied_mcp_servers);
        record_if_nonempty(
            &mut sources,
            "denied_mcp_servers",
            &source,
            &pack.denied_mcp_servers,
        );
        merge_min(&mut max_agents, pack.max_agents);
        if pack.max_agents.is_some() {
            record_source(&mut sources, "max_agents", &source);
        }
        merge_min(&mut max_mcp_servers, pack.max_mcp_servers);
        if pack.max_mcp_servers.is_some() {
            record_source(&mut sources, "max_mcp_servers", &source);
        }
        require_agent_descriptions |= pack.require_agent_descriptions;
        if pack.require_agent_descriptions {
            record_source(&mut sources, "require_agent_descriptions", &source);
        }
        require_agent_targets |= pack.require_agent_targets;
        if pack.require_agent_targets {
            record_source(&mut sources, "require_agent_targets", &source);
        }
    }

    let allowed_agents =
        finish_allowlist(allowed_agents, &denied_agents, "agent", enforce_conflicts)?;
    let allowed_skills =
        finish_allowlist(allowed_skills, &denied_skills, "skill", enforce_conflicts)?;
    let allowed_mcp_servers = finish_allowlist(
        allowed_mcp_servers,
        &denied_mcp_servers,
        "MCP server",
        enforce_conflicts,
    )?;
    let allowed_source_hosts = finish_allowlist(
        allowed_source_hosts,
        &Default::default(),
        "source host",
        enforce_conflicts,
    )?;
    if enforce_conflicts {
        for skill in &required_skills {
            if denied_skills.contains(skill)
                || allowed_skills
                    .as_ref()
                    .is_some_and(|allowed| !allowed.contains(skill))
            {
                return Err(PolicyConflict::new(
                    "Policy conflict: a required skill is denied or not permitted",
                ));
            }
        }
    }

    let mut effective_pack = root.pack.clone();
    effective_pack.required_skills = required_skills.into_iter().collect();
    effective_pack.required_instructions = required_instructions.into_iter().collect();
    effective_pack.required_targets = required_targets.into_iter().collect();
    effective_pack.expected_destinations = expected_destinations.clone();
    effective_pack.allowed_source_hosts = allowed_source_hosts.clone().unwrap_or_default();
    effective_pack.allowed_agents = allowed_agents.clone().unwrap_or_default();
    effective_pack.denied_agents = denied_agents.into_iter().collect();
    effective_pack.allowed_skills = allowed_skills.clone().unwrap_or_default();
    effective_pack.denied_skills = denied_skills.into_iter().collect();
    effective_pack.allowed_mcp_servers = allowed_mcp_servers.clone().unwrap_or_default();
    effective_pack.denied_mcp_servers = denied_mcp_servers.into_iter().collect();
    effective_pack.max_agents = max_agents;
    effective_pack.max_mcp_servers = max_mcp_servers;
    effective_pack.require_agent_descriptions = require_agent_descriptions;
    effective_pack.require_agent_targets = require_agent_targets;
    effective_pack.extends = None;

    let mut effective_rules = Vec::new();
    push_string_set_rule(
        &mut effective_rules,
        &sources,
        "required_skills",
        Some(effective_pack.required_skills.clone()),
    );
    push_string_set_rule(
        &mut effective_rules,
        &sources,
        "required_instructions",
        Some(effective_pack.required_instructions.clone()),
    );
    push_string_set_rule(
        &mut effective_rules,
        &sources,
        "required_targets",
        Some(effective_pack.required_targets.clone()),
    );
    effective_rules.push(effective_rule(
        &sources,
        "expected_destinations",
        super::EffectiveRuleValue::Destinations {
            values: effective_pack.expected_destinations.clone(),
        },
    ));
    push_string_set_rule(
        &mut effective_rules,
        &sources,
        "allowed_source_hosts",
        allowed_source_hosts,
    );
    push_string_set_rule(
        &mut effective_rules,
        &sources,
        "allowed_agents",
        allowed_agents,
    );
    push_string_set_rule(
        &mut effective_rules,
        &sources,
        "denied_agents",
        Some(effective_pack.denied_agents.clone()),
    );
    push_string_set_rule(
        &mut effective_rules,
        &sources,
        "allowed_skills",
        allowed_skills,
    );
    push_string_set_rule(
        &mut effective_rules,
        &sources,
        "denied_skills",
        Some(effective_pack.denied_skills.clone()),
    );
    push_string_set_rule(
        &mut effective_rules,
        &sources,
        "allowed_mcp_servers",
        allowed_mcp_servers,
    );
    push_string_set_rule(
        &mut effective_rules,
        &sources,
        "denied_mcp_servers",
        Some(effective_pack.denied_mcp_servers.clone()),
    );
    effective_rules.push(effective_rule(
        &sources,
        "max_agents",
        super::EffectiveRuleValue::Limit {
            value: effective_pack.max_agents,
        },
    ));
    effective_rules.push(effective_rule(
        &sources,
        "max_mcp_servers",
        super::EffectiveRuleValue::Limit {
            value: effective_pack.max_mcp_servers,
        },
    ));
    effective_rules.push(effective_rule(
        &sources,
        "require_agent_descriptions",
        super::EffectiveRuleValue::Boolean {
            value: effective_pack.require_agent_descriptions,
        },
    ));
    effective_rules.push(effective_rule(
        &sources,
        "require_agent_targets",
        super::EffectiveRuleValue::Boolean {
            value: effective_pack.require_agent_targets,
        },
    ));
    Ok(EffectivePolicy {
        pack: effective_pack,
        effective_rules,
    })
}

fn merge_union(target: &mut std::collections::BTreeSet<String>, values: &[String]) {
    target.extend(values.iter().cloned());
}

fn intersect_allowlist(
    current: &mut Option<std::collections::BTreeSet<String>>,
    values: &[String],
    lowercase: bool,
) {
    if values.is_empty() {
        return;
    }
    let incoming = values
        .iter()
        .map(|value| {
            if lowercase {
                value.to_ascii_lowercase()
            } else {
                value.clone()
            }
        })
        .collect::<std::collections::BTreeSet<_>>();
    if let Some(current) = current {
        current.retain(|value| incoming.contains(value));
    } else {
        *current = Some(incoming);
    }
}

fn finish_allowlist(
    values: Option<std::collections::BTreeSet<String>>,
    denied: &std::collections::BTreeSet<String>,
    kind: &str,
    enforce_conflicts: bool,
) -> std::result::Result<Option<Vec<String>>, PolicyConflict> {
    let Some(values) = values else {
        return Ok(None);
    };
    if enforce_conflicts && values.is_empty() {
        return Err(PolicyConflict::new(&format!(
            "Policy conflict: inherited {kind} allowlists have no common values"
        )));
    }
    if enforce_conflicts && values.iter().all(|value| denied.contains(value)) {
        return Err(PolicyConflict::new(&format!(
            "Policy conflict: inherited {kind} allowlist denies every permitted value"
        )));
    }
    Ok(Some(values.into_iter().collect()))
}

fn merge_destinations(
    target: &mut BTreeMap<String, BTreeMap<String, String>>,
    values: &BTreeMap<String, BTreeMap<String, String>>,
) -> std::result::Result<(), PolicyConflict> {
    for (agent, targets) in values {
        let effective_targets = target.entry(agent.clone()).or_default();
        for (target_name, destination) in targets {
            if let Some(existing) = effective_targets.get(target_name) {
                if existing != destination {
                    return Err(PolicyConflict::new(
                        "Policy conflict: inherited destination rules disagree",
                    ));
                }
            } else {
                effective_targets.insert(target_name.clone(), destination.clone());
            }
        }
    }
    Ok(())
}

fn merge_min(target: &mut Option<usize>, value: Option<usize>) {
    if let Some(value) = value {
        *target = Some(target.map_or(value, |current| current.min(value)));
    }
}

fn record_if_nonempty(
    sources: &mut BTreeMap<String, std::collections::BTreeSet<super::PolicySource>>,
    rule_id: &str,
    source: &super::PolicySource,
    values: &[String],
) {
    if !values.is_empty() {
        record_source(sources, rule_id, source);
    }
}

fn record_source(
    sources: &mut BTreeMap<String, std::collections::BTreeSet<super::PolicySource>>,
    rule_id: &str,
    source: &super::PolicySource,
) {
    sources
        .entry(rule_id.to_string())
        .or_default()
        .insert(source.clone());
}

fn effective_rule(
    sources: &BTreeMap<String, std::collections::BTreeSet<super::PolicySource>>,
    rule_id: &str,
    effective_value: super::EffectiveRuleValue,
) -> super::EffectiveRule {
    super::EffectiveRule {
        rule_id: rule_id.to_string(),
        effective_value: redact_effective_value(effective_value),
        sources: sources
            .get(rule_id)
            .map(|sources| sources.iter().cloned().collect())
            .unwrap_or_default(),
    }
}

fn redact_effective_value(value: super::EffectiveRuleValue) -> super::EffectiveRuleValue {
    match value {
        super::EffectiveRuleValue::StringSet { values } => super::EffectiveRuleValue::StringSet {
            values: values.map(|values| {
                values
                    .iter()
                    .map(|value| super::redact_policy_text(value))
                    .collect()
            }),
        },
        super::EffectiveRuleValue::Destinations { values } => {
            let reserved_agents = values.keys().cloned().collect();
            let mut used_agents = BTreeSet::new();
            super::EffectiveRuleValue::Destinations {
                values: values
                    .into_iter()
                    .map(|(agent, targets)| {
                        let agent =
                            redact_map_key(&agent, "agent", &reserved_agents, &mut used_agents);
                        let reserved_targets = targets.keys().cloned().collect();
                        let mut used_targets = BTreeSet::new();
                        (
                            agent,
                            targets
                                .into_iter()
                                .map(|(target, destination)| {
                                    let target = redact_map_key(
                                        &target,
                                        "target",
                                        &reserved_targets,
                                        &mut used_targets,
                                    );
                                    (target, super::redact_policy_text(&destination))
                                })
                                .collect(),
                        )
                    })
                    .collect(),
            }
        }
        other => other,
    }
}

fn redact_map_key(
    key: &str,
    kind: &str,
    reserved: &BTreeSet<String>,
    used: &mut BTreeSet<String>,
) -> String {
    if super::redact_policy_text(key) == key {
        used.insert(key.to_string());
        return key.to_string();
    }

    let mut index = 0;
    loop {
        let candidate = format!("<redacted-{kind}-{index}>");
        if !reserved.contains(&candidate) && used.insert(candidate.clone()) {
            return candidate;
        }
        index += 1;
    }
}

fn push_string_set_rule(
    effective_rules: &mut Vec<super::EffectiveRule>,
    sources: &BTreeMap<String, std::collections::BTreeSet<super::PolicySource>>,
    rule_id: &str,
    values: Option<Vec<String>>,
) {
    effective_rules.push(effective_rule(
        sources,
        rule_id,
        super::EffectiveRuleValue::StringSet { values },
    ));
}

impl Resolver<'_> {
    fn resolve_parent(&mut self, reference: &ParentPolicyReference) -> Result<()> {
        let name = &reference.name;
        ensure!(
            !self.visiting.iter().any(|visiting| visiting == name),
            "Policy inheritance cycle detected"
        );
        if let Some(identity) = self.resolved.get(name) {
            ensure!(
                identity.version == reference.version && identity.sha256 == reference.sha256,
                "Conflicting parent policy pins"
            );
            return Ok(());
        }
        ensure!(
            self.visiting.len() < MAX_POLICY_DEPTH,
            "Policy inheritance exceeds the maximum depth"
        );

        let (pack, bytes) = super::load_policy_with_bytes(self.policies_dir, name)
            .with_context(|| format!("Cannot load parent policy '{name}'"))?;
        ensure!(
            pack.schema_version == 3,
            "Inherited parent policy must use schema version 3"
        );
        ensure!(pack.enabled, "Inherited parent policy is disabled");
        let version = pack
            .pack_version
            .clone()
            .context("Inherited parent policy has no content version")?;
        let sha256 = sha256_hex(&bytes);

        self.visiting.push(name.clone());
        let mut parents = pack.extends.clone().unwrap_or_default();
        parents.sort_by(|left, right| left.name.cmp(&right.name));
        for parent in &parents {
            self.resolve_parent(parent)?;
        }
        self.visiting.pop();

        ensure!(
            version == reference.version,
            "Pinned parent policy version does not match"
        );
        ensure!(
            sha256 == reference.sha256,
            "Pinned parent policy SHA-256 does not match"
        );
        self.resolved
            .insert(name.clone(), ResolvedIdentity { version, sha256 });
        self.layers.push(ResolvedLayer {
            name: name.clone(),
            pack,
        });
        Ok(())
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
