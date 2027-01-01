use crate::output::{self, HumanFormatter, LabelKind, OutputMode};
use agentsync::diagnostics::{Diagnostic, DiagnosticReport, Severity};
use agentsync::skills::catalog::EmbeddedSkillCatalog;
use agentsync::skills::provider::{Provider, SkillsShProvider, resolve_catalog_install_source};
use agentsync::skills::registry;
use agentsync::skills::suggest::{
    SuggestInstallJsonResponse, SuggestInstallMode, SuggestInstallPhase,
    SuggestInstallProgressEvent, SuggestInstallProgressReporter, SuggestInstallStatus,
    SuggestResponse, SuggestionService,
};
use agentsync::skills::validation::{ValidationError, validate_skill};
use anyhow::{Context, Result};
use clap::{Args, Subcommand};
use dialoguer::{MultiSelect, theme::ColorfulTheme};
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::path::{Component, Path};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tracing::error;

fn with_skill_span<F>(operation: &'static str, skill_id: Option<&str>, f: F) -> Result<()>
where
    F: FnOnce() -> Result<()>,
{
    let span = match skill_id {
        Some(id) => {
            tracing::info_span!("agentsync", operation, skill_id = %id, outcome = tracing::field::Empty)
        }
        None => tracing::info_span!("agentsync", operation, outcome = tracing::field::Empty),
    };
    let result = span.in_scope(f);
    span.record("outcome", if result.is_ok() { "ok" } else { "error" });
    result
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SuggestInstallOutputMode {
    Json,
    HumanLine { use_color: bool },
    HumanLive { use_color: bool },
}

fn detect_suggest_install_output_mode(
    json: bool,
    stdout_is_tty: bool,
    no_color: Option<&str>,
    clicolor: Option<&str>,
    term: Option<&str>,
) -> SuggestInstallOutputMode {
    let base = output::detect_output_mode(json, stdout_is_tty, no_color, clicolor, term);
    match base {
        OutputMode::Json => SuggestInstallOutputMode::Json,
        OutputMode::Human { use_color } => {
            let term_is_dumb = term.is_some_and(|v| v.eq_ignore_ascii_case("dumb"));
            if stdout_is_tty && !term_is_dumb {
                SuggestInstallOutputMode::HumanLive { use_color }
            } else {
                SuggestInstallOutputMode::HumanLine { use_color }
            }
        }
    }
}

fn suggest_install_output_mode(json: bool) -> SuggestInstallOutputMode {
    detect_suggest_install_output_mode(
        json,
        std::io::stdout().is_terminal(),
        std::env::var("NO_COLOR").ok().as_deref(),
        std::env::var("CLICOLOR").ok().as_deref(),
        std::env::var("TERM").ok().as_deref(),
    )
}

struct SuggestInstallLineReporter {
    formatter: HumanFormatter,
}

impl SuggestInstallLineReporter {
    fn new(use_color: bool) -> Self {
        Self {
            formatter: HumanFormatter::new(use_color),
        }
    }

    fn print_status(&self, symbol: &str, label: &str, kind: LabelKind, body: &str) {
        println!(
            "{} {body}",
            self.formatter.format_label(symbol, label, kind)
        );
    }
}

impl SuggestInstallProgressReporter for SuggestInstallLineReporter {
    fn on_event(&mut self, event: SuggestInstallProgressEvent) {
        match event {
            SuggestInstallProgressEvent::Resolving { skill_id } => {
                self.print_status("…", "resolving", LabelKind::Info, &skill_id);
            }
            SuggestInstallProgressEvent::Installing { skill_id } => {
                self.print_status("↓", "installing", LabelKind::Info, &skill_id);
            }
            SuggestInstallProgressEvent::SkippedAlreadyInstalled { skill_id } => {
                self.print_status("○", "already installed", LabelKind::Warning, &skill_id);
            }
            SuggestInstallProgressEvent::Installed { skill_id } => {
                self.print_status("✔", "installed", LabelKind::Success, &skill_id);
            }
            SuggestInstallProgressEvent::Failed {
                skill_id,
                phase,
                message,
            } => {
                let phase_label = match phase {
                    SuggestInstallPhase::Resolve => "resolve",
                    SuggestInstallPhase::Install => "install",
                };
                self.print_status(
                    "✗",
                    "failed",
                    LabelKind::Failure,
                    &format!("{skill_id} during {phase_label}: {message}"),
                );
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SuggestInstallActivityKind {
    Resolving,
    Installing,
}

impl SuggestInstallActivityKind {
    fn label(self) -> &'static str {
        match self {
            Self::Resolving => "resolving",
            Self::Installing => "installing",
        }
    }
}

trait SuggestInstallLiveWriter: Send {
    fn write_str(&mut self, text: &str);
    fn flush(&mut self);
}

struct StdoutSuggestInstallLiveWriter;

impl SuggestInstallLiveWriter for StdoutSuggestInstallLiveWriter {
    fn write_str(&mut self, text: &str) {
        let _ = std::io::stdout().write_all(text.as_bytes());
    }

    fn flush(&mut self) {
        let _ = std::io::stdout().flush();
    }
}

#[derive(Debug)]
enum SuggestInstallLiveCommand {
    Activity {
        kind: SuggestInstallActivityKind,
        skill_id: String,
    },
    TerminalLine(String),
    Stop,
}

struct SuggestInstallLiveReporter {
    formatter: HumanFormatter,
    tx: Sender<SuggestInstallLiveCommand>,
    worker: Option<JoinHandle<()>>,
}

impl SuggestInstallLiveReporter {
    const DEFAULT_TICK_INTERVAL: Duration = Duration::from_millis(80);

    fn new(use_color: bool) -> Self {
        Self::with_writer(
            use_color,
            Box::new(StdoutSuggestInstallLiveWriter),
            Self::DEFAULT_TICK_INTERVAL,
        )
    }

    fn with_writer(
        use_color: bool,
        writer: Box<dyn SuggestInstallLiveWriter>,
        tick_interval: Duration,
    ) -> Self {
        let formatter = HumanFormatter::new(use_color);
        let (tx, rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            run_suggest_install_live_worker(rx, writer, formatter, tick_interval);
        });

        Self {
            formatter,
            tx,
            worker: Some(worker),
        }
    }

    fn finalize(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = self.tx.send(SuggestInstallLiveCommand::Stop);
            let _ = worker.join();
        }
    }
}

impl Drop for SuggestInstallLiveReporter {
    fn drop(&mut self) {
        self.finalize();
    }
}

impl SuggestInstallProgressReporter for SuggestInstallLiveReporter {
    fn on_event(&mut self, event: SuggestInstallProgressEvent) {
        let command = match event {
            SuggestInstallProgressEvent::Resolving { skill_id } => {
                SuggestInstallLiveCommand::Activity {
                    kind: SuggestInstallActivityKind::Resolving,
                    skill_id,
                }
            }
            SuggestInstallProgressEvent::Installing { skill_id } => {
                SuggestInstallLiveCommand::Activity {
                    kind: SuggestInstallActivityKind::Installing,
                    skill_id,
                }
            }
            SuggestInstallProgressEvent::SkippedAlreadyInstalled { skill_id } => {
                SuggestInstallLiveCommand::TerminalLine(render_suggest_install_status_line(
                    self.formatter,
                    "○",
                    "already installed",
                    LabelKind::Warning,
                    &skill_id,
                ))
            }
            SuggestInstallProgressEvent::Installed { skill_id } => {
                SuggestInstallLiveCommand::TerminalLine(render_suggest_install_status_line(
                    self.formatter,
                    "✔",
                    "installed",
                    LabelKind::Success,
                    &skill_id,
                ))
            }
            SuggestInstallProgressEvent::Failed {
                skill_id,
                phase,
                message,
            } => {
                let phase_label = match phase {
                    SuggestInstallPhase::Resolve => "resolve",
                    SuggestInstallPhase::Install => "install",
                };
                SuggestInstallLiveCommand::TerminalLine(render_suggest_install_status_line(
                    self.formatter,
                    "✗",
                    "failed",
                    LabelKind::Failure,
                    &format!("{skill_id} during {phase_label}: {message}"),
                ))
            }
        };

        let _ = self.tx.send(command);
    }
}

fn render_suggest_install_status_line(
    formatter: HumanFormatter,
    symbol: &str,
    label: &str,
    kind: LabelKind,
    body: &str,
) -> String {
    format!("{} {body}", formatter.format_label(symbol, label, kind))
}

fn render_skill_action_success(action: &str, skill_id: &str, use_color: bool) -> String {
    let formatter = HumanFormatter::new(use_color);
    render_suggest_install_status_line(formatter, "✔", action, LabelKind::Success, skill_id)
}

fn render_skill_hint(remediation: &str) -> String {
    format!("  Hint: {remediation}")
}

fn render_skill_command_error(
    error_message: &str,
    remediation: &str,
    use_color: bool,
) -> Vec<String> {
    let formatter = HumanFormatter::new(use_color);
    vec![
        render_suggest_install_status_line(
            formatter,
            "✗",
            "error",
            LabelKind::Failure,
            error_message,
        ),
        render_skill_hint(remediation),
    ]
}

fn render_skill_action_failure(
    skill_id: &str,
    error_message: &str,
    remediation: &str,
    use_color: bool,
) -> Vec<String> {
    let formatter = HumanFormatter::new(use_color);
    vec![
        render_suggest_install_status_line(
            formatter,
            "✗",
            "failed",
            LabelKind::Failure,
            &format!("{skill_id}: {error_message}"),
        ),
        render_skill_hint(remediation),
    ]
}

fn render_suggest_install_activity_line(
    formatter: HumanFormatter,
    frame: &str,
    kind: SuggestInstallActivityKind,
    skill_id: &str,
) -> String {
    render_suggest_install_status_line(formatter, frame, kind.label(), LabelKind::Info, skill_id)
}

fn render_live_line(writer: &mut dyn SuggestInstallLiveWriter, line: &str, last_width: &mut usize) {
    let width = line.chars().count();
    let padding = " ".repeat(last_width.saturating_sub(width));
    writer.write_str("\r");
    writer.write_str(line);
    if !padding.is_empty() {
        writer.write_str(&padding);
    }
    writer.flush();
    *last_width = width;
}

fn clear_live_line(writer: &mut dyn SuggestInstallLiveWriter, last_width: &mut usize) {
    if *last_width == 0 {
        return;
    }

    writer.write_str("\r");
    writer.write_str(&" ".repeat(*last_width));
    writer.write_str("\r");
    writer.flush();
    *last_width = 0;
}

fn run_suggest_install_live_worker(
    rx: mpsc::Receiver<SuggestInstallLiveCommand>,
    mut writer: Box<dyn SuggestInstallLiveWriter>,
    formatter: HumanFormatter,
    tick_interval: Duration,
) {
    const SPINNER_FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

    let mut active: Option<(SuggestInstallActivityKind, String)> = None;
    let mut frame_index = 0usize;
    let mut last_width = 0usize;

    loop {
        match rx.recv_timeout(tick_interval) {
            Ok(SuggestInstallLiveCommand::Activity { kind, skill_id }) => {
                active = Some((kind, skill_id));
                frame_index = 0;
                if let Some((active_kind, active_skill_id)) = active.as_ref() {
                    let line = render_suggest_install_activity_line(
                        formatter,
                        SPINNER_FRAMES[frame_index],
                        *active_kind,
                        active_skill_id,
                    );
                    render_live_line(&mut *writer, &line, &mut last_width);
                    frame_index = (frame_index + 1) % SPINNER_FRAMES.len();
                }
            }
            Ok(SuggestInstallLiveCommand::TerminalLine(line)) => {
                clear_live_line(&mut *writer, &mut last_width);
                writer.write_str(&line);
                writer.write_str("\n");
                writer.flush();
                active = None;
            }
            Ok(SuggestInstallLiveCommand::Stop) => {
                if active.is_some() {
                    clear_live_line(&mut *writer, &mut last_width);
                    writer.write_str("\n");
                    writer.flush();
                }
                break;
            }
            Err(RecvTimeoutError::Timeout) => {
                if let Some((kind, skill_id)) = active.as_ref() {
                    let line = render_suggest_install_activity_line(
                        formatter,
                        SPINNER_FRAMES[frame_index],
                        *kind,
                        skill_id,
                    );
                    render_live_line(&mut *writer, &line, &mut last_width);
                    frame_index = (frame_index + 1) % SPINNER_FRAMES.len();
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn print_suggest_install_batch_start(
    mode: SuggestInstallMode,
    selected_count: usize,
    use_color: bool,
) {
    for line in render_suggest_install_batch_start(mode, selected_count, use_color) {
        println!("{line}");
    }
}

fn render_suggest_install_batch_start(
    mode: SuggestInstallMode,
    selected_count: usize,
    use_color: bool,
) -> Vec<String> {
    let formatter = HumanFormatter::new(use_color);
    let noun = if selected_count == 1 {
        "skill"
    } else {
        "skills"
    };
    let detail = match mode {
        SuggestInstallMode::Interactive => {
            format!("Installing {selected_count} selected recommended {noun}...")
        }
        SuggestInstallMode::InstallAll => {
            format!("Installing {selected_count} recommended {noun}...")
        }
    };
    vec![
        formatter.format_heading("➤ Install recommendations"),
        format!("  {detail}"),
    ]
}

fn render_suggest_install_completion_summary(
    response: &SuggestInstallJsonResponse,
    use_color: bool,
) -> String {
    let formatter = HumanFormatter::new(use_color);
    let installed = response
        .results
        .iter()
        .filter(|result| result.status == SuggestInstallStatus::Installed)
        .count();
    let skipped = response
        .results
        .iter()
        .filter(|result| result.status == SuggestInstallStatus::AlreadyInstalled)
        .count();
    let failed = response
        .results
        .iter()
        .filter(|result| result.status == SuggestInstallStatus::Failed)
        .count();

    let mut lines = vec![formatter.format_heading("Recommendation install summary")];
    lines.push(format!(
        "  {}: {installed}",
        formatter.format_label("✔", "Installed", LabelKind::Success)
    ));
    lines.push(format!(
        "  {}: {skipped}",
        formatter.format_label("○", "Already installed", LabelKind::Warning)
    ));
    lines.push(format!(
        "  {}: {failed}",
        formatter.format_label("✗", "Failed", LabelKind::Failure)
    ));

    if response.mode == SuggestInstallMode::Interactive && response.selected_skill_ids.is_empty() {
        lines.push("  Note: nothing selected.".to_string());
    } else if installed == 0 && failed == 0 {
        lines.push("  Note: nothing installable to do.".to_string());
    }

    let failures = response
        .results
        .iter()
        .filter(|result| result.status == SuggestInstallStatus::Failed)
        .collect::<Vec<_>>();
    if !failures.is_empty() {
        lines.push("  Failure details:".to_string());
        for failure in failures {
            let message = failure.error_message.as_deref().unwrap_or("unknown error");
            lines.push(format!("    - {}: {}", failure.skill_id, message));
        }
    }

    lines.join("\n")
}

fn render_skill_suggest_human(response: &SuggestResponse, use_color: bool) -> String {
    let formatter = HumanFormatter::new(use_color);
    let mut lines = Vec::<String>::new();

    lines.push(formatter.format_heading("➤ Detected technologies"));
    if response.detections.is_empty() {
        lines.push("  none".to_string());
    } else {
        for detection in &response.detections {
            let evidence = detection
                .evidence
                .iter()
                .map(|evidence| evidence.path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(format!(
                "  {} ({}): {}",
                detection.technology,
                detection.confidence.as_human_label(),
                evidence
            ));
        }
    }

    lines.push(String::new());
    lines.push(formatter.format_heading("➤ Recommended skills"));
    if response.recommendations.is_empty() {
        lines.push("  none".to_string());
    } else {
        for recommendation in &response.recommendations {
            let installed = if recommendation.installed {
                match recommendation.installed_version.as_deref() {
                    Some(version) => format!("installed ({version})"),
                    None => "installed".to_string(),
                }
            } else {
                "not installed".to_string()
            };

            lines.push(format!(
                "  {} — {} [{}]",
                recommendation.skill_id, recommendation.title, installed
            ));
            lines.push(format!("    {}", recommendation.summary));
            for reason in &recommendation.reasons {
                lines.push(format!("    reason: {reason}"));
            }
        }
    }

    lines.push(String::new());
    lines.push(formatter.format_heading("➤ Summary"));
    lines.push(format!("  Detected: {}", response.summary.detected_count));
    lines.push(format!(
        "  Recommended: {}",
        response.summary.recommended_count
    ));
    lines.push(format!(
        "  Installable: {}",
        response.summary.installable_count
    ));

    lines.join("\n")
}

fn render_skill_success_json(
    skill_id: &str,
    skill: Option<&registry::SkillEntry>,
    status: &str,
) -> serde_json::Value {
    serde_json::json!({
        "id": skill_id,
        "name": skill.and_then(|skill| skill.name.clone()),
        "description": skill.and_then(|skill| skill.description.clone()),
        "version": skill.and_then(|skill| skill.version.clone()),
        "files": skill.and_then(|skill| skill.files.clone()),
        "manifest_hash": skill.and_then(|skill| skill.manifest_hash.clone()),
        "installed_at": skill.and_then(|skill| skill.installed_at.clone()),
        "status": status
    })
}

#[derive(Subcommand, Debug)]
pub enum SkillCommand {
    /// Install a skill from skills.sh or a custom provider
    Install(SkillInstallArgs),
    /// Update a skill to latest version
    Update(SkillUpdateArgs),
    /// Uninstall a skill
    Uninstall(SkillUninstallArgs),
    /// Suggest repo-aware skills without installing them
    Suggest(SkillSuggestArgs),
    /// Validate a skill directory or installed skill ID without network access
    Test(SkillTestArgs),
    /// List installed skills
    List {
        /// Output JSON instead of human-friendly
        #[arg(long)]
        json: bool,
    },
    /// Validate and refresh the maintainer curated registry
    Registry {
        #[command(subcommand)]
        command: SkillRegistryCommand,
    },
}

#[derive(Subcommand, Debug)]
pub enum SkillRegistryCommand {
    /// Validate a curated registry manifest
    Validate(SkillRegistryArgs),
    /// Validate a manifest and atomically regenerate its lockfile
    Sync(SkillRegistryArgs),
}

#[derive(Args, Debug)]
pub struct SkillRegistryArgs {
    #[arg(long, default_value = "src/skills/registry.v1.toml")]
    pub manifest: PathBuf,
    #[arg(long, default_value = "src/skills/registry.lock.toml")]
    pub lock: PathBuf,
}

/// Arguments for installing a skill
#[derive(Args, Debug)]
pub struct SkillInstallArgs {
    /// Skill id to install
    pub skill_id: String,
    /// Optional source (dir, archive, or URL)
    #[arg(long)]
    pub source: Option<String>,
    /// Output JSON instead of human-friendly
    #[arg(long)]
    pub json: bool,
}

/// Arguments for updating a skill
#[derive(Args, Debug)]
pub struct SkillUpdateArgs {
    /// Skill id to update
    pub skill_id: String,
    /// Optional source (dir, archive, or URL)
    #[arg(long)]
    pub source: Option<String>,
    /// Output JSON instead of human-friendly
    #[arg(long)]
    pub json: bool,
}

/// Arguments for uninstalling a skill
#[derive(Args, Debug)]
pub struct SkillUninstallArgs {
    /// Skill id to uninstall
    pub skill_id: String,
    /// Output JSON instead of human-friendly
    #[arg(long)]
    pub json: bool,
}

/// Arguments for suggesting skills
#[derive(Args, Debug)]
pub struct SkillSuggestArgs {
    /// Output JSON instead of human-friendly
    #[arg(long)]
    pub json: bool,
    /// Install recommended skills using a guided flow
    #[arg(long)]
    pub install: bool,
    /// Select all recommended skills instead of using the guided prompt
    #[arg(long, requires = "install")]
    pub all: bool,
}

/// Arguments for validating a skill offline.
#[derive(Args, Debug)]
pub struct SkillTestArgs {
    /// Skill directory path or installed skill ID in .agents/skills
    pub target: String,
    /// Output the diagnostic report as JSON
    #[arg(long)]
    pub json: bool,
}

/// A validation result that must be reflected in the process exit status.
#[derive(Debug)]
pub struct SkillTestExitError {
    code: i32,
    message: &'static str,
}

impl SkillTestExitError {
    fn findings() -> Self {
        Self {
            code: 1,
            message: "skill validation found errors",
        }
    }

    fn incomplete() -> Self {
        Self {
            code: 2,
            message: "skill validation was incomplete",
        }
    }

    fn operational() -> Self {
        Self {
            code: 2,
            message: "skill could not be validated",
        }
    }

    pub fn exit_code(&self) -> i32 {
        self.code
    }
}

impl std::fmt::Display for SkillTestExitError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message)
    }
}

impl std::error::Error for SkillTestExitError {}

pub fn run_update(args: SkillUpdateArgs, project_root: PathBuf) -> Result<()> {
    let skill_id = args.skill_id.clone();
    with_skill_span("skill_update", Some(&skill_id), || {
        run_update_inner(args, project_root)
    })
}

fn run_update_inner(args: SkillUpdateArgs, project_root: PathBuf) -> Result<()> {
    let target_root = agentsync::skills::paths::validate_skill_target_root(&project_root)?;
    std::fs::create_dir_all(&target_root)?;

    let skill_id = &args.skill_id;
    // Validate skill_id to prevent path traversal or invalid path segments
    validate_skill_id(skill_id)?;

    let source = resolve_source(skill_id, args.source.clone(), &project_root)?;
    let update_source_path = std::path::Path::new(&source);
    let result = if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.block_on(agentsync::skills::update::update_skill_async(
            skill_id,
            &target_root,
            update_source_path,
        ))
    } else {
        let rt = tokio::runtime::Runtime::new()?;
        rt.block_on(agentsync::skills::update::update_skill_async(
            skill_id,
            &target_root,
            update_source_path,
        ))
    };
    let mode = output::output_mode(args.json);
    match result {
        Ok(()) => {
            match mode {
                OutputMode::Json => {
                    let registry_path = project_root
                        .join(".agents")
                        .join("skills")
                        .join("registry.json");
                    let reg_res = registry::read_registry(&registry_path);
                    let entry = reg_res
                        .as_ref()
                        .ok()
                        .and_then(|reg| reg.skills.as_ref())
                        .and_then(|s| s.get(skill_id));
                    if let Err(ref e) = reg_res {
                        tracing::warn!(
                            ?e,
                            "Failed to read registry after update, falling back to schema-stable response"
                        );
                    }
                    let output = render_skill_success_json(skill_id, entry, "updated");
                    println!("{}", serde_json::to_string(&output)?);
                }
                OutputMode::Human { use_color } => {
                    println!(
                        "{}",
                        render_skill_action_success("updated", skill_id, use_color)
                    );
                }
            }
            Ok(())
        }
        Err(e) => {
            let err_string = e.to_string();
            let code = "update_error";
            let remediation = remediation_for_error(&err_string);

            match mode {
                OutputMode::Json => {
                    let output = serde_json::json!({
                        "error": err_string,
                        "code": code,
                        "remediation": remediation
                    });
                    println!("{}", serde_json::to_string(&output)?);
                    Err(e.into())
                }
                OutputMode::Human { use_color } => {
                    error!(%code, %err_string, "Update failed");
                    for line in
                        render_skill_action_failure(skill_id, &err_string, remediation, use_color)
                    {
                        println!("{line}");
                    }
                    Err(e.into())
                }
            }
        }
    }
}

#[derive(Debug, thiserror::Error)]
enum SkillInventoryError {
    #[error("installed skill registry is invalid: {0:#}")]
    Registry(#[source] anyhow::Error),
    #[error("skill inventory could not be scanned: {0:#}")]
    Scan(#[source] anyhow::Error),
}

#[derive(Debug, serde::Serialize)]
struct SkillInventory {
    schema_version: u32,
    skills: Vec<InventorySkill>,
    diagnostics: Vec<String>,
}

#[derive(Debug, serde::Serialize)]
struct InventorySkill {
    id: String,
    path: String,
    source_kind: String,
    version: Option<String>,
    provenance: Option<String>,
    state: String,
}

fn inventory_source_kind(entry: Option<&registry::SkillEntry>) -> &'static str {
    let Some(entry) = entry else {
        return "manual/untracked";
    };
    if entry
        .plugin_owners
        .as_ref()
        .is_some_and(|owners| !owners.is_empty())
        || entry.plugin.is_some()
        || entry.marketplace.is_some()
    {
        "plugin"
    } else if entry.provider.is_some() || entry.source.is_some() {
        "direct"
    } else {
        "unknown"
    }
}

fn skill_inventory(
    project_root: &Path,
) -> std::result::Result<SkillInventory, SkillInventoryError> {
    let skills_root = project_root.join(".agents/skills");
    let skills_root_metadata = match std::fs::symlink_metadata(&skills_root).with_context(|| {
        format!(
            "failed to inspect skills directory {}",
            skills_root.display()
        )
    }) {
        Ok(metadata) => Some(metadata),
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound) =>
        {
            None
        }
        Err(error) => return Err(SkillInventoryError::Scan(error)),
    };
    if skills_root_metadata.as_ref().is_some_and(|metadata| {
        !(metadata.is_dir() || metadata.file_type().is_symlink() && skills_root.is_dir())
    }) {
        return Err(SkillInventoryError::Scan(anyhow::anyhow!(
            "skills path is not a directory: {}",
            skills_root.display()
        )));
    }
    let registry_path = skills_root.join("registry.json");
    let registry_data = match std::fs::symlink_metadata(&registry_path) {
        Ok(_) => {
            Some(registry::read_registry(&registry_path).map_err(SkillInventoryError::Registry)?)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            let error = anyhow::Error::new(error).context(format!(
                "failed to inspect registry metadata {}",
                registry_path.display()
            ));
            return Err(SkillInventoryError::Registry(error));
        }
    };
    let entries = registry_data.as_ref().and_then(|reg| reg.skills.as_ref());
    let mut found = std::collections::BTreeMap::<String, InventorySkill>::new();
    let mut manifest_ids = std::collections::BTreeMap::<String, Vec<String>>::new();
    let mut diagnostics = Vec::new();
    if skills_root_metadata.is_some() {
        let items = read_skill_directory(&skills_root)?;
        let mut context = InventoryEntryContext {
            entries,
            found: &mut found,
            manifest_ids: &mut manifest_ids,
            diagnostics: &mut diagnostics,
        };
        for item in items {
            add_inventory_entry(item, &mut context)?;
        }
    }
    mark_duplicate_inventory_ids(&manifest_ids, &mut found, &mut diagnostics);
    add_missing_registry_entries(entries, &mut found, &mut diagnostics);
    Ok(SkillInventory {
        schema_version: 1,
        skills: found.into_values().collect(),
        diagnostics,
    })
}

struct InventoryEntryContext<'a> {
    entries: Option<&'a std::collections::BTreeMap<String, registry::SkillEntry>>,
    found: &'a mut std::collections::BTreeMap<String, InventorySkill>,
    manifest_ids: &'a mut std::collections::BTreeMap<String, Vec<String>>,
    diagnostics: &'a mut Vec<String>,
}

fn add_inventory_entry(
    item: std::fs::DirEntry,
    context: &mut InventoryEntryContext<'_>,
) -> std::result::Result<(), SkillInventoryError> {
    let name = item.file_name().to_string_lossy().into_owned();
    if name == "registry.json" {
        return Ok(());
    }
    let path = item.path();
    let relative = format!(".agents/skills/{name}");
    let metadata = std::fs::symlink_metadata(&path)
        .with_context(|| format!("failed to inspect skill entry {}", path.display()))
        .map_err(SkillInventoryError::Scan)?;
    let is_link = metadata.file_type().is_symlink();
    if is_link && !path.exists() {
        context
            .diagnostics
            .push(format!("broken symlink: {relative}"));
        context.found.insert(
            name.clone(),
            InventorySkill {
                id: name,
                path: relative,
                source_kind: "unknown".into(),
                version: None,
                provenance: None,
                state: "broken_symlink".into(),
            },
        );
        return Ok(());
    }
    if is_link || !path.is_dir() {
        return Ok(());
    }

    let manifest_path = path.join("SKILL.md");
    let manifest_exists = manifest_path.is_file();
    let parsed = agentsync::skills::manifest::parse_skill_manifest(&manifest_path);
    let entry = context.entries.and_then(|all| all.get(&name));
    let state = if parsed.is_err() {
        if manifest_exists {
            context
                .diagnostics
                .push(format!("malformed SKILL.md: {relative}"));
            "malformed"
        } else {
            context
                .diagnostics
                .push(format!("missing SKILL.md: {relative}"));
            "missing_manifest"
        }
    } else {
        "installed"
    };
    let manifest = parsed.ok();
    if let Some(manifest) = &manifest {
        context
            .manifest_ids
            .entry(manifest.name.clone())
            .or_default()
            .push(name.clone());
    }
    context.found.insert(
        name.clone(),
        InventorySkill {
            id: name,
            path: relative,
            source_kind: inventory_source_kind(entry).into(),
            version: manifest
                .as_ref()
                .and_then(|manifest| manifest.version.clone())
                .or_else(|| entry.and_then(|entry| entry.version.clone())),
            provenance: entry
                .and_then(|entry| entry.source.as_deref())
                .filter(|source| source.starts_with("https://") || source.starts_with("git@"))
                .map(agentsync::logging::redact_url),
            state: state.into(),
        },
    );
    Ok(())
}

fn mark_duplicate_inventory_ids(
    manifest_ids: &std::collections::BTreeMap<String, Vec<String>>,
    found: &mut std::collections::BTreeMap<String, InventorySkill>,
    diagnostics: &mut Vec<String>,
) {
    for (manifest_id, directory_ids) in manifest_ids.iter().filter(|(_, ids)| ids.len() > 1) {
        diagnostics.push(format!(
            "duplicate skill ID '{manifest_id}' in directories: {}",
            directory_ids.join(", ")
        ));
        for directory_id in directory_ids {
            if let Some(skill) = found.get_mut(directory_id) {
                skill.state = "duplicate_id".into();
            }
        }
    }
}

fn add_missing_registry_entries(
    entries: Option<&std::collections::BTreeMap<String, registry::SkillEntry>>,
    found: &mut std::collections::BTreeMap<String, InventorySkill>,
    diagnostics: &mut Vec<String>,
) {
    if let Some(entries) = entries {
        for (id, entry) in entries {
            if found.contains_key(id) {
                continue;
            }
            found.insert(
                id.clone(),
                InventorySkill {
                    id: id.clone(),
                    path: format!(".agents/skills/{id}"),
                    source_kind: inventory_source_kind(Some(entry)).into(),
                    version: entry.version.clone(),
                    provenance: entry
                        .source
                        .as_deref()
                        .filter(|source| {
                            source.starts_with("https://") || source.starts_with("git@")
                        })
                        .map(agentsync::logging::redact_url),
                    state: "missing".into(),
                },
            );
            diagnostics.push(format!("registry entry has no skill files: {id}"));
        }
    }
}

fn read_skill_directory(
    skills_root: &Path,
) -> std::result::Result<Vec<std::fs::DirEntry>, SkillInventoryError> {
    let directory = std::fs::read_dir(skills_root)
        .with_context(|| format!("failed to read skills directory {}", skills_root.display()))
        .map_err(SkillInventoryError::Scan)?;
    let mut items = directory
        .collect::<std::io::Result<Vec<_>>>()
        .context("failed to collect skill directory entries")
        .map_err(SkillInventoryError::Scan)?;
    items.sort_by_key(|item| item.file_name());
    Ok(items)
}

fn skill_label_kind(state: &str) -> LabelKind {
    match state {
        "installed" => LabelKind::Success,
        "malformed" | "missing" | "missing_manifest" | "broken_symlink" | "duplicate_id" => {
            LabelKind::Warning
        }
        _ => LabelKind::Info,
    }
}

pub fn run_skill(cmd: SkillCommand, project_root: PathBuf) -> Result<()> {
    match cmd {
        SkillCommand::Install(args) => run_install(args, project_root),
        SkillCommand::Update(args) => run_update(args, project_root),
        SkillCommand::Uninstall(args) => run_uninstall(args, project_root),
        SkillCommand::Suggest(args) => run_suggest(args, project_root),
        SkillCommand::Test(args) => run_skill_test(args, project_root),
        SkillCommand::List { json } => {
            let inventory = match skill_inventory(&project_root) {
                Ok(inventory) => inventory,
                Err(error) => {
                    if json {
                        let (code, message) = match &error {
                            SkillInventoryError::Registry(_) => (
                                "registry_invalid",
                                "installed skill registry could not be read or parsed",
                            ),
                            SkillInventoryError::Scan(_) => (
                                "inventory_unreadable",
                                "skill inventory could not be scanned",
                            ),
                        };
                        println!(
                            "{}",
                            serde_json::json!({
                                "schema_version": 1,
                                "skills": [],
                                "diagnostic_code": code,
                                "diagnostics": [message]
                            })
                        );
                    }
                    return Err(error.into());
                }
            };
            if json {
                println!("{}", serde_json::to_string(&inventory)?);
                return Ok(());
            }

            let use_color = match output::output_mode(json) {
                OutputMode::Json => false,
                OutputMode::Human { use_color } => use_color,
            };
            let formatter = HumanFormatter::new(use_color);

            if inventory.skills.is_empty() {
                println!("{}", formatter.format_heading("No installed skills."));
            } else {
                for skill in &inventory.skills {
                    println!(
                        "{}",
                        formatter.format_label("•", &skill.id, skill_label_kind(&skill.state))
                    );
                    println!("  {}", formatter.format_key_value("path", &skill.path));
                    println!(
                        "  {}",
                        formatter.format_key_value("source", &skill.source_kind)
                    );
                    println!(
                        "  {}",
                        formatter.format_key_value(
                            "version",
                            skill.version.as_deref().unwrap_or("unknown")
                        )
                    );
                    println!(
                        "  {}",
                        formatter.format_key_value(
                            "provenance",
                            skill.provenance.as_deref().unwrap_or("unknown")
                        )
                    );
                    println!("  {}", formatter.format_key_value("state", &skill.state));
                }
            }

            for diagnostic in &inventory.diagnostics {
                eprintln!(
                    "{}",
                    formatter.format_label("!", diagnostic, LabelKind::Warning)
                );
            }
            Ok(())
        }
        SkillCommand::Registry { command } => run_registry_command(command),
    }
}

fn run_skill_test(args: SkillTestArgs, project_root: PathBuf) -> Result<()> {
    let skill_path = match resolve_skill_test_target(&args.target, &project_root) {
        Ok(path) => path,
        Err(_) => {
            let report = skill_test_error_report(
                Path::new(&args.target),
                "invalid-target",
                "Skill target must be a directory path or a valid installed skill ID.",
            );
            print_skill_test_report(&report, args.json, false)?;
            return Err(SkillTestExitError::operational().into());
        }
    };

    let report = match validate_skill(&skill_path) {
        Ok(report) => report,
        Err(error) => {
            let (rule_id, message) = match error {
                ValidationError::NotFound(_) => ("target-not-found", "Skill target was not found."),
                ValidationError::NotADirectory(_) => {
                    ("target-not-directory", "Skill target is not a directory.")
                }
                ValidationError::IoError(_) => {
                    ("validation-io-error", "Skill target could not be read.")
                }
            };
            let report = skill_test_error_report(&skill_path, rule_id, message);
            print_skill_test_report(&report, args.json, false)?;
            return Err(SkillTestExitError::operational().into());
        }
    };

    let incomplete = report
        .findings
        .iter()
        .any(|finding| finding.rule_id.starts_with("traversal-"));
    print_skill_test_report(&report, args.json, incomplete)?;

    if incomplete {
        return Err(SkillTestExitError::incomplete().into());
    }
    if report.has_errors() {
        return Err(SkillTestExitError::findings().into());
    }

    Ok(())
}

fn resolve_skill_test_target(target: &str, project_root: &Path) -> Result<PathBuf> {
    let target_path = Path::new(target);
    let path_like = target_path.is_absolute() || target.contains('/') || target.contains('\\');

    if !path_like && validate_skill_id(target).is_ok() {
        let installed_path = project_root.join(".agents/skills").join(target);
        if installed_path.exists() {
            return Ok(installed_path);
        }
    }

    if path_like || target_path.exists() {
        return Ok(target_path.to_path_buf());
    }

    validate_skill_id(target)?;
    Ok(project_root.join(".agents/skills").join(target))
}

fn skill_test_error_report(path: &Path, rule_id: &str, message: &str) -> DiagnosticReport {
    let source_path = path.to_string_lossy().into_owned();
    let fingerprint = agentsync::diagnostics::fingerprint(rule_id, &source_path, &None);
    DiagnosticReport::new(vec![Diagnostic {
        rule_id: rule_id.into(),
        target: None,
        severity: Severity::Error,
        source_path,
        span: None,
        message: message.into(),
        evidence: None,
        fingerprint,
    }])
}

fn print_skill_test_report(report: &DiagnosticReport, json: bool, incomplete: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string(report)?);
        return Ok(());
    }

    println!(
        "Skill validation: {} error(s), {} warning(s), {} info finding(s)",
        report.summary.error, report.summary.warning, report.summary.info
    );
    if incomplete {
        println!("Scan incomplete; results may be partial.");
    }
    for finding in &report.findings {
        println!(
            "{} [{}] {}: {}",
            finding.severity,
            escape_skill_test_terminal_controls(&finding.rule_id),
            skill_finding_location(finding),
            escape_skill_test_terminal_controls(&finding.message)
        );
    }
    if report.findings.is_empty() {
        println!("No findings detected.");
    }
    Ok(())
}

fn skill_finding_location(finding: &Diagnostic) -> String {
    let source_path = escape_skill_test_terminal_controls(&finding.source_path);
    match &finding.span {
        Some(span) => match span.column {
            Some(column) => format!("{source_path}:{}:{column}", span.line),
            None => format!("{source_path}:{}", span.line),
        },
        None => source_path,
    }
}

fn escape_skill_test_terminal_controls(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_control() {
                character.escape_default().to_string()
            } else {
                character.to_string()
            }
        })
        .collect()
}

fn run_registry_command(command: SkillRegistryCommand) -> Result<()> {
    match command {
        SkillRegistryCommand::Validate(args) => {
            registry::load_curated_registry(&args.manifest)?;
            println!("curated registry is valid: {}", args.manifest.display());
        }
        SkillRegistryCommand::Sync(args) => {
            registry::sync_curated_registry(&args.manifest, &args.lock)?;
            println!(
                "curated registry lockfile refreshed: {}",
                args.lock.display()
            );
        }
    }
    Ok(())
}

pub fn run_suggest(args: SkillSuggestArgs, project_root: PathBuf) -> Result<()> {
    with_skill_span("skill_suggest", None, || {
        match run_suggest_inner(&args, &project_root, &SuggestionService) {
            Ok(()) => Ok(()),
            Err(error) => handle_suggest_error(&args, error),
        }
    })
}

fn run_suggest_inner(
    args: &SkillSuggestArgs,
    project_root: &Path,
    service: &SuggestionService,
) -> Result<()> {
    let response = service.suggest(project_root)?;
    let output_mode = suggest_install_output_mode(args.json);

    if !args.install {
        return print_suggest_output(args.json, &response);
    }

    let provider = SuggestInstallProvider::new(project_root);
    let install_response = run_suggest_install(
        args,
        project_root,
        service,
        &response,
        &provider,
        output_mode,
    )?;

    match output_mode {
        SuggestInstallOutputMode::Json => {
            println!("{}", serde_json::to_string(&install_response)?);
        }
        SuggestInstallOutputMode::HumanLine { use_color }
        | SuggestInstallOutputMode::HumanLive { use_color } => {
            println!(
                "{}",
                render_suggest_install_completion_summary(&install_response, use_color)
            );
        }
    }

    Ok(())
}

fn print_suggest_output(json: bool, response: &SuggestResponse) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string(&response.to_json_response())?);
    } else {
        let use_color = match output::output_mode(false) {
            OutputMode::Human { use_color } => use_color,
            OutputMode::Json => false,
        };
        println!("{}", render_skill_suggest_human(response, use_color));
    }
    Ok(())
}

fn run_suggest_install(
    args: &SkillSuggestArgs,
    project_root: &Path,
    service: &SuggestionService,
    response: &SuggestResponse,
    provider: &SuggestInstallProvider,
    output_mode: SuggestInstallOutputMode,
) -> Result<SuggestInstallJsonResponse> {
    let max_concurrency = agentsync::skills::suggest::DEFAULT_BATCH_INSTALL_CONCURRENCY;
    match output_mode {
        SuggestInstallOutputMode::Json => {
            let (mode, selected_skill_ids) = resolve_install_mode_and_ids(args, response)?;
            let mut reporter = NoopInstallReporter;
            service.install_selected_concurrent_with_reporter(
                project_root,
                response,
                provider,
                mode,
                &selected_skill_ids,
                max_concurrency,
                &mut reporter,
                install_skill_deferred_registry_callback,
            )
        }
        SuggestInstallOutputMode::HumanLine { use_color } => {
            let (mode, selected_skill_ids) = resolve_install_mode_and_ids(args, response)?;
            print_suggest_install_batch_start(mode, selected_skill_ids.len(), use_color);
            let mut reporter = SuggestInstallLineReporter::new(use_color);
            service.install_selected_concurrent_with_reporter(
                project_root,
                response,
                provider,
                mode,
                &selected_skill_ids,
                max_concurrency,
                &mut reporter,
                install_skill_deferred_registry_callback,
            )
        }
        SuggestInstallOutputMode::HumanLive { use_color } => {
            let (mode, selected_skill_ids) = resolve_install_mode_and_ids(args, response)?;
            print_suggest_install_batch_start(mode, selected_skill_ids.len(), use_color);
            let mut reporter = SuggestInstallLiveReporter::new(use_color);
            let result = service.install_selected_concurrent_with_reporter(
                project_root,
                response,
                provider,
                mode,
                &selected_skill_ids,
                max_concurrency,
                &mut reporter,
                install_skill_deferred_registry_callback,
            );
            reporter.finalize();
            result
        }
    }
}

/// Reusable install callback that bridges into the blocking skill installer without writing
/// `registry.json` per skill, allowing concurrent batch installs to commit the registry once.
fn install_skill_deferred_registry_callback(
    skill_id: &str,
    source: &str,
    target_root: &Path,
) -> Result<Option<agentsync::skills::registry::SkillEntry>> {
    agentsync::skills::install::blocking_fetch_and_install_skill_deferred_registry(
        skill_id,
        source,
        target_root,
    )
    .map(Some)
    .map_err(|error| anyhow::anyhow!(error))
}

/// No-op reporter for JSON output mode (results collected, no progress display).
struct NoopInstallReporter;

impl SuggestInstallProgressReporter for NoopInstallReporter {
    fn on_event(&mut self, _event: SuggestInstallProgressEvent) {}
}

fn resolve_install_mode_and_ids(
    args: &SkillSuggestArgs,
    response: &SuggestResponse,
) -> Result<(SuggestInstallMode, Vec<String>)> {
    if args.all {
        Ok((
            SuggestInstallMode::InstallAll,
            response
                .recommendations
                .iter()
                .map(|r| r.skill_id.clone())
                .collect(),
        ))
    } else {
        ensure_interactive_install_supported()?;
        Ok((
            SuggestInstallMode::Interactive,
            prompt_for_recommended_skills(response)?,
        ))
    }
}

fn handle_suggest_error(args: &SkillSuggestArgs, error: anyhow::Error) -> Result<()> {
    let error_message = error.to_string();
    let (code, remediation) = if error_message
        .contains("not part of the current recommendation set")
    {
        (
            "invalid_suggestion_selection",
            "Run 'agentsync skill suggest --json' to inspect available recommended skill ids.",
        )
    } else if error_message.contains("interactive terminal") {
        (
            "interactive_tty_required",
            "Run 'agentsync skill suggest --install --all' for a non-interactive install path.",
        )
    } else if args.install {
        ("install_error", remediation_for_error(&error_message))
    } else {
        (
            "suggest_error",
            "Verify the project root is readable and try again. Use --project-root to point to the repository you want to inspect.",
        )
    };

    if args.json {
        let output = serde_json::json!({
            "error": error_message,
            "code": code,
            "remediation": remediation,
        });
        println!("{}", serde_json::to_string(&output)?);
    } else {
        error!(%code, error = %error_message, "Suggest failed");
        let use_color = match output::output_mode(false) {
            OutputMode::Human { use_color } => use_color,
            OutputMode::Json => false,
        };
        for line in render_skill_command_error(&error_message, remediation, use_color) {
            println!("{line}");
        }
    }

    Err(error)
}

fn ensure_interactive_install_supported() -> Result<()> {
    if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
        return Ok(());
    }

    Err(anyhow::anyhow!(
        "guided recommendation install requires an interactive terminal"
    ))
}

fn prompt_for_recommended_skills(
    response: &agentsync::skills::suggest::SuggestResponse,
) -> Result<Vec<String>> {
    let installable = response.installable_recommendations();
    if installable.is_empty() {
        return Ok(Vec::new());
    }

    let items = installable
        .iter()
        .map(|recommendation| format!("{} — {}", recommendation.skill_id, recommendation.summary))
        .collect::<Vec<_>>();
    let defaults = vec![true; items.len()];
    let selections = MultiSelect::with_theme(&ColorfulTheme::default())
        .with_prompt("Select recommended skills to install")
        .items(&items)
        .defaults(&defaults)
        .interact()?;

    Ok(selections
        .into_iter()
        .map(|index| installable[index].skill_id.clone())
        .collect())
}

pub fn run_install(args: SkillInstallArgs, project_root: PathBuf) -> Result<()> {
    let skill_id = args.skill_id.clone();
    with_skill_span("skill_install", Some(&skill_id), || {
        run_install_inner(args, project_root)
    })
}

fn run_install_inner(args: SkillInstallArgs, project_root: PathBuf) -> Result<()> {
    let target_root = agentsync::skills::paths::validate_skill_target_root(&project_root)?;
    std::fs::create_dir_all(&target_root)?;

    // For this example we'll accept local ZIP/path as "skill_id" (for test and demo), real impl will use resolver
    // Accept: skill.zip / skill.tar.gz (local file path or URL); fallback: skill_id as path
    let skill_id = &args.skill_id;
    // Validate skill_id to prevent path traversal or invalid path segments
    validate_skill_id(skill_id)?;

    let source = resolve_source(skill_id, args.source.clone(), &project_root)?;

    // Unified logic: install from archive, URL, or local directory
    tracing::debug!(
        skill_id = %skill_id,
        source = %agentsync::logging::redact_url(&source),
        target_root = %target_root.display(),
        "install"
    );
    let result = agentsync::skills::install::blocking_fetch_and_install_skill(
        skill_id,
        &source,
        &target_root,
    );
    let mode = output::output_mode(args.json);
    match result {
        Ok(()) => {
            match mode {
                OutputMode::Json => {
                    let registry_path = project_root
                        .join(".agents")
                        .join("skills")
                        .join("registry.json");
                    let reg_res = registry::read_registry(&registry_path);
                    let entry = reg_res
                        .as_ref()
                        .ok()
                        .and_then(|reg| reg.skills.as_ref())
                        .and_then(|s| s.get(&args.skill_id));
                    if let Err(ref e) = reg_res {
                        tracing::warn!(
                            ?e,
                            "Failed to read registry after install, falling back to schema-stable response"
                        );
                    }
                    let output = render_skill_success_json(&args.skill_id, entry, "installed");
                    println!("{}", serde_json::to_string(&output)?);
                }
                OutputMode::Human { use_color } => {
                    println!(
                        "{}",
                        render_skill_action_success("installed", skill_id, use_color)
                    );
                }
            }
            Ok(())
        }
        Err(e) => {
            let e: anyhow::Error = e.into();
            // Try to downcast to SkillInstallError to extract code/remediation
            let (err_string, code, remediation);
            err_string = e.to_string();
            code = "install_error";
            remediation = remediation_for_error(&err_string);

            match mode {
                OutputMode::Json => {
                    let output = serde_json::json!({
                        "error": err_string,
                        "code": code,
                        "remediation": remediation
                    });
                    println!("{}", serde_json::to_string(&output)?);
                    Err(e)
                }
                OutputMode::Human { use_color } => {
                    error!(%code, %err_string, "Install failed");
                    for line in
                        render_skill_action_failure(skill_id, &err_string, remediation, use_color)
                    {
                        println!("{line}");
                    }
                    Err(e)
                }
            }
        }
    }
}

struct SuggestInstallProvider {
    fallback: SkillsShProvider,
    project_root: PathBuf,
}

impl SuggestInstallProvider {
    fn new(project_root: &Path) -> Self {
        Self {
            fallback: SkillsShProvider,
            project_root: project_root.to_path_buf(),
        }
    }
}

impl Provider for SuggestInstallProvider {
    fn manifest(&self) -> Result<String> {
        self.fallback.manifest()
    }

    fn resolve(&self, id: &str) -> Result<agentsync::skills::provider::SkillInstallInfo> {
        let catalog = EmbeddedSkillCatalog::default();
        if let Some(definition) = catalog.get_skill_definition(id) {
            let download_url = resolve_catalog_install_source(
                &catalog,
                &self.fallback,
                &definition.provider_skill_id,
                &definition.local_skill_id,
                Some(&self.project_root),
            )?;

            return Ok(agentsync::skills::provider::SkillInstallInfo {
                download_url: download_url.clone(),
                // Informational only today: install pipeline infers behavior from the source string.
                format: infer_install_source_format(&download_url),
            });
        }

        if let Ok(source_root) = std::env::var("AGENTSYNC_TEST_SKILL_SOURCE_DIR") {
            // or a simple local name. Use the full ID to find the local source directory.
            let source_path = PathBuf::from(source_root).join(id);
            if source_path.exists() {
                return Ok(agentsync::skills::provider::SkillInstallInfo {
                    download_url: source_path.display().to_string(),
                    format: "dir".to_string(),
                });
            }
        }

        self.fallback.resolve(id)
    }

    fn recommendation_catalog(
        &self,
    ) -> Result<Option<agentsync::skills::provider::ProviderCatalogMetadata>> {
        self.fallback.recommendation_catalog()
    }
}

pub fn run_uninstall(args: SkillUninstallArgs, project_root: PathBuf) -> Result<()> {
    let skill_id = args.skill_id.clone();
    with_skill_span("skill_uninstall", Some(&skill_id), || {
        run_uninstall_inner(args, project_root)
    })
}

fn run_uninstall_inner(args: SkillUninstallArgs, project_root: PathBuf) -> Result<()> {
    let target_root = agentsync::skills::paths::validate_skill_target_root(&project_root)?;

    let skill_id = &args.skill_id;

    // Validate skill_id to prevent path traversal or invalid path segments
    validate_skill_id(skill_id)?;

    let result = agentsync::skills::uninstall::uninstall_skill(skill_id, &target_root);

    let mode = output::output_mode(args.json);
    match result {
        Ok(()) => {
            match mode {
                OutputMode::Json => {
                    let output = serde_json::json!({
                        "id": skill_id,
                        "status": "uninstalled"
                    });
                    println!("{}", serde_json::to_string(&output)?);
                }
                OutputMode::Human { use_color } => {
                    println!(
                        "{}",
                        render_skill_action_success("uninstalled", skill_id, use_color)
                    );
                }
            }
            Ok(())
        }
        Err(e) => {
            let err_string = e.to_string();
            let (code, remediation) = match &e {
                agentsync::skills::uninstall::SkillUninstallError::NotFound(_) => (
                    "skill_not_found",
                    "Skill is not installed. Check .agents/skills/ directory for installed skills.",
                ),
                agentsync::skills::uninstall::SkillUninstallError::Validation(_) => (
                    "validation_error",
                    "Ensure the skill ID is valid (no special characters, not '.' or '..')",
                ),
                _ => (
                    "uninstall_error",
                    "Ensure you have proper permissions to remove files",
                ),
            };

            match mode {
                OutputMode::Json => {
                    let output = serde_json::json!({
                        "error": err_string,
                        "code": code,
                        "remediation": remediation
                    });
                    println!("{}", serde_json::to_string(&output)?);
                    Err(anyhow::anyhow!(e))
                }
                OutputMode::Human { use_color } => {
                    error!(%code, %err_string, "Uninstall failed");
                    for line in
                        render_skill_action_failure(skill_id, &err_string, remediation, use_color)
                    {
                        println!("{line}");
                    }
                    Err(anyhow::anyhow!(e))
                }
            }
        }
    }
}

fn resolve_source(
    skill_id: &str,
    source_arg: Option<String>,
    project_root: &Path,
) -> Result<String> {
    if let Some(s) = source_arg {
        // Check if it's a GitHub URL that needs conversion to ZIP format
        if let Some(github_url) = try_convert_github_url(&s) {
            tracing::info!(
                original = %agentsync::logging::redact_url(&s),
                converted = %agentsync::logging::redact_url(&github_url),
                "Converted GitHub URL to ZIP format"
            );
            return Ok(github_url);
        }
        return Ok(s);
    }

    // If it doesn't look like a URL or a path, try to resolve via skills.sh
    if !skill_id.contains("://") && !skill_id.starts_with('/') && !skill_id.starts_with('.') {
        let catalog = EmbeddedSkillCatalog::default();
        if let Some(definition) = catalog.get_skill_definition_by_local_id(skill_id) {
            let provider = SkillsShProvider;
            return resolve_catalog_install_source(
                &catalog,
                &provider,
                &definition.provider_skill_id,
                &definition.local_skill_id,
                Some(project_root),
            )
            .map_err(|e| {
                tracing::warn!(skill_id = %skill_id, provider_skill_id = %definition.provider_skill_id, ?e, "Failed to resolve catalog skill via skills provider");
                anyhow::anyhow!(
                    "failed to resolve skill '{}' via provider '{}': {}",
                    skill_id,
                    definition.provider_skill_id,
                    e
                )
            });
        }

        let provider = SkillsShProvider;
        match provider.resolve(skill_id) {
            Ok(info) => Ok(info.download_url),
            Err(e) => {
                tracing::warn!(%skill_id, ?e, "Failed to resolve skill via skills.sh");
                Err(anyhow::anyhow!(
                    "failed to resolve skill '{}' via skills.sh: {}",
                    skill_id,
                    e
                ))
            }
        }
    } else {
        Ok(skill_id.to_string())
    }
}

fn infer_install_source_format(source: &str) -> String {
    if source.starts_with("http://") || source.starts_with("https://") {
        if source.ends_with(".tar.gz") || source.ends_with(".tgz") {
            return "tar.gz".to_string();
        }

        if source.ends_with(".zip") {
            return "zip".to_string();
        }

        return "url".to_string();
    }

    "dir".to_string()
}

/// Attempts to convert a GitHub URL to a downloadable ZIP URL.
///
/// Supports the following GitHub URL formats:
/// - `https://github.com/owner/repo` → `https://github.com/owner/repo/archive/HEAD.zip`
/// - `https://github.com/owner/repo/tree/branch/path` → `https://github.com/owner/repo/archive/refs/heads/branch.zip#path`
/// - `https://github.com/owner/repo/blob/branch/path/file` → `https://github.com/owner/repo/archive/refs/heads/branch.zip#path`
///
/// **Limitation:** Branch names containing slashes (e.g., `feature/auth`) cannot be reliably
/// distinguished from subpaths without accessing the GitHub API. In such cases, the function
/// assumes the first segment after `tree/` or `blob/` is the branch name. For branches with
/// slashes, the resulting URL may be incorrect. If API access becomes available in the future,
/// this function could use the GitHub refs API to resolve the correct branch name via
/// longest-prefix matching.
///
/// Returns `None` if the URL is not a GitHub URL or already points to an archive.
fn try_convert_github_url(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;

    let path = parsed.path();
    if path.ends_with(".zip") || path.ends_with(".tar.gz") || path.ends_with(".tgz") {
        return None;
    }

    if parsed.host_str() != Some("github.com") {
        return None;
    }

    let segments: Vec<&str> = parsed
        .path_segments()
        .map(|s| s.collect())
        .unwrap_or_default();

    if segments.len() < 2 {
        return None;
    }

    let owner = segments[0];
    let repo = segments[1];

    if segments.len() >= 4 && (segments[2] == "tree" || segments[2] == "blob") {
        return convert_github_tree_blob_url(owner, repo, &segments);
    }

    if segments.len() == 2 || (segments.len() > 2 && segments[2].is_empty()) {
        return Some(format!(
            "https://github.com/{}/{}/archive/HEAD.zip",
            owner, repo
        ));
    }

    None
}

fn convert_github_tree_blob_url(owner: &str, repo: &str, segments: &[&str]) -> Option<String> {
    let branch = segments[3];
    let subpath = segments[4..].join("/");

    let final_subpath = if segments[2] == "blob" {
        resolve_blob_subpath(&subpath)
    } else {
        subpath
    };

    let mut zip_url = format!(
        "https://github.com/{}/{}/archive/refs/heads/{}.zip",
        owner, repo, branch
    );

    if !final_subpath.is_empty() {
        zip_url.push('#');
        zip_url.push_str(&final_subpath);
    }

    Some(zip_url)
}

fn resolve_blob_subpath(subpath: &str) -> String {
    if subpath.contains('/') {
        let path_parts: Vec<&str> = subpath.split('/').collect();
        if path_parts.len() > 1 {
            path_parts[..path_parts.len() - 1].join("/")
        } else {
            subpath.to_string()
        }
    } else {
        String::new()
    }
}

fn remediation_for_error(msg: &str) -> &str {
    if msg.contains("manifest") {
        "Check the SKILL.md syntax, frontmatter, and ensure the 'name' field matches requirements. See agentsync docs/spec for manifest schema."
    } else if msg.contains("network") || msg.contains("download") || msg.contains("HTTP") {
        "Check your network connection and ensure the skill source URL is correct."
    } else if msg.contains("archive") {
        "Verify the skill archive is a valid zip or tar.gz. Try re-downloading or using a fresh archive."
    } else if msg.contains("permission") {
        "Check your file permissions or try running as administrator/root."
    } else if msg.contains("registry") {
        "There was a problem updating the registry. Ensure you have write access and the registry file isn't corrupted."
    } else {
        "See above error message. If unsure, run with increased verbosity or check the documentation."
    }
}

fn validate_skill_id(skill_id: &str) -> Result<()> {
    if skill_id.is_empty() {
        return Err(anyhow::anyhow!("skill id must not be empty"));
    }

    // SECURITY: Use a strict whitelist for skill IDs to prevent path traversal
    // or other filesystem-related attacks. Only alphanumeric, hyphens, and underscores are allowed.
    // This is more restrictive than standard filesystem rules but safe for our use case.
    if !skill_id
        .chars()
        .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    {
        return Err(anyhow::anyhow!(
            "invalid skill id: only alphanumeric characters, hyphens, and underscores are allowed: {}",
            skill_id
        ));
    }

    // Double check with component analysis for defense-in-depth
    let p = Path::new(skill_id);
    let mut components = p.components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err(anyhow::anyhow!(
            "invalid skill id: must be a single safe path segment: {}",
            skill_id
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentsync::skills::catalog::{CatalogSkillMetadata, EmbeddedSkillCatalog};
    use agentsync::skills::suggest::{
        DetectionConfidence, DetectionEvidence, SkillSuggestion, SuggestResponse, SuggestSummary,
        TechnologyDetection, TechnologyId,
    };
    use std::sync::{Arc, Mutex};

    static SOURCE_ENV_LOCK: Mutex<()> = Mutex::new(());

    const SOURCE_OVERRIDE_ENV_VARS: [&str; 2] = [
        "AGENTSYNC_LOCAL_SKILLS_REPO",
        "AGENTSYNC_TEST_SKILL_SOURCE_DIR",
    ];

    struct SourceOverrideEnvGuard {
        previous: [(&'static str, Option<std::ffi::OsString>); 2],
    }

    impl SourceOverrideEnvGuard {
        fn new() -> Self {
            let previous = SOURCE_OVERRIDE_ENV_VARS.map(|name| (name, std::env::var_os(name)));
            for name in SOURCE_OVERRIDE_ENV_VARS {
                unsafe { std::env::remove_var(name) };
            }
            Self { previous }
        }
    }

    impl Drop for SourceOverrideEnvGuard {
        fn drop(&mut self) {
            for (name, value) in &mut self.previous {
                match value.take() {
                    Some(value) => unsafe { std::env::set_var(*name, value) },
                    None => unsafe { std::env::remove_var(*name) },
                }
            }
        }
    }

    #[test]
    fn validate_skill_id_accepts_simple_names() {
        assert!(validate_skill_id("weather-skill").is_ok());
        assert!(validate_skill_id("hello").is_ok());
        assert!(validate_skill_id("a").is_ok());
        assert!(validate_skill_id("skill_123").is_ok());
    }

    #[test]
    fn validate_skill_id_rejects_invalid_inputs() {
        // empty
        assert!(validate_skill_id("").is_err());

        // separators
        assert!(validate_skill_id("foo/bar").is_err());
        assert!(validate_skill_id("foo\\bar").is_err());

        // relative/cur/parent
        assert!(validate_skill_id(".").is_err());
        assert!(validate_skill_id("..").is_err());

        // absolute path (unix)
        assert!(validate_skill_id("/abs/path").is_err());

        // absolute path (windows)
        assert!(validate_skill_id("C:\\path").is_err());
        assert!(validate_skill_id("C:/path").is_err());
    }

    #[test]
    fn direct_catalog_install_resolution_uses_the_sibling_agents_skills_checkout() {
        let _lock = SOURCE_ENV_LOCK.lock().unwrap();
        let _env = SourceOverrideEnvGuard::new();
        let root = tempfile::TempDir::new().unwrap();
        let project_root = root.path().join("project");
        let source = root
            .path()
            .join("agents-skills")
            .join("skills")
            .join("drizzle-orm");
        std::fs::create_dir_all(&source).unwrap();

        let resolved = resolve_source("drizzle-orm", None, &project_root).unwrap();

        assert_eq!(resolved, source.display().to_string());
    }

    #[test]
    fn suggestion_catalog_install_resolution_uses_the_project_root() {
        let _lock = SOURCE_ENV_LOCK.lock().unwrap();
        let _env = SourceOverrideEnvGuard::new();
        let root = tempfile::TempDir::new().unwrap();
        let project_root = root.path().join("project");
        let source = root
            .path()
            .join("agents-skills")
            .join("skills")
            .join("pydantic");
        std::fs::create_dir_all(&source).unwrap();

        let provider = SuggestInstallProvider::new(&project_root);
        let resolved = provider.resolve("dallay/agents-skills/pydantic").unwrap();

        assert_eq!(resolved.download_url, source.display().to_string());
        assert_eq!(resolved.format, "dir");
    }

    #[test]
    fn inventory_empty_project_is_successful_and_read_only() {
        let root = tempfile::TempDir::new().unwrap();
        let response = skill_inventory(root.path()).unwrap();
        assert_eq!(response.schema_version, 1);
        assert!(response.skills.is_empty());
        assert!(response.diagnostics.is_empty());
        assert!(!root.path().join(".agents/skills").exists());
    }

    #[test]
    fn inventory_reports_registry_entries_without_files() {
        let root = tempfile::TempDir::new().unwrap();
        let skills = root.path().join(".agents/skills");
        std::fs::create_dir_all(&skills).unwrap();
        std::fs::write(
            skills.join("registry.json"),
            r#"{"schemaVersion":1,"skills":{"gone":{"name":"gone","version":null,"description":null,"provider":"source","source":"https://example.test/repo","installedAt":null,"files":null,"manifestHash":null}}}"#,
        ).unwrap();
        let inventory = skill_inventory(root.path()).unwrap();
        assert_eq!(inventory.skills.len(), 1);
        assert_eq!(inventory.skills[0].state, "missing");
        assert_eq!(inventory.skills[0].source_kind, "direct");
    }

    #[test]
    fn inventory_classifies_registry_only_marketplace_entries_as_plugin() {
        let entry: registry::SkillEntry = serde_json::from_value(serde_json::json!({
            "marketplace": "team-marketplace"
        }))
        .unwrap();
        assert_eq!(inventory_source_kind(Some(&entry)), "plugin");
    }

    #[test]
    fn inventory_rejects_corrupted_registry() {
        let root = tempfile::TempDir::new().unwrap();
        let skills = root.path().join(".agents/skills");
        std::fs::create_dir_all(&skills).unwrap();
        std::fs::write(skills.join("registry.json"), "not json").unwrap();
        assert!(skill_inventory(root.path()).is_err());
    }

    #[test]
    fn inventory_reports_duplicate_manifest_ids() {
        let root = tempfile::TempDir::new().unwrap();
        let skills = root.path().join(".agents/skills");
        for directory in ["first", "second"] {
            let path = skills.join(directory);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join("SKILL.md"), "---\nname: same-id\n---\n").unwrap();
        }
        let inventory = skill_inventory(root.path()).unwrap();
        assert!(
            inventory
                .skills
                .iter()
                .all(|entry| entry.state == "duplicate_id")
        );
        assert!(
            inventory
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.contains("duplicate skill ID"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn inventory_skips_live_symlinked_skill_directories() {
        use std::os::unix::fs::symlink;

        let root = tempfile::TempDir::new().unwrap();
        let target = root.path().join("external-skill");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("SKILL.md"), "---\nname: external-skill\n---\n").unwrap();
        let skills = root.path().join(".agents/skills");
        std::fs::create_dir_all(&skills).unwrap();
        symlink(&target, skills.join("linked-skill")).unwrap();

        let inventory = skill_inventory(root.path()).unwrap();
        assert!(inventory.skills.is_empty());
        assert!(inventory.diagnostics.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn inventory_reports_broken_symlink() {
        use std::os::unix::fs::symlink;

        let root = tempfile::TempDir::new().unwrap();
        let skills = root.path().join(".agents/skills");
        std::fs::create_dir_all(&skills).unwrap();
        symlink("missing-target", skills.join("dangling")).unwrap();
        let inventory = skill_inventory(root.path()).unwrap();
        assert_eq!(inventory.skills[0].state, "broken_symlink");
        assert_eq!(inventory.skills[0].id, "dangling");
    }

    #[test]
    fn inventory_reports_unregistered_skill_and_malformed_manifest() {
        let root = tempfile::TempDir::new().unwrap();
        let skill = root.path().join(".agents/skills/local-skill");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(skill.join("SKILL.md"), "not frontmatter").unwrap();
        let response = skill_inventory(root.path()).unwrap();
        assert_eq!(response.skills.len(), 1);
        assert_eq!(response.skills[0].id, "local-skill");
        assert_eq!(response.skills[0].source_kind, "manual/untracked");
        assert_eq!(response.skills[0].state, "malformed");
        assert_eq!(response.skills[0].version, None);
        assert!(!response.diagnostics.is_empty());
    }

    #[test]
    fn github_url_converter_simple_repo() {
        let result = try_convert_github_url("https://github.com/obra/superpowers");
        assert_eq!(
            result,
            Some("https://github.com/obra/superpowers/archive/HEAD.zip".to_string())
        );
    }

    #[test]
    fn github_url_converter_tree_with_subpath() {
        let result = try_convert_github_url(
            "https://github.com/obra/superpowers/tree/main/skills/systematic-debugging",
        );
        assert_eq!(
            result,
            Some("https://github.com/obra/superpowers/archive/refs/heads/main.zip#skills/systematic-debugging".to_string())
        );
    }

    #[test]
    fn github_url_converter_blob_extracts_directory() {
        // Blob URLs should extract the parent directory
        let result = try_convert_github_url(
            "https://github.com/obra/superpowers/blob/main/skills/systematic-debugging/SKILL.md",
        );
        assert_eq!(
            result,
            Some("https://github.com/obra/superpowers/archive/refs/heads/main.zip#skills/systematic-debugging".to_string())
        );
    }

    #[test]
    fn github_url_converter_already_zip_returns_none() {
        // Already a ZIP URL should return None
        let result = try_convert_github_url(
            "https://github.com/obra/superpowers/archive/refs/heads/main.zip",
        );
        assert_eq!(result, None);
    }

    #[test]
    fn github_url_converter_tar_gz_returns_none() {
        // Already a tar.gz URL should return None
        let result = try_convert_github_url("https://example.com/archive.tar.gz");
        assert_eq!(result, None);
    }

    #[test]
    fn github_url_converter_non_github_returns_none() {
        // Non-GitHub URLs should return None
        let result = try_convert_github_url("https://gitlab.com/user/repo");
        assert_eq!(result, None);
    }

    #[test]
    fn github_url_converter_tree_deeply_nested() {
        // Deeply nested paths
        let result = try_convert_github_url(
            "https://github.com/owner/repo/tree/develop/skills/category/my-skill",
        );
        assert_eq!(
            result,
            Some("https://github.com/owner/repo/archive/refs/heads/develop.zip#skills/category/my-skill".to_string())
        );
    }

    #[test]
    fn github_url_converter_blob_root_file() {
        // Blob URL pointing to a file at repository root should return ZIP URL without fragment
        let result = try_convert_github_url("https://github.com/owner/repo/blob/main/README.md");
        assert_eq!(
            result,
            Some("https://github.com/owner/repo/archive/refs/heads/main.zip".to_string())
        );
    }

    #[test]
    fn github_url_converter_zip_with_query_string() {
        // ZIP URL with query string should return None (already an archive)
        let result =
            try_convert_github_url("https://github.com/owner/repo/archive/HEAD.zip?token=abc123");
        assert_eq!(result, None);
    }

    #[test]
    fn github_url_converter_zip_with_fragment() {
        // ZIP URL with fragment should return None (already an archive)
        let result =
            try_convert_github_url("https://github.com/owner/repo/archive/HEAD.zip#subpath");
        assert_eq!(result, None);
    }

    #[test]
    fn skill_action_success_uses_shared_label_shape() {
        assert_eq!(
            render_skill_action_success("installed", "rust-async-patterns", false),
            "✔ installed rust-async-patterns"
        );
    }

    #[test]
    fn skill_action_failure_indents_hint() {
        assert_eq!(
            render_skill_action_failure(
                "rust-async-patterns",
                "simulated failure",
                "Check permissions and try again.",
                false,
            ),
            vec![
                "✗ failed rust-async-patterns: simulated failure".to_string(),
                "  Hint: Check permissions and try again.".to_string(),
            ]
        );
    }

    #[test]
    fn skill_suggest_human_uses_headings_and_summary_counts() {
        let response = SuggestResponse {
            detections: vec![TechnologyDetection {
                technology: TechnologyId::new("rust"),
                confidence: DetectionConfidence::High,
                root_relative_paths: vec![PathBuf::from("Cargo.toml")],
                evidence: vec![DetectionEvidence {
                    marker: "Cargo.toml".to_string(),
                    path: PathBuf::from("Cargo.toml"),
                    notes: None,
                }],
            }],
            recommendations: vec![{
                let catalog = EmbeddedSkillCatalog::default();
                let metadata = CatalogSkillMetadata {
                    skill_id: "rust-async-patterns".to_string(),
                    provider_skill_id: "dallay/rust-async-patterns".to_string(),
                    title: "Rust async programming patterns".to_string(),
                    summary: "Master Rust async programming with Tokio.".to_string(),
                };
                let mut suggestion = SkillSuggestion::new(&metadata, &catalog);
                suggestion.reasons = vec!["detected rust".to_string()];
                suggestion.matched_technologies = vec![TechnologyId::new("rust")];
                suggestion
            }],
            summary: SuggestSummary {
                detected_count: 1,
                recommended_count: 1,
                installable_count: 1,
            },
        };

        let output = render_skill_suggest_human(&response, false);
        assert!(output.contains("➤ Detected technologies"), "{output}");
        assert!(output.contains("  rust (high): Cargo.toml"), "{output}");
        assert!(output.contains("➤ Recommended skills"), "{output}");
        assert!(
            output.contains(
                "  rust-async-patterns — Rust async programming patterns [not installed]"
            ),
            "{output}"
        );
        assert!(
            output.contains("    Master Rust async programming with Tokio."),
            "{output}"
        );
        assert!(output.contains("    reason: detected rust"), "{output}");
        assert!(output.contains("➤ Summary"), "{output}");
        assert!(output.contains("  Detected: 1"), "{output}");
        assert!(output.contains("  Recommended: 1"), "{output}");
        assert!(output.contains("  Installable: 1"), "{output}");
    }

    #[test]
    fn skill_suggest_human_reports_none_when_empty() {
        let response = SuggestResponse {
            detections: Vec::new(),
            recommendations: Vec::new(),
            summary: SuggestSummary {
                detected_count: 0,
                recommended_count: 0,
                installable_count: 0,
            },
        };

        assert_eq!(
            render_skill_suggest_human(&response, false),
            "➤ Detected technologies\n  none\n\n➤ Recommended skills\n  none\n\n➤ Summary\n  Detected: 0\n  Recommended: 0\n  Installable: 0"
        );
    }

    #[test]
    fn skill_command_error_renders_failure_and_hint() {
        assert_eq!(
            render_skill_command_error("project root is unreadable", "Check permissions", false),
            vec![
                "✗ error project root is unreadable".to_string(),
                "  Hint: Check permissions".to_string(),
            ]
        );
    }

    #[test]
    fn suggest_install_batch_start_uses_heading_shape() {
        assert_eq!(
            render_suggest_install_batch_start(SuggestInstallMode::InstallAll, 2, false),
            vec![
                "➤ Install recommendations".to_string(),
                "  Installing 2 recommended skills...".to_string(),
            ]
        );
        assert_eq!(
            render_suggest_install_batch_start(SuggestInstallMode::Interactive, 1, false),
            vec![
                "➤ Install recommendations".to_string(),
                "  Installing 1 selected recommended skill...".to_string(),
            ]
        );
    }

    #[test]
    fn suggest_install_output_mode_prefers_json() {
        assert_eq!(
            detect_suggest_install_output_mode(true, true, None, None, Some("xterm-256color")),
            SuggestInstallOutputMode::Json
        );
    }

    #[test]
    fn suggest_install_output_mode_falls_back_to_human_line_without_tty() {
        assert_eq!(
            detect_suggest_install_output_mode(false, false, None, None, Some("xterm-256color")),
            SuggestInstallOutputMode::HumanLine { use_color: false }
        );
    }

    #[test]
    fn suggest_install_output_mode_selects_human_live_for_tty_by_default() {
        assert_eq!(
            detect_suggest_install_output_mode(false, true, None, None, Some("xterm-256color")),
            SuggestInstallOutputMode::HumanLive { use_color: true }
        );
    }

    #[test]
    fn suggest_install_output_mode_honors_no_color() {
        assert_eq!(
            detect_suggest_install_output_mode(
                false,
                true,
                Some("1"),
                None,
                Some("xterm-256color")
            ),
            SuggestInstallOutputMode::HumanLive { use_color: false }
        );
    }

    #[test]
    fn suggest_install_output_mode_honors_clicolor_zero() {
        assert_eq!(
            detect_suggest_install_output_mode(
                false,
                true,
                None,
                Some("0"),
                Some("xterm-256color")
            ),
            SuggestInstallOutputMode::HumanLive { use_color: false }
        );
    }

    #[test]
    fn suggest_install_output_mode_falls_back_to_human_line_for_dumb_term() {
        assert_eq!(
            detect_suggest_install_output_mode(false, true, None, None, Some("dumb")),
            SuggestInstallOutputMode::HumanLine { use_color: false }
        );
    }

    #[test]
    fn suggest_install_completion_summary_reports_explicit_counts_for_mixed_results() {
        let response = SuggestInstallJsonResponse {
            suggest: agentsync::skills::suggest::SuggestJsonResponse {
                detections: Vec::new(),
                recommendations: Vec::new(),
                summary: agentsync::skills::suggest::SuggestSummary {
                    detected_count: 0,
                    recommended_count: 3,
                    installable_count: 3,
                },
            },
            mode: SuggestInstallMode::InstallAll,
            selected_skill_ids: vec!["a".to_string(), "b".to_string(), "c".to_string()],
            results: vec![
                agentsync::skills::suggest::SuggestInstallResult {
                    skill_id: "a".to_string(),
                    provider_skill_id: "dallay/test-a".to_string(),
                    status: SuggestInstallStatus::Installed,
                    error_message: None,
                },
                agentsync::skills::suggest::SuggestInstallResult {
                    skill_id: "b".to_string(),
                    provider_skill_id: "dallay/test-b".to_string(),
                    status: SuggestInstallStatus::AlreadyInstalled,
                    error_message: None,
                },
                agentsync::skills::suggest::SuggestInstallResult {
                    skill_id: "c".to_string(),
                    provider_skill_id: "dallay/test-c".to_string(),
                    status: SuggestInstallStatus::Failed,
                    error_message: Some("simulated install failure".to_string()),
                },
            ],
        };

        let summary = render_suggest_install_completion_summary(&response, false);
        assert!(
            summary.contains("Recommendation install summary"),
            "{summary}"
        );
        assert!(summary.contains("Installed: 1"), "{summary}");
        assert!(summary.contains("Already installed: 1"), "{summary}");
        assert!(summary.contains("Failed: 1"), "{summary}");
        assert!(summary.contains("Failure details:"), "{summary}");
        assert!(
            summary.contains("- c: simulated install failure"),
            "{summary}"
        );
    }

    #[test]
    fn suggest_install_completion_summary_reports_nothing_installable_with_explicit_counts() {
        let response = SuggestInstallJsonResponse {
            suggest: agentsync::skills::suggest::SuggestJsonResponse {
                detections: Vec::new(),
                recommendations: Vec::new(),
                summary: agentsync::skills::suggest::SuggestSummary {
                    detected_count: 0,
                    recommended_count: 2,
                    installable_count: 0,
                },
            },
            mode: SuggestInstallMode::InstallAll,
            selected_skill_ids: vec!["a".to_string(), "b".to_string()],
            results: vec![
                agentsync::skills::suggest::SuggestInstallResult {
                    skill_id: "a".to_string(),
                    provider_skill_id: "dallay/test-a".to_string(),
                    status: SuggestInstallStatus::AlreadyInstalled,
                    error_message: None,
                },
                agentsync::skills::suggest::SuggestInstallResult {
                    skill_id: "b".to_string(),
                    provider_skill_id: "dallay/test-b".to_string(),
                    status: SuggestInstallStatus::AlreadyInstalled,
                    error_message: None,
                },
            ],
        };

        let summary = render_suggest_install_completion_summary(&response, false);
        assert!(
            summary.contains("Recommendation install summary"),
            "{summary}"
        );
        assert!(summary.contains("Installed: 0"), "{summary}");
        assert!(summary.contains("Already installed: 2"), "{summary}");
        assert!(summary.contains("Failed: 0"), "{summary}");
        assert!(
            summary.contains("Note: nothing installable to do."),
            "{summary}"
        );
    }

    #[test]
    fn suggest_install_completion_summary_reports_nothing_installable_for_install_all_with_no_selection()
     {
        let response = SuggestInstallJsonResponse {
            suggest: agentsync::skills::suggest::SuggestJsonResponse {
                detections: Vec::new(),
                recommendations: Vec::new(),
                summary: agentsync::skills::suggest::SuggestSummary {
                    detected_count: 0,
                    recommended_count: 0,
                    installable_count: 0,
                },
            },
            mode: SuggestInstallMode::InstallAll,
            selected_skill_ids: Vec::new(),
            results: Vec::new(),
        };

        let summary = render_suggest_install_completion_summary(&response, false);
        assert!(
            summary.contains("Note: nothing installable to do."),
            "{summary}"
        );
        assert!(!summary.contains("Note: nothing selected."), "{summary}");
    }

    #[derive(Clone, Default)]
    struct RecordingLiveWriter {
        output: Arc<Mutex<String>>,
    }

    impl RecordingLiveWriter {
        fn snapshot(&self) -> String {
            self.output.lock().unwrap().clone()
        }
    }

    impl SuggestInstallLiveWriter for RecordingLiveWriter {
        fn write_str(&mut self, text: &str) {
            self.output.lock().unwrap().push_str(text);
        }

        fn flush(&mut self) {}
    }

    #[test]
    fn suggest_install_live_reporter_finalize_cleans_up_partial_spinner_frame() {
        let writer = RecordingLiveWriter::default();
        let mut reporter = SuggestInstallLiveReporter::with_writer(
            false,
            Box::new(writer.clone()),
            Duration::from_millis(10),
        );

        reporter.on_event(SuggestInstallProgressEvent::Resolving {
            skill_id: "rust-async-patterns".to_string(),
        });
        std::thread::sleep(Duration::from_millis(25));
        reporter.finalize();

        let output = writer.snapshot();
        assert!(
            output.contains("resolving rust-async-patterns"),
            "{output:?}"
        );
        assert!(output.ends_with('\n'), "{output:?}");
    }

    // Tests for output mode detection
    #[test]
    fn detect_suggest_install_output_mode_json_when_json_flag_true() {
        // Even with TTY, JSON should be preferred when json=true
        let mode = detect_suggest_install_output_mode(true, true, None, None, None);
        assert!(matches!(mode, SuggestInstallOutputMode::Json));
    }

    #[test]
    fn detect_suggest_install_output_mode_human_live_when_tty() {
        // With TTY and no json, should be HumanLive
        let mode = detect_suggest_install_output_mode(false, true, None, None, None);
        assert!(matches!(
            mode,
            SuggestInstallOutputMode::HumanLive { use_color: true }
        ));
    }

    #[test]
    fn detect_suggest_install_output_mode_human_line_when_no_tty() {
        // Without TTY, should be HumanLine
        let mode = detect_suggest_install_output_mode(false, false, None, None, None);
        assert!(matches!(
            mode,
            SuggestInstallOutputMode::HumanLine { use_color: false }
        ));
    }

    #[test]
    fn detect_suggest_install_output_mode_human_line_when_dumb_term() {
        // With "dumb" term, should be HumanLine (not live)
        let mode = detect_suggest_install_output_mode(false, true, None, None, Some("dumb"));
        assert!(matches!(
            mode,
            SuggestInstallOutputMode::HumanLine { use_color: false }
        ));
    }

    #[test]
    fn detect_suggest_install_output_mode_no_color_with_no_color_env() {
        // NO_COLOR=1 should disable color even with TTY
        let mode = detect_suggest_install_output_mode(false, true, Some("1"), None, None);
        assert!(matches!(
            mode,
            SuggestInstallOutputMode::HumanLive { use_color: false }
        ));
    }

    #[test]
    fn detect_suggest_install_output_mode_no_color_with_clicolor_zero() {
        // CLICOLOR=0 should disable color
        let mode = detect_suggest_install_output_mode(false, true, None, Some("0"), None);
        assert!(matches!(
            mode,
            SuggestInstallOutputMode::HumanLive { use_color: false }
        ));
    }

    #[test]
    fn detect_suggest_install_output_mode_color_with_clicolor_nonzero() {
        // CLICOLOR non-zero enables color
        let mode = detect_suggest_install_output_mode(false, true, None, Some("1"), None);
        assert!(matches!(
            mode,
            SuggestInstallOutputMode::HumanLive { use_color: true }
        ));
    }

    #[test]
    fn detect_suggest_install_output_mode_json_stays_json_without_tty() {
        let mode =
            detect_suggest_install_output_mode(true, false, Some("1"), Some("0"), Some("dumb"));
        assert!(matches!(mode, SuggestInstallOutputMode::Json));
    }

    // Tests for skill_id validation
    #[test]
    fn validate_skill_id_rejects_dotdot() {
        let result = validate_skill_id("..");
        assert!(result.is_err());
    }

    #[test]
    fn validate_skill_id_rejects_dot() {
        let result = validate_skill_id(".");
        assert!(result.is_err());
    }

    #[test]
    fn validate_skill_id_rejects_triple_dot() {
        let result = validate_skill_id("...");
        assert!(result.is_err());
    }

    #[test]
    fn validate_skill_id_rejects_special_chars() {
        assert!(validate_skill_id("skill@123").is_err());
        assert!(validate_skill_id("skill!").is_err());
        assert!(validate_skill_id("skill ").is_err());
    }

    // Tests for remediation_for_error
    #[test]
    fn remediation_for_error_manifest() {
        let msg = "failed to parse manifest";
        let remediation = remediation_for_error(msg);
        assert!(remediation.contains("manifest"));
    }

    #[test]
    fn remediation_for_error_network() {
        let msg = "network error: connection refused";
        let remediation = remediation_for_error(msg);
        assert!(remediation.contains("network"));
    }

    #[test]
    fn remediation_for_error_download() {
        let msg = "download failed";
        let remediation = remediation_for_error(msg);
        assert!(remediation.contains("network"));
    }

    #[test]
    fn remediation_for_error_archive() {
        let msg = "invalid archive format";
        let remediation = remediation_for_error(msg);
        assert!(remediation.contains("archive"));
    }

    #[test]
    fn remediation_for_error_permission() {
        let msg = "permission denied";
        let remediation = remediation_for_error(msg);
        assert!(remediation.contains("permission"));
    }

    #[test]
    fn remediation_for_error_fallback() {
        let msg = "some unknown error";
        let remediation = remediation_for_error(msg);
        assert!(remediation.contains("above error"));
    }

    #[test]
    fn skill_finding_location_includes_span_and_escapes_terminal_controls() {
        let mut finding = Diagnostic {
            rule_id: "test-rule".into(),
            target: None,
            severity: Severity::Error,
            fingerprint: String::new(),
            source_path: "skill\nname/SKILL.md".into(),
            span: Some(agentsync::diagnostics::Span {
                line: 2,
                column: Some(3),
                byte_offset: Some(10),
            }),
            message: "untrusted\nmessage".into(),
            evidence: None,
        };

        assert_eq!(
            skill_finding_location(&finding),
            "skill\\nname/SKILL.md:2:3"
        );
        assert_eq!(
            escape_skill_test_terminal_controls(&finding.message),
            "untrusted\\nmessage"
        );

        finding.span.as_mut().unwrap().column = None;
        assert_eq!(skill_finding_location(&finding), "skill\\nname/SKILL.md:2");
    }
}
