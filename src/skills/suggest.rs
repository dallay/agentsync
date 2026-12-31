use crate::skills::catalog::{
    CatalogSkillMetadata, ResolvedSkillCatalog, load_catalog, recommend_skills,
};
use crate::skills::detect::{CatalogDrivenDetector, ContentCache, RepoDetector};
use crate::skills::install::blocking_fetch_and_install_skill;
use crate::skills::provider::{Provider, SkillsShProvider};
use crate::skills::registry::{
    InstalledSkillState, SkillEntry, read_installed_skill_states, update_registry_entries,
};
use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

/// Default maximum number of skills installed concurrently during a batch suggestion install.
pub const DEFAULT_BATCH_INSTALL_CONCURRENCY: usize = 4;

/// Identifies a technology detected in a project repository.
///
/// This is an open newtype over `String`, allowing any catalog-defined technology
/// to be represented without requiring code changes. Well-known technology IDs
/// from the original hardcoded set are available as `&str` constants.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TechnologyId(String);

impl TechnologyId {
    pub const RUST: &str = "rust";
    pub const NODE_TYPESCRIPT: &str = "node_typescript";
    pub const ASTRO: &str = "astro";
    pub const GITHUB_ACTIONS: &str = "github_actions";
    pub const DOCKER: &str = "docker";
    pub const MAKE: &str = "make";
    pub const PYTHON: &str = "python";

    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }
}

impl AsRef<str> for TechnologyId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TechnologyId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectionConfidence {
    Low,
    Medium,
    High,
}

impl DetectionConfidence {
    pub fn as_human_label(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub fn from_catalog_key(value: &str) -> Option<Self> {
        match value {
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DetectionEvidence {
    pub marker: String,
    pub path: PathBuf,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TechnologyDetection {
    pub technology: TechnologyId,
    pub confidence: DetectionConfidence,
    pub root_relative_paths: Vec<PathBuf>,
    pub evidence: Vec<DetectionEvidence>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillSuggestion {
    pub skill_id: String,
    pub provider_skill_id: String,
    pub title: String,
    pub summary: String,
    legacy_local_skill_ids: Vec<String>,
    pub reasons: Vec<String>,
    pub matched_technologies: Vec<TechnologyId>,
    pub installed: bool,
    pub installed_version: Option<String>,
    pub catalog_source: String,
}

impl SkillSuggestion {
    pub fn new(metadata: &CatalogSkillMetadata, catalog: &ResolvedSkillCatalog) -> Self {
        Self {
            skill_id: metadata.skill_id.clone(),
            provider_skill_id: metadata.provider_skill_id.clone(),
            title: metadata.title.clone(),
            summary: metadata.summary.clone(),
            legacy_local_skill_ids: Vec::new(),
            reasons: Vec::new(),
            matched_technologies: Vec::new(),
            installed: false,
            installed_version: None,
            catalog_source: format!("{}:{}", catalog.source_name(), catalog.metadata_version()),
        }
    }

    pub fn add_match(&mut self, detection: &TechnologyDetection, reason_template: &str) {
        if let Err(index) = self
            .matched_technologies
            .binary_search(&detection.technology)
        {
            self.matched_technologies
                .insert(index, detection.technology.clone());
        }

        let evidence = detection
            .evidence
            .first()
            .map(|evidence| evidence.path.display().to_string())
            .unwrap_or_else(|| detection.technology.to_string());
        let reason = reason_template
            .replace("{technology}", detection.technology.as_ref())
            .replace("{evidence}", &evidence);

        if let Err(index) = self.reasons.binary_search(&reason) {
            self.reasons.insert(index, reason);
        }
    }

    pub fn add_combo_match(&mut self, combo_name: &str, reason: &str) {
        if let Err(index) = self.reasons.binary_search_by(|r| r.as_str().cmp(reason)) {
            self.reasons.insert(index, reason.to_string());
        }
        // Combos don't add individual technologies — they represent combinations.
        // The reason string captures the combo name for display.
        let _ = combo_name;
    }

    pub(crate) fn with_legacy_local_skill_ids(mut self, legacy_local_skill_ids: &[String]) -> Self {
        self.legacy_local_skill_ids = legacy_local_skill_ids.to_vec();
        self
    }

    pub fn annotate_installed_state(&mut self, installed_skill: Option<&InstalledSkillState>) {
        if let Some(installed_skill) = installed_skill {
            self.installed = installed_skill.installed;
            self.installed_version = installed_skill.version.clone();
        } else {
            self.installed = false;
            self.installed_version = None;
        }
    }
}

fn installed_state_for_recommendation<'a>(
    installed_skill_states: &'a BTreeMap<String, InstalledSkillState>,
    recommendation: &SkillSuggestion,
) -> Option<&'a InstalledSkillState> {
    std::iter::once(recommendation.skill_id.as_str())
        .chain(
            recommendation
                .legacy_local_skill_ids
                .iter()
                .map(std::string::String::as_str),
        )
        .find_map(|skill_id| installed_skill_states.get(skill_id))
}

fn installed_skill_path_exists(target_root: &Path, recommendation: &SkillSuggestion) -> bool {
    std::iter::once(recommendation.skill_id.as_str())
        .chain(
            recommendation
                .legacy_local_skill_ids
                .iter()
                .map(std::string::String::as_str),
        )
        .any(|skill_id| target_root.join(skill_id).symlink_metadata().is_ok())
}

fn recommendation_is_already_installed(
    target_root: &Path,
    recommendation: &SkillSuggestion,
) -> bool {
    installed_skill_path_exists(target_root, recommendation)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SuggestSummary {
    pub detected_count: usize,
    pub recommended_count: usize,
    pub installable_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestResponse {
    pub detections: Vec<TechnologyDetection>,
    pub recommendations: Vec<SkillSuggestion>,
    pub summary: SuggestSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SuggestJsonResponse {
    pub detections: Vec<SuggestJsonDetection>,
    pub recommendations: Vec<SuggestJsonRecommendation>,
    pub summary: SuggestSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SuggestJsonDetection {
    pub technology: TechnologyId,
    pub confidence: DetectionConfidence,
    pub evidence: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SuggestJsonRecommendation {
    pub skill_id: String,
    pub provider_skill_id: String,
    pub matched_technologies: Vec<TechnologyId>,
    pub reasons: Vec<String>,
    pub installed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestInstallMode {
    Interactive,
    InstallAll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestInstallStatus {
    Installed,
    AlreadyInstalled,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestInstallPhase {
    Resolve,
    Install,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuggestInstallProgressEvent {
    Resolving {
        skill_id: String,
    },
    Installing {
        skill_id: String,
    },
    SkippedAlreadyInstalled {
        skill_id: String,
    },
    Installed {
        skill_id: String,
    },
    Failed {
        skill_id: String,
        phase: SuggestInstallPhase,
        message: String,
    },
}

pub trait SuggestInstallProgressReporter {
    fn on_event(&mut self, event: SuggestInstallProgressEvent);
}

#[derive(Debug, Default, Clone, Copy)]
struct NoopSuggestInstallProgressReporter;

impl SuggestInstallProgressReporter for NoopSuggestInstallProgressReporter {
    fn on_event(&mut self, _event: SuggestInstallProgressEvent) {}
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SuggestInstallResult {
    pub skill_id: String,
    pub provider_skill_id: String,
    pub status: SuggestInstallStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SuggestInstallJsonResponse {
    #[serde(flatten)]
    pub suggest: SuggestJsonResponse,
    pub mode: SuggestInstallMode,
    pub selected_skill_ids: Vec<String>,
    pub results: Vec<SuggestInstallResult>,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SuggestionService;

impl SuggestionService {
    pub fn suggest(&self, project_root: &Path) -> Result<SuggestResponse> {
        let provider = SkillsShProvider;
        let catalog = load_catalog(Some(&provider))?;

        let mut cache = ContentCache::new();
        let detector = CatalogDrivenDetector::new(&catalog)?;
        let detections = detector.detect(project_root, &mut cache)?;

        self.build_response(project_root, &catalog, detections)
    }

    pub fn suggest_with<D: RepoDetector>(
        &self,
        project_root: &Path,
        detector: &D,
        provider: Option<&dyn Provider>,
    ) -> Result<SuggestResponse> {
        let catalog = load_catalog(provider)?;
        let mut cache = ContentCache::new();
        let detections = detector.detect(project_root, &mut cache)?;
        self.build_response(project_root, &catalog, detections)
    }

    fn build_response(
        &self,
        project_root: &Path,
        catalog: &ResolvedSkillCatalog,
        detections: Vec<TechnologyDetection>,
    ) -> Result<SuggestResponse> {
        let target_root = project_root.join(".agents").join("skills");
        let installed_skill_states =
            read_installed_skill_states(&target_root.join("registry.json"))?;

        let mut recommendations = recommend_skills(catalog, &detections);
        for recommendation in &mut recommendations {
            if installed_skill_path_exists(&target_root, recommendation) {
                recommendation.annotate_installed_state(installed_state_for_recommendation(
                    &installed_skill_states,
                    recommendation,
                ));
                recommendation.installed = true;
            } else {
                recommendation.annotate_installed_state(None);
            }
        }

        let summary = SuggestSummary {
            detected_count: detections.len(),
            recommended_count: recommendations.len(),
            installable_count: recommendations
                .iter()
                .filter(|suggestion| !suggestion.installed)
                .count(),
        };

        Ok(SuggestResponse {
            detections,
            recommendations,
            summary,
        })
    }

    pub fn install_all(
        &self,
        project_root: &Path,
        response: &SuggestResponse,
    ) -> Result<SuggestInstallJsonResponse> {
        let provider = SkillsShProvider;
        self.install_all_with(project_root, response, &provider)
    }

    pub fn install_all_with(
        &self,
        project_root: &Path,
        response: &SuggestResponse,
        provider: &dyn Provider,
    ) -> Result<SuggestInstallJsonResponse> {
        let mut reporter = NoopSuggestInstallProgressReporter;
        self.install_all_with_reporter(project_root, response, provider, &mut reporter)
    }

    pub fn install_all_with_reporter<R>(
        &self,
        project_root: &Path,
        response: &SuggestResponse,
        provider: &dyn Provider,
        reporter: &mut R,
    ) -> Result<SuggestInstallJsonResponse>
    where
        R: SuggestInstallProgressReporter,
    {
        let selected_skill_ids = response
            .recommendations
            .iter()
            .map(|recommendation| recommendation.skill_id.clone())
            .collect::<Vec<_>>();

        self.install_selected_with_reporter(
            project_root,
            response,
            provider,
            SuggestInstallMode::InstallAll,
            &selected_skill_ids,
            reporter,
            |skill_id, source, target_root| {
                blocking_fetch_and_install_skill(skill_id, source, target_root)
                    .map_err(|error| anyhow!(error))
            },
        )
    }

    pub fn install_selected_with<F>(
        &self,
        project_root: &Path,
        response: &SuggestResponse,
        provider: &dyn Provider,
        mode: SuggestInstallMode,
        selected_skill_ids: &[String],
        install_fn: F,
    ) -> Result<SuggestInstallJsonResponse>
    where
        F: FnMut(&str, &str, &Path) -> Result<()>,
    {
        let mut reporter = NoopSuggestInstallProgressReporter;
        self.install_selected_with_reporter(
            project_root,
            response,
            provider,
            mode,
            selected_skill_ids,
            &mut reporter,
            install_fn,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn install_selected_with_reporter<F, R>(
        &self,
        project_root: &Path,
        response: &SuggestResponse,
        provider: &dyn Provider,
        mode: SuggestInstallMode,
        selected_skill_ids: &[String],
        reporter: &mut R,
        mut install_fn: F,
    ) -> Result<SuggestInstallJsonResponse>
    where
        F: FnMut(&str, &str, &Path) -> Result<()>,
        R: SuggestInstallProgressReporter,
    {
        let selected_skill_ids = dedupe_preserve_order(selected_skill_ids);
        let recommendation_map = response
            .recommendations
            .iter()
            .map(|recommendation| (recommendation.skill_id.as_str(), recommendation))
            .collect::<BTreeMap<_, _>>();

        for skill_id in &selected_skill_ids {
            if !recommendation_map.contains_key(skill_id.as_str()) {
                bail!("requested skill is not part of the current recommendation set: {skill_id}");
            }
        }

        let target_root = crate::skills::paths::validate_skill_target_root(project_root)?;
        std::fs::create_dir_all(&target_root)?;
        let registry_path = target_root.join("registry.json");
        let mut installed_state = read_installed_skill_states(&registry_path)?;

        let mut results = Vec::new();

        // Iterate over selected_skill_ids in order to preserve user order
        for skill_id in &selected_skill_ids {
            // Get the recommendation from the map (already validated above)
            let recommendation = recommendation_map
                .get(skill_id.as_str())
                .expect("skill_id should be in recommendation_map - this is a bug");

            if recommendation_is_already_installed(&target_root, recommendation) {
                reporter.on_event(SuggestInstallProgressEvent::SkippedAlreadyInstalled {
                    skill_id: recommendation.skill_id.clone(),
                });
                results.push(SuggestInstallResult {
                    skill_id: recommendation.skill_id.clone(),
                    provider_skill_id: recommendation.provider_skill_id.clone(),
                    status: SuggestInstallStatus::AlreadyInstalled,
                    error_message: None,
                });
                continue;
            }

            reporter.on_event(SuggestInstallProgressEvent::Resolving {
                skill_id: recommendation.skill_id.clone(),
            });
            match provider.resolve(&recommendation.provider_skill_id) {
                Ok(resolved) => {
                    reporter.on_event(SuggestInstallProgressEvent::Installing {
                        skill_id: recommendation.skill_id.clone(),
                    });
                    match install_fn(
                        &recommendation.skill_id,
                        &resolved.download_url,
                        &target_root,
                    ) {
                        Ok(()) => {
                            installed_state.insert(
                                recommendation.skill_id.clone(),
                                InstalledSkillState {
                                    installed: true,
                                    version: None,
                                },
                            );
                            reporter.on_event(SuggestInstallProgressEvent::Installed {
                                skill_id: recommendation.skill_id.clone(),
                            });
                            results.push(SuggestInstallResult {
                                skill_id: recommendation.skill_id.clone(),
                                provider_skill_id: recommendation.provider_skill_id.clone(),
                                status: SuggestInstallStatus::Installed,
                                error_message: None,
                            });
                        }
                        Err(error) => {
                            let message = error.to_string();
                            reporter.on_event(SuggestInstallProgressEvent::Failed {
                                skill_id: recommendation.skill_id.clone(),
                                phase: SuggestInstallPhase::Install,
                                message: message.clone(),
                            });
                            results.push(SuggestInstallResult {
                                skill_id: recommendation.skill_id.clone(),
                                provider_skill_id: recommendation.provider_skill_id.clone(),
                                status: SuggestInstallStatus::Failed,
                                error_message: Some(message),
                            });
                        }
                    }
                }
                Err(error) => {
                    let message = error.to_string();
                    reporter.on_event(SuggestInstallProgressEvent::Failed {
                        skill_id: recommendation.skill_id.clone(),
                        phase: SuggestInstallPhase::Resolve,
                        message: message.clone(),
                    });
                    results.push(SuggestInstallResult {
                        skill_id: recommendation.skill_id.clone(),
                        provider_skill_id: recommendation.provider_skill_id.clone(),
                        status: SuggestInstallStatus::Failed,
                        error_message: Some(message),
                    });
                }
            }
        }

        let mut suggest = response.to_json_response();
        for recommendation in &mut suggest.recommendations {
            if results.iter().any(|result| {
                result.skill_id == recommendation.skill_id
                    && matches!(
                        result.status,
                        SuggestInstallStatus::Installed | SuggestInstallStatus::AlreadyInstalled
                    )
            }) {
                recommendation.installed = true;
            }
        }
        suggest.summary.installable_count = suggest
            .recommendations
            .iter()
            .filter(|recommendation| !recommendation.installed)
            .count();

        Ok(SuggestInstallJsonResponse {
            suggest,
            mode,
            selected_skill_ids,
            results,
        })
    }

    /// Install selected skills with bounded concurrency, forwarding progress events to `reporter`
    /// on the caller thread, preserving original `selected_skill_ids` order in `results`, and
    /// committing any returned [`SkillEntry`] records to `registry.json` once on completion.
    #[allow(clippy::too_many_arguments)]
    pub fn install_selected_concurrent_with_reporter<F, R>(
        &self,
        project_root: &Path,
        response: &SuggestResponse,
        provider: &(dyn Provider + Sync),
        mode: SuggestInstallMode,
        selected_skill_ids: &[String],
        max_concurrency: usize,
        reporter: &mut R,
        install_fn: F,
    ) -> Result<SuggestInstallJsonResponse>
    where
        F: Fn(&str, &str, &Path) -> Result<Option<SkillEntry>> + Sync,
        R: SuggestInstallProgressReporter,
    {
        enum WorkerMessage {
            Progress(SuggestInstallProgressEvent),
            Finished {
                index: usize,
                result: SuggestInstallResult,
                registry_entry: Option<(String, Box<SkillEntry>)>,
            },
        }

        let selected_skill_ids = dedupe_preserve_order(selected_skill_ids);
        let recommendation_map = response
            .recommendations
            .iter()
            .map(|recommendation| (recommendation.skill_id.as_str(), recommendation))
            .collect::<BTreeMap<_, _>>();

        for skill_id in &selected_skill_ids {
            if !recommendation_map.contains_key(skill_id.as_str()) {
                bail!("requested skill is not part of the current recommendation set: {skill_id}");
            }
        }

        let target_root = crate::skills::paths::validate_skill_target_root(project_root)?;
        std::fs::create_dir_all(&target_root)?;
        let registry_path = target_root.join("registry.json");

        let mut results: Vec<Option<SuggestInstallResult>> = vec![None; selected_skill_ids.len()];
        let mut registry_entries: Vec<Option<(String, SkillEntry)>> =
            vec![None; selected_skill_ids.len()];
        let mut pending: Vec<(usize, &SkillSuggestion)> = Vec::new();

        for (index, skill_id) in selected_skill_ids.iter().enumerate() {
            let recommendation = recommendation_map
                .get(skill_id.as_str())
                .expect("skill_id should be in recommendation_map - this is a bug");

            if recommendation_is_already_installed(&target_root, recommendation) {
                reporter.on_event(SuggestInstallProgressEvent::SkippedAlreadyInstalled {
                    skill_id: recommendation.skill_id.clone(),
                });
                results[index] = Some(SuggestInstallResult {
                    skill_id: recommendation.skill_id.clone(),
                    provider_skill_id: recommendation.provider_skill_id.clone(),
                    status: SuggestInstallStatus::AlreadyInstalled,
                    error_message: None,
                });
            } else {
                pending.push((index, recommendation));
            }
        }

        if !pending.is_empty() {
            let worker_count = max_concurrency.max(1).min(pending.len());
            let next_pos = AtomicUsize::new(0);
            let (tx, rx) = mpsc::channel::<WorkerMessage>();

            std::thread::scope(|scope| {
                for _ in 0..worker_count {
                    let tx = tx.clone();
                    let pending_ref = &pending;
                    let next_pos_ref = &next_pos;
                    let target_root_ref = &target_root;
                    let install_fn_ref = &install_fn;

                    scope.spawn(move || {
                        loop {
                            let pos = next_pos_ref.fetch_add(1, Ordering::Relaxed);
                            let Some(&(index, recommendation)) = pending_ref.get(pos) else {
                                break;
                            };

                            let _ = tx.send(WorkerMessage::Progress(
                                SuggestInstallProgressEvent::Resolving {
                                    skill_id: recommendation.skill_id.clone(),
                                },
                            ));

                            match provider.resolve(&recommendation.provider_skill_id) {
                                Ok(resolved) => {
                                    let _ = tx.send(WorkerMessage::Progress(
                                        SuggestInstallProgressEvent::Installing {
                                            skill_id: recommendation.skill_id.clone(),
                                        },
                                    ));
                                    match install_fn_ref(
                                        &recommendation.skill_id,
                                        &resolved.download_url,
                                        target_root_ref,
                                    ) {
                                        Ok(maybe_entry) => {
                                            let _ = tx.send(WorkerMessage::Progress(
                                                SuggestInstallProgressEvent::Installed {
                                                    skill_id: recommendation.skill_id.clone(),
                                                },
                                            ));
                                            let _ = tx.send(WorkerMessage::Finished {
                                                index,
                                                result: SuggestInstallResult {
                                                    skill_id: recommendation.skill_id.clone(),
                                                    provider_skill_id: recommendation
                                                        .provider_skill_id
                                                        .clone(),
                                                    status: SuggestInstallStatus::Installed,
                                                    error_message: None,
                                                },
                                                registry_entry: maybe_entry.map(|entry| {
                                                    (
                                                        recommendation.skill_id.clone(),
                                                        Box::new(entry),
                                                    )
                                                }),
                                            });
                                        }
                                        Err(error) => {
                                            let message = error.to_string();
                                            let _ = tx.send(WorkerMessage::Progress(
                                                SuggestInstallProgressEvent::Failed {
                                                    skill_id: recommendation.skill_id.clone(),
                                                    phase: SuggestInstallPhase::Install,
                                                    message: message.clone(),
                                                },
                                            ));
                                            let _ = tx.send(WorkerMessage::Finished {
                                                index,
                                                result: SuggestInstallResult {
                                                    skill_id: recommendation.skill_id.clone(),
                                                    provider_skill_id: recommendation
                                                        .provider_skill_id
                                                        .clone(),
                                                    status: SuggestInstallStatus::Failed,
                                                    error_message: Some(message),
                                                },
                                                registry_entry: None,
                                            });
                                        }
                                    }
                                }
                                Err(error) => {
                                    let message = error.to_string();
                                    let _ = tx.send(WorkerMessage::Progress(
                                        SuggestInstallProgressEvent::Failed {
                                            skill_id: recommendation.skill_id.clone(),
                                            phase: SuggestInstallPhase::Resolve,
                                            message: message.clone(),
                                        },
                                    ));
                                    let _ = tx.send(WorkerMessage::Finished {
                                        index,
                                        result: SuggestInstallResult {
                                            skill_id: recommendation.skill_id.clone(),
                                            provider_skill_id: recommendation
                                                .provider_skill_id
                                                .clone(),
                                            status: SuggestInstallStatus::Failed,
                                            error_message: Some(message),
                                        },
                                        registry_entry: None,
                                    });
                                }
                            }
                        }
                    });
                }

                // Drop the original sender so `rx` terminates once all workers exit.
                drop(tx);

                for message in rx {
                    match message {
                        WorkerMessage::Progress(event) => reporter.on_event(event),
                        WorkerMessage::Finished {
                            index,
                            result,
                            registry_entry,
                        } => {
                            results[index] = Some(result);
                            registry_entries[index] =
                                registry_entry.map(|(skill_id, entry)| (skill_id, *entry));
                        }
                    }
                }
            });
        }

        let entries_to_commit: Vec<(String, SkillEntry)> =
            registry_entries.into_iter().flatten().collect();
        if !entries_to_commit.is_empty() {
            update_registry_entries(&registry_path, entries_to_commit)?;
        }

        let results: Vec<SuggestInstallResult> = results
            .into_iter()
            .map(|result| {
                result.expect("every selected skill should produce a SuggestInstallResult")
            })
            .collect();

        let mut suggest = response.to_json_response();
        for recommendation in &mut suggest.recommendations {
            if results.iter().any(|result| {
                result.skill_id == recommendation.skill_id
                    && matches!(
                        result.status,
                        SuggestInstallStatus::Installed | SuggestInstallStatus::AlreadyInstalled
                    )
            }) {
                recommendation.installed = true;
            }
        }
        suggest.summary.installable_count = suggest
            .recommendations
            .iter()
            .filter(|recommendation| !recommendation.installed)
            .count();

        Ok(SuggestInstallJsonResponse {
            suggest,
            mode,
            selected_skill_ids,
            results,
        })
    }
}

impl SuggestResponse {
    pub fn to_json_response(&self) -> SuggestJsonResponse {
        SuggestJsonResponse {
            detections: self
                .detections
                .iter()
                .map(|detection| SuggestJsonDetection {
                    technology: detection.technology.clone(),
                    confidence: detection.confidence,
                    evidence: detection
                        .evidence
                        .iter()
                        .map(|evidence| evidence.path.display().to_string())
                        .collect(),
                })
                .collect(),
            recommendations: self
                .recommendations
                .iter()
                .map(|recommendation| SuggestJsonRecommendation {
                    skill_id: recommendation.skill_id.clone(),
                    provider_skill_id: recommendation.provider_skill_id.clone(),
                    matched_technologies: recommendation.matched_technologies.clone(),
                    reasons: recommendation.reasons.clone(),
                    installed: recommendation.installed,
                })
                .collect(),
            summary: self.summary.clone(),
        }
    }

    pub fn render_human(&self) -> String {
        let mut lines = Vec::<String>::new();

        if self.detections.is_empty() {
            lines.push("Detected technologies: none".to_string());
        } else {
            lines.push("Detected technologies:".to_string());
            for detection in &self.detections {
                let evidence = detection
                    .evidence
                    .iter()
                    .map(|evidence| evidence.path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                lines.push(format!(
                    "- {} ({}): {}",
                    detection.technology, detection.confidence, evidence
                ));
            }
        }

        if self.recommendations.is_empty() {
            lines.push("Recommended skills: none".to_string());
        } else {
            lines.push("Recommended skills:".to_string());
            for recommendation in &self.recommendations {
                let installed = if recommendation.installed {
                    match recommendation.installed_version.as_deref() {
                        Some(version) => format!("installed ({version})"),
                        None => "installed".to_string(),
                    }
                } else {
                    "not installed".to_string()
                };

                lines.push(format!(
                    "- {} — {} [{}]",
                    recommendation.skill_id, recommendation.title, installed
                ));
                lines.push(format!("  {}", recommendation.summary));
                for reason in &recommendation.reasons {
                    lines.push(format!("  reason: {}", reason));
                }
            }
        }

        lines.push(format!(
            "Summary: {} detected, {} recommended, {} installable",
            self.summary.detected_count,
            self.summary.recommended_count,
            self.summary.installable_count
        ));

        lines.join("\n")
    }

    pub fn installable_recommendations(&self) -> Vec<&SkillSuggestion> {
        self.recommendations
            .iter()
            .filter(|recommendation| !recommendation.installed)
            .collect()
    }
}

impl SuggestInstallJsonResponse {
    pub fn render_human(&self) -> String {
        let mut lines = Vec::new();

        render_detections_section(&self.suggest.detections, &mut lines);
        render_recommendations_section(&self.suggest.recommendations, &mut lines);

        lines.push(format!(
            "Summary: {} detected, {} recommended, {} installable",
            self.suggest.summary.detected_count,
            self.suggest.summary.recommended_count,
            self.suggest.summary.installable_count
        ));
        lines.push(format!("Install mode: {}", self.mode.as_human_label()));

        render_selected_skills_section(&self.selected_skill_ids, &mut lines);
        render_install_results_section(&self.results, &mut lines);

        lines.join("\n")
    }
}

fn render_detections_section(detections: &[SuggestJsonDetection], lines: &mut Vec<String>) {
    if detections.is_empty() {
        lines.push("Detected technologies: none".to_string());
    } else {
        lines.push("Detected technologies:".to_string());
        for detection in detections {
            lines.push(format!(
                "- {} ({}): {}",
                detection.technology,
                detection.confidence,
                detection.evidence.join(", ")
            ));
        }
    }
}

fn render_recommendations_section(
    recommendations: &[SuggestJsonRecommendation],
    lines: &mut Vec<String>,
) {
    if recommendations.is_empty() {
        lines.push("Recommended skills: none".to_string());
    } else {
        lines.push("Recommended skills:".to_string());
        for recommendation in recommendations {
            let installed = if recommendation.installed {
                "installed"
            } else {
                "not installed"
            };
            lines.push(format!("- {} [{}]", recommendation.skill_id, installed));
            for reason in &recommendation.reasons {
                lines.push(format!("  reason: {}", reason));
            }
        }
    }
}

fn render_selected_skills_section(selected_skill_ids: &[String], lines: &mut Vec<String>) {
    if selected_skill_ids.is_empty() {
        lines.push("Selected skills: none".to_string());
    } else {
        lines.push(format!(
            "Selected skills: {}",
            selected_skill_ids.join(", ")
        ));
    }
}

fn render_install_results_section(results: &[SuggestInstallResult], lines: &mut Vec<String>) {
    if results.is_empty() {
        lines.push("Install results: none".to_string());
    } else {
        lines.push("Install results:".to_string());
        for result in results {
            let mut line = format!("- {}: {}", result.skill_id, result.status.as_human_label());
            if let Some(error_message) = &result.error_message {
                line.push_str(&format!(" ({error_message})"));
            }
            lines.push(line);
        }
    }
}

pub fn annotate_recommendations(
    recommendations: &mut [SkillSuggestion],
    installed_skill_states: &BTreeMap<String, InstalledSkillState>,
) {
    for recommendation in recommendations {
        recommendation
            .annotate_installed_state(installed_skill_states.get(&recommendation.skill_id));
    }
}

impl SuggestInstallMode {
    fn as_human_label(self) -> &'static str {
        match self {
            Self::Interactive => "interactive",
            Self::InstallAll => "install-all",
        }
    }
}

impl SuggestInstallStatus {
    fn as_human_label(self) -> &'static str {
        match self {
            Self::Installed => "installed",
            Self::AlreadyInstalled => "already installed",
            Self::Failed => "failed",
        }
    }
}

fn dedupe_preserve_order(skill_ids: &[String]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut unique = Vec::new();

    for skill_id in skill_ids {
        if seen.insert(skill_id.as_str()) {
            unique.push(skill_id.clone());
        }
    }

    unique
}

impl fmt::Display for DetectionConfidence {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_human_label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FailingProvider;

    impl Provider for FailingProvider {
        fn manifest(&self) -> Result<String> {
            bail!("manifest should not be requested")
        }

        fn resolve(&self, _id: &str) -> Result<crate::skills::provider::SkillInstallInfo> {
            bail!("existing skill paths should skip provider resolution")
        }
    }

    #[derive(Default)]
    struct RecordingReporter {
        events: Vec<SuggestInstallProgressEvent>,
    }

    impl SuggestInstallProgressReporter for RecordingReporter {
        fn on_event(&mut self, event: SuggestInstallProgressEvent) {
            self.events.push(event);
        }
    }

    fn test_suggestion(skill_id: &str) -> SkillSuggestion {
        SkillSuggestion {
            skill_id: skill_id.to_string(),
            provider_skill_id: format!("provider/{skill_id}"),
            title: skill_id.to_string(),
            summary: format!("summary for {skill_id}"),
            legacy_local_skill_ids: Vec::new(),
            reasons: vec!["test reason".to_string()],
            matched_technologies: vec![TechnologyId::new("rust")],
            installed: false,
            installed_version: None,
            catalog_source: "test:v1".to_string(),
        }
    }

    fn test_response(skill_id: &str) -> SuggestResponse {
        SuggestResponse {
            detections: Vec::new(),
            recommendations: vec![test_suggestion(skill_id)],
            summary: SuggestSummary {
                detected_count: 0,
                recommended_count: 1,
                installable_count: 1,
            },
        }
    }

    #[test]
    fn recommendation_installed_check_ignores_registry_without_skill_path() {
        let temp = tempfile::tempdir().unwrap();
        let recommendation = test_suggestion("accessibility");
        let mut installed_state = BTreeMap::new();
        installed_state.insert(
            "accessibility".to_string(),
            InstalledSkillState {
                installed: true,
                version: Some("1.0.0".to_string()),
            },
        );

        assert!(installed_state_for_recommendation(&installed_state, &recommendation).is_some());
        assert!(!recommendation_is_already_installed(
            &temp.path().join(".agents").join("skills"),
            &recommendation
        ));
    }

    #[test]
    fn install_selected_treats_existing_skill_path_as_already_installed() {
        let temp = tempfile::tempdir().unwrap();
        let target_root = temp.path().join(".agents").join("skills");
        std::fs::create_dir_all(target_root.join("accessibility")).unwrap();

        let service = SuggestionService;
        let response = test_response("accessibility");
        let provider = FailingProvider;
        let mut reporter = RecordingReporter::default();
        let mut install_called = false;

        let result = service
            .install_selected_with_reporter(
                temp.path(),
                &response,
                &provider,
                SuggestInstallMode::Interactive,
                &["accessibility".to_string()],
                &mut reporter,
                |_skill_id, _source, _target_root| {
                    install_called = true;
                    Ok(())
                },
            )
            .unwrap();

        assert!(!install_called);
        assert_eq!(result.results.len(), 1);
        assert_eq!(
            result.results[0].status,
            SuggestInstallStatus::AlreadyInstalled
        );
        assert!(matches!(
            reporter.events.as_slice(),
            [SuggestInstallProgressEvent::SkippedAlreadyInstalled { skill_id }] if skill_id == "accessibility"
        ));
    }

    // --- render helpers coverage ---

    #[test]
    fn render_detections_section_empty() {
        let mut lines = Vec::new();
        render_detections_section(&[], &mut lines);
        assert_eq!(lines, vec!["Detected technologies: none"]);
    }

    #[test]
    fn render_detections_section_with_entries() {
        let detections = vec![
            SuggestJsonDetection {
                technology: TechnologyId::new("rust"),
                confidence: DetectionConfidence::High,
                evidence: vec!["Cargo.toml".to_string()],
            },
            SuggestJsonDetection {
                technology: TechnologyId::new("python"),
                confidence: DetectionConfidence::Medium,
                evidence: vec!["setup.py".to_string(), "requirements.txt".to_string()],
            },
        ];
        let mut lines = Vec::new();
        render_detections_section(&detections, &mut lines);
        assert!(lines[0].contains("Detected technologies:"));
        assert!(lines[1].contains("rust"));
        assert!(lines[1].contains("high"));
        assert!(lines[1].contains("Cargo.toml"));
        assert!(lines[2].contains("python"));
        assert!(lines[2].contains("setup.py, requirements.txt"));
    }

    #[test]
    fn render_recommendations_section_empty() {
        let mut lines = Vec::new();
        render_recommendations_section(&[], &mut lines);
        assert_eq!(lines, vec!["Recommended skills: none"]);
    }

    #[test]
    fn render_recommendations_section_with_entries() {
        let recs = vec![SuggestJsonRecommendation {
            skill_id: "rust-async".to_string(),
            provider_skill_id: "provider/rust-async".to_string(),
            matched_technologies: vec![TechnologyId::new("rust")],
            reasons: vec!["uses tokio".to_string()],
            installed: false,
        }];
        let mut lines = Vec::new();
        render_recommendations_section(&recs, &mut lines);
        assert!(lines[0].contains("Recommended skills:"));
        assert!(lines[1].contains("rust-async"));
        assert!(lines[1].contains("not installed"));
        assert!(lines[2].contains("reason: uses tokio"));
    }

    #[test]
    fn render_recommendations_section_installed() {
        let recs = vec![SuggestJsonRecommendation {
            skill_id: "docker".to_string(),
            provider_skill_id: "provider/docker".to_string(),
            matched_technologies: vec![],
            reasons: vec![],
            installed: true,
        }];
        let mut lines = Vec::new();
        render_recommendations_section(&recs, &mut lines);
        assert!(lines[1].contains("installed"));
        assert!(!lines[1].contains("not installed"));
    }

    #[test]
    fn render_selected_skills_section_empty() {
        let mut lines = Vec::new();
        render_selected_skills_section(&[], &mut lines);
        assert_eq!(lines, vec!["Selected skills: none"]);
    }

    #[test]
    fn render_selected_skills_section_with_entries() {
        let ids = vec!["foo".to_string(), "bar".to_string()];
        let mut lines = Vec::new();
        render_selected_skills_section(&ids, &mut lines);
        assert_eq!(lines, vec!["Selected skills: foo, bar"]);
    }

    #[test]
    fn render_install_results_section_empty() {
        let mut lines = Vec::new();
        render_install_results_section(&[], &mut lines);
        assert_eq!(lines, vec!["Install results: none"]);
    }

    #[test]
    fn render_install_results_section_with_entries() {
        let results = vec![
            SuggestInstallResult {
                skill_id: "a".to_string(),
                provider_skill_id: "p/a".to_string(),
                status: SuggestInstallStatus::Installed,
                error_message: None,
            },
            SuggestInstallResult {
                skill_id: "b".to_string(),
                provider_skill_id: "p/b".to_string(),
                status: SuggestInstallStatus::Failed,
                error_message: Some("network error".to_string()),
            },
        ];
        let mut lines = Vec::new();
        render_install_results_section(&results, &mut lines);
        assert!(lines[0].contains("Install results:"));
        assert!(lines[1].contains("a: installed"));
        assert!(lines[2].contains("b: failed"));
        assert!(lines[2].contains("network error"));
    }

    #[test]
    fn suggest_install_json_response_render_human_integrates_all_sections() {
        let response = SuggestInstallJsonResponse {
            suggest: SuggestJsonResponse {
                detections: vec![SuggestJsonDetection {
                    technology: TechnologyId::new("rust"),
                    confidence: DetectionConfidence::High,
                    evidence: vec!["Cargo.toml".to_string()],
                }],
                recommendations: vec![],
                summary: SuggestSummary {
                    detected_count: 1,
                    recommended_count: 0,
                    installable_count: 0,
                },
            },
            mode: SuggestInstallMode::InstallAll,
            selected_skill_ids: vec!["skill-a".to_string()],
            results: vec![SuggestInstallResult {
                skill_id: "skill-a".to_string(),
                provider_skill_id: "p/skill-a".to_string(),
                status: SuggestInstallStatus::Installed,
                error_message: None,
            }],
        };
        let output = response.render_human();
        assert!(output.contains("rust"));
        assert!(output.contains("install-all"));
        assert!(output.contains("Selected skills: skill-a"));
        assert!(output.contains("skill-a: installed"));
    }

    struct LocalFixtureProvider {
        sources: BTreeMap<String, PathBuf>,
    }

    impl Provider for LocalFixtureProvider {
        fn manifest(&self) -> Result<String> {
            Ok("fixture".to_string())
        }

        fn resolve(&self, id: &str) -> Result<crate::skills::provider::SkillInstallInfo> {
            let path = self
                .sources
                .get(id)
                .ok_or_else(|| anyhow!("unknown fixture skill: {id}"))?;
            Ok(crate::skills::provider::SkillInstallInfo {
                download_url: path.display().to_string(),
                format: "dir".to_string(),
            })
        }
    }

    #[test]
    fn install_selected_concurrent_preserves_order_and_updates_registry_once() {
        let project_root = tempfile::tempdir().unwrap();
        let fixture_root = tempfile::tempdir().unwrap();
        let skill_ids = ["skill-d", "skill-b", "skill-a", "skill-c"];

        let mut sources = BTreeMap::new();
        let mut recommendations = Vec::new();
        for skill_id in skill_ids {
            let skill_dir = fixture_root.path().join(skill_id);
            std::fs::create_dir_all(&skill_dir).unwrap();
            std::fs::write(
                skill_dir.join("SKILL.md"),
                format!("---\nname: {skill_id}\nversion: 1.0.0\n---\n"),
            )
            .unwrap();
            sources.insert(format!("provider/{skill_id}"), skill_dir);
            recommendations.push(test_suggestion(skill_id));
        }

        let response = SuggestResponse {
            detections: Vec::new(),
            recommendations,
            summary: SuggestSummary {
                detected_count: 0,
                recommended_count: skill_ids.len(),
                installable_count: skill_ids.len(),
            },
        };
        let provider = LocalFixtureProvider { sources };
        let selected: Vec<String> = skill_ids.iter().map(|id| (*id).to_string()).collect();

        let in_flight = AtomicUsize::new(0);
        let peak_in_flight = AtomicUsize::new(0);
        let mut reporter = RecordingReporter::default();

        let result = SuggestionService
            .install_selected_concurrent_with_reporter(
                project_root.path(),
                &response,
                &provider,
                SuggestInstallMode::InstallAll,
                &selected,
                DEFAULT_BATCH_INSTALL_CONCURRENCY,
                &mut reporter,
                |skill_id, source, target_root| {
                    let current = in_flight.fetch_add(1, Ordering::AcqRel) + 1;
                    peak_in_flight.fetch_max(current, Ordering::AcqRel);

                    // Stagger delays so later skills finish before earlier ones.
                    let delay_ms = match skill_id {
                        "skill-d" => 60,
                        "skill-b" => 40,
                        "skill-a" => 20,
                        _ => 5,
                    };
                    std::thread::sleep(std::time::Duration::from_millis(delay_ms));

                    let entry =
                        crate::skills::install::blocking_fetch_and_install_skill_deferred_registry(
                            skill_id,
                            source,
                            target_root,
                        )
                        .map_err(|error| anyhow!(error))?;

                    in_flight.fetch_sub(1, Ordering::AcqRel);
                    Ok(Some(entry))
                },
            )
            .unwrap();

        // Concurrency ran > 1 worker in parallel and respected the bound
        let peak = peak_in_flight.load(Ordering::Acquire);
        assert!(peak > 1, "expected concurrent installs, peak={peak}");
        assert!(peak <= DEFAULT_BATCH_INSTALL_CONCURRENCY);

        // Results preserve original selected_skill_ids order despite out-of-order completion
        let result_ids: Vec<&str> = result
            .results
            .iter()
            .map(|entry| entry.skill_id.as_str())
            .collect();
        assert_eq!(result_ids, skill_ids);
        assert!(
            result
                .results
                .iter()
                .all(|entry| entry.status == SuggestInstallStatus::Installed)
        );
        assert_eq!(result.suggest.summary.installable_count, 0);

        // Reporter received Installed event for every skill
        for skill_id in skill_ids {
            assert!(reporter.events.iter().any(|event| matches!(
                event,
                SuggestInstallProgressEvent::Installed { skill_id: id } if id == skill_id
            )));
        }

        // registry.json contains all 4 skills without concurrent overwrite loss
        let registry_path = project_root
            .path()
            .join(".agents")
            .join("skills")
            .join("registry.json");
        let registry = crate::skills::registry::read_registry(&registry_path).unwrap();
        let skills = registry.skills.unwrap();
        assert_eq!(skills.len(), skill_ids.len());
        for skill_id in skill_ids {
            assert!(
                skills.contains_key(skill_id),
                "missing {skill_id} in registry.json"
            );
            assert!(
                project_root
                    .path()
                    .join(".agents")
                    .join("skills")
                    .join(skill_id)
                    .join("SKILL.md")
                    .is_file()
            );
        }
    }
}
