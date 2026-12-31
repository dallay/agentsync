use agentsync::config::ConfigNotFoundError;
use agentsync::logging::LogFormat;
use colored::Colorize;
use serde::Serialize;
use std::io::IsTerminal;

/// Semantic kind for a status label. Determines color when color is enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelKind {
    Info,
    Warning,
    Success,
    Failure,
    #[allow(dead_code)]
    Muted,
}

/// Output mode for commands that support machine-readable JSON and human output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputMode {
    Json,
    Human { use_color: bool },
}

/// Formatter for human-readable command output.
///
/// When `use_color` is true, applies ANSI styling via the `colored` crate.
/// When false, returns plain text preserving Unicode symbols.
#[derive(Debug, Clone, Copy)]
pub struct HumanFormatter {
    use_color: bool,
}

impl HumanFormatter {
    pub fn new(use_color: bool) -> Self {
        Self { use_color }
    }

    /// Format a status label: "{symbol} {label}" with color per kind.
    pub fn format_label(&self, symbol: &str, label: &str, kind: LabelKind) -> String {
        let text = format!("{symbol} {label}");
        self.style_by_kind(text, kind, true)
    }

    /// Format a heading: bold when color is enabled, plain otherwise.
    pub fn format_heading(&self, heading: &str) -> String {
        if self.use_color {
            heading.bold().to_string()
        } else {
            heading.to_string()
        }
    }

    /// Format subdued text for details that should not dominate the output.
    #[allow(dead_code)]
    pub fn format_muted(&self, text: &str) -> String {
        if self.use_color {
            text.dimmed().to_string()
        } else {
            text.to_string()
        }
    }

    /// Format a key/value line as "label: value", with a muted label when color is enabled.
    #[allow(dead_code)]
    pub fn format_key_value(&self, label: &str, value: &str) -> String {
        let formatted_label = if self.use_color {
            label.dimmed().to_string()
        } else {
            label.to_string()
        };
        format!("{formatted_label}: {value}")
    }

    /// Format a summary line as "label: value", styling the value by semantic kind.
    #[allow(dead_code)]
    pub fn format_summary_line(&self, label: &str, value: &str, kind: LabelKind) -> String {
        let formatted_value = self.style_by_kind(value.to_string(), kind, false);
        self.format_key_value(label, &formatted_value)
    }

    /// Format a hint line using the existing arrow convention.
    #[allow(dead_code)]
    pub fn format_hint(&self, text: &str) -> String {
        let arrow = if self.use_color {
            "↳".blue().to_string()
        } else {
            "↳".to_string()
        };
        format!("{arrow} {text}")
    }

    fn style_by_kind(&self, text: String, kind: LabelKind, bold: bool) -> String {
        if !self.use_color {
            return text;
        }

        match (kind, bold) {
            (LabelKind::Info, true) => text.cyan().bold().to_string(),
            (LabelKind::Warning, true) => text.yellow().bold().to_string(),
            (LabelKind::Success, true) => text.green().bold().to_string(),
            (LabelKind::Failure, true) => text.red().bold().to_string(),
            (LabelKind::Muted, true) => text.dimmed().bold().to_string(),
            (LabelKind::Info, false) => text.cyan().to_string(),
            (LabelKind::Warning, false) => text.yellow().to_string(),
            (LabelKind::Success, false) => text.green().to_string(),
            (LabelKind::Failure, false) => text.red().to_string(),
            (LabelKind::Muted, false) => text.dimmed().to_string(),
        }
    }
}

/// Detect output mode from CLI flags and environment.
///
/// Pure function — accepts pre-read values for testability.
/// The `json` flag takes absolute priority.
/// Color is enabled only when stdout is a TTY AND none of the
/// NO_COLOR / CLICOLOR=0 / TERM=dumb overrides are active.
pub fn detect_output_mode(
    json: bool,
    stdout_is_tty: bool,
    no_color: Option<&str>,
    clicolor: Option<&str>,
    term: Option<&str>,
) -> OutputMode {
    if json {
        return OutputMode::Json;
    }
    let no_color_set = no_color.is_some_and(|v| !v.is_empty());
    let clicolor_zero = clicolor.is_some_and(|v| v == "0");
    let dumb_term = term.is_some_and(|v| v.eq_ignore_ascii_case("dumb"));
    let use_color = stdout_is_tty && !dumb_term && !no_color_set && !clicolor_zero;
    OutputMode::Human { use_color }
}

/// Convenience wrapper that reads real environment state.
pub fn output_mode(json: bool) -> OutputMode {
    detect_output_mode(
        json,
        std::io::stdout().is_terminal(),
        std::env::var("NO_COLOR").ok().as_deref(),
        std::env::var("CLICOLOR").ok().as_deref(),
        std::env::var("TERM").ok().as_deref(),
    )
}

pub(crate) fn human_use_color() -> bool {
    match output_mode(false) {
        OutputMode::Human { use_color } => use_color,
        OutputMode::Json => false,
    }
}

pub(crate) fn stderr_use_color() -> bool {
    match detect_output_mode(
        false,
        std::io::stderr().is_terminal(),
        std::env::var("NO_COLOR").ok().as_deref(),
        std::env::var("CLICOLOR").ok().as_deref(),
        std::env::var("TERM").ok().as_deref(),
    ) {
        OutputMode::Human { use_color } => use_color,
        OutputMode::Json => false,
    }
}

#[derive(Serialize)]
struct CliErrorJsonEvent<'a> {
    timestamp: String,
    level: &'static str,
    fields: CliErrorJsonFields<'a>,
    target: &'static str,
}

#[derive(Serialize)]
struct CliErrorJsonFields<'a> {
    message: &'static str,
    error: String,
    causes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<&'a str>,
}

fn extract_error_hint(error: &anyhow::Error) -> Option<&'static str> {
    error.chain().find_map(|cause| {
        cause
            .downcast_ref::<ConfigNotFoundError>()
            .map(ConfigNotFoundError::hint)
    })
}

/// Render a top-level CLI error for stderr in the selected `--log-format`.
///
/// Decoupled from `tracing`'s `EnvFilter` so `--log-level off` / `RUST_LOG=off`
/// never silences terminal failure diagnostics.
pub(crate) fn render_cli_error(
    error: &anyhow::Error,
    log_format: LogFormat,
    use_color: bool,
) -> String {
    let top_level = error.to_string();
    let causes: Vec<String> = error.chain().skip(1).map(ToString::to_string).collect();
    let hint = extract_error_hint(error);

    match log_format {
        LogFormat::Human => render_cli_error_human(&top_level, &causes, hint, use_color),
        LogFormat::Json => render_cli_error_json(top_level, causes, hint),
    }
}

fn render_cli_error_human(
    top_level: &str,
    causes: &[String],
    hint: Option<&str>,
    use_color: bool,
) -> String {
    let formatter = HumanFormatter::new(use_color);
    let label = formatter.format_label("✗", "Command failed", LabelKind::Failure);
    let mut lines = Vec::new();

    let mut top_lines = top_level.lines();
    if let Some(first_line) = top_lines.next() {
        lines.push(format!("{label}: {first_line}"));
        for continuation in top_lines {
            lines.push(format!("  {continuation}"));
        }
    } else {
        lines.push(label);
    }

    if !causes.is_empty() {
        lines.push(format!("  {}", formatter.format_muted("Caused by:")));
        if causes.len() == 1 {
            for cause_line in causes[0].lines() {
                lines.push(format!("    {cause_line}"));
            }
        } else {
            for (index, cause) in causes.iter().enumerate() {
                let prefix = format!("    {index}: ");
                let continuation_indent = " ".repeat(prefix.len());
                let mut cause_lines = cause.lines();
                if let Some(first) = cause_lines.next() {
                    lines.push(format!("{prefix}{first}"));
                    for continuation in cause_lines {
                        lines.push(format!("{continuation_indent}{continuation}"));
                    }
                } else {
                    lines.push(prefix.trim_end().to_string());
                }
            }
        }
    }

    if let Some(hint_text) = hint {
        lines.push(format!("  {}", formatter.format_hint(hint_text)));
    }

    lines.join("\n")
}

fn render_cli_error_json(top_level: String, causes: Vec<String>, hint: Option<&str>) -> String {
    let event = CliErrorJsonEvent {
        timestamp: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
        level: "ERROR",
        fields: CliErrorJsonFields {
            message: "Command failed",
            error: top_level,
            causes,
            hint,
        },
        target: "agentsync",
    };
    serde_json::to_string(&event).unwrap_or_else(|_| {
        r#"{"level":"ERROR","fields":{"message":"Command failed","error":"failed to serialize error","causes":[]},"target":"agentsync"}"#.to_string()
    })
}

pub(crate) fn print_lines(lines: &[String]) {
    for line in lines {
        println!("{line}");
    }
}

pub(crate) fn render_banner(version: &str) -> String {
    let banner = include_str!("banner.txt");
    let version_line = format!("║{:^91}║", format!("Version {version}"));
    let mut lines: Vec<&str> = banner.trim_end_matches('\n').lines().collect();
    let closing_line = lines
        .pop()
        .expect("the embedded banner has a closing border");
    lines.push(&version_line);
    lines.push(closing_line);
    lines.join("\n")
}

pub(crate) fn print_header() {
    let banner = render_banner(env!("CARGO_PKG_VERSION"));
    println!(
        "{}",
        if human_use_color() {
            banner.cyan().bold().to_string()
        } else {
            banner
        }
    );
}

pub(crate) fn init_next_steps_lines(wizard: bool) -> Option<Vec<String>> {
    if wizard {
        return None;
    }
    Some(vec![
        "Next steps:".to_string(),
        "  1. Edit .agents/AGENTS.md with your project instructions".to_string(),
        "  2. Run agentsync apply to create symlinks".to_string(),
    ])
}

fn render_phase(title: &str, detail: &str, use_color: bool) -> Vec<String> {
    let formatter = HumanFormatter::new(use_color);
    vec![
        formatter.format_heading(&format!("➤ {title}")),
        format!("  {detail}"),
    ]
}

pub(crate) fn render_dry_run_notice(use_color: bool) -> Vec<String> {
    let formatter = HumanFormatter::new(use_color);
    vec![
        formatter.format_label("!", "Dry run", LabelKind::Warning),
        "  No filesystem changes will be made.".to_string(),
    ]
}

pub(crate) fn render_clean_phase_with_color(dry_run: bool, use_color: bool) -> Vec<String> {
    render_phase(
        "Clean",
        if dry_run {
            "Previewing managed symlink removals"
        } else {
            "Removing managed symlinks"
        },
        use_color,
    )
}

pub(crate) fn render_sync_phase_with_color(
    dry_run: bool,
    clean_first: bool,
    use_color: bool,
) -> Vec<String> {
    let detail = match (dry_run, clean_first) {
        (true, true) => "Previewing clean and sync changes",
        (true, false) => "Previewing agent configuration changes",
        (false, true) => "Cleaning existing symlinks before syncing",
        (false, false) => "Syncing agent configurations",
    };
    render_phase("Sync", detail, use_color)
}

fn render_count(label: &str, value: usize, kind: LabelKind, use_color: bool) -> String {
    format!(
        "  {}",
        HumanFormatter::new(use_color).format_summary_line(label, &value.to_string(), kind)
    )
}

pub(crate) fn render_apply_summary_with_color(
    dry_run: bool,
    result: &agentsync::SyncResult,
    use_color: bool,
) -> Vec<String> {
    let formatter = HumanFormatter::new(use_color);
    let has_errors = result.errors > 0;
    let mut lines = vec![formatter.format_label(
        if has_errors { "✗" } else { "✔" },
        match (dry_run, has_errors) {
            (true, true) => "Sync dry run completed with errors",
            (true, false) => "Sync dry run complete",
            (false, true) => "Sync completed with errors",
            (false, false) => "Sync complete",
        },
        if has_errors {
            LabelKind::Failure
        } else {
            LabelKind::Success
        },
    )];
    lines.extend([
        render_count("Created", result.created, LabelKind::Success, use_color),
        render_count("Updated", result.updated, LabelKind::Warning, use_color),
        render_count("Skipped", result.skipped, LabelKind::Muted, use_color),
        render_count(
            "Removed",
            result.removed,
            if result.removed > 0 {
                LabelKind::Warning
            } else {
                LabelKind::Muted
            },
            use_color,
        ),
        render_count(
            "Errors",
            result.errors,
            if result.errors > 0 {
                LabelKind::Failure
            } else {
                LabelKind::Muted
            },
            use_color,
        ),
    ]);
    lines
}

pub(crate) fn render_clean_summary_with_color(
    dry_run: bool,
    result: &agentsync::SyncResult,
    use_color: bool,
) -> Vec<String> {
    let formatter = HumanFormatter::new(use_color);
    let has_errors = result.errors > 0;
    let has_skips = result.skipped > 0;
    let (symbol, title, kind) = if has_errors {
        (
            "✗",
            if dry_run {
                "Clean dry run completed with errors"
            } else {
                "Clean completed with errors"
            },
            LabelKind::Failure,
        )
    } else if has_skips {
        (
            "!",
            if dry_run {
                "Clean dry run found skipped targets"
            } else {
                "Clean incomplete: skipped targets remain"
            },
            LabelKind::Warning,
        )
    } else {
        (
            "✔",
            if dry_run {
                "Clean dry run complete"
            } else {
                "Clean complete"
            },
            LabelKind::Success,
        )
    };
    let mut lines = vec![
        formatter.format_label(symbol, title, kind),
        render_count(
            if dry_run { "Would remove" } else { "Removed" },
            result.removed,
            LabelKind::Success,
            use_color,
        ),
    ];
    if has_skips {
        lines.push(render_count(
            "Skipped",
            result.skipped,
            LabelKind::Warning,
            use_color,
        ));
    }
    lines.push(render_count(
        "Errors",
        result.errors,
        if has_errors {
            LabelKind::Failure
        } else {
            LabelKind::Muted
        },
        use_color,
    ));
    lines
}

pub(crate) fn render_revert_phase_with_color(dry_run: bool, use_color: bool) -> Vec<String> {
    render_phase(
        "Revert",
        if dry_run {
            "Previewing managed symlink restores"
        } else {
            "Restoring pre-apply state"
        },
        use_color,
    )
}

#[allow(dead_code)] // Used by the MCP-aware follow-up layer in the stacked PR.
pub(crate) fn render_revert_summary_with_color(
    dry_run: bool,
    result: &agentsync::SyncResult,
    use_color: bool,
) -> Vec<String> {
    render_revert_summary_with_scope(dry_run, result, use_color, "Revert")
}

#[allow(dead_code)] // Forward-looking scope variant for follow-up revert layers.
pub(crate) fn render_symlink_revert_summary_with_color(
    dry_run: bool,
    result: &agentsync::SyncResult,
    use_color: bool,
) -> Vec<String> {
    render_revert_summary_with_scope(dry_run, result, use_color, "Symlink revert")
}

fn render_revert_summary_with_scope(
    dry_run: bool,
    result: &agentsync::SyncResult,
    use_color: bool,
    scope: &str,
) -> Vec<String> {
    let formatter = HumanFormatter::new(use_color);
    let has_errors = result.errors > 0;
    let has_skips = result.skipped > 0;
    let (symbol, title, kind) = if has_errors {
        (
            "✗",
            if dry_run {
                format!("{scope} dry run completed with errors")
            } else {
                format!("{scope} completed with errors")
            },
            LabelKind::Failure,
        )
    } else if has_skips {
        (
            "!",
            if dry_run {
                format!("{scope} dry run found skipped items")
            } else {
                format!("{scope} incomplete: skipped items remain")
            },
            LabelKind::Warning,
        )
    } else {
        (
            "✔",
            if dry_run {
                format!("{scope} dry run complete")
            } else {
                format!("{scope} complete")
            },
            LabelKind::Success,
        )
    };
    let mut lines = vec![
        formatter.format_label(symbol, &title, kind),
        render_count(
            if dry_run { "Would remove" } else { "Removed" },
            result.removed,
            LabelKind::Success,
            use_color,
        ),
        render_count(
            if dry_run { "Would restore" } else { "Restored" },
            result.restored,
            LabelKind::Success,
            use_color,
        ),
    ];
    if has_skips {
        lines.push(render_count(
            "Skipped",
            result.skipped,
            LabelKind::Warning,
            use_color,
        ));
    }
    lines.push(render_count(
        "Errors",
        result.errors,
        if has_errors {
            LabelKind::Failure
        } else {
            LabelKind::Muted
        },
        use_color,
    ));
    lines
}

pub(crate) fn render_gitignore_phase_with_color(
    enabled: bool,
    dry_run: bool,
    use_color: bool,
) -> Vec<String> {
    let detail = match (enabled, dry_run) {
        (true, true) => "Previewing .gitignore update",
        (true, false) => "Updating .gitignore",
        (false, true) => "Previewing .gitignore cleanup",
        (false, false) => "Cleaning .gitignore",
    };
    render_phase("Gitignore", detail, use_color)
}

pub(crate) fn render_mcp_phase(dry_run: bool, use_color: bool) -> Vec<String> {
    render_phase(
        "MCP",
        if dry_run {
            "Previewing MCP configuration changes"
        } else {
            "Syncing MCP configurations"
        },
        use_color,
    )
}

pub(crate) fn render_mcp_summary_with_color(
    result: &agentsync::mcp::McpSyncResult,
    use_color: bool,
) -> Vec<String> {
    vec![
        render_count("Created", result.created, LabelKind::Success, use_color),
        render_count("Updated", result.updated, LabelKind::Warning, use_color),
        render_count("Skipped", result.skipped, LabelKind::Muted, use_color),
        render_count(
            "Errors",
            result.errors,
            if result.errors > 0 {
                LabelKind::Failure
            } else {
                LabelKind::Muted
            },
            use_color,
        ),
    ]
}

pub(crate) fn render_mcp_warnings_with_color(warnings: &[String], use_color: bool) -> Vec<String> {
    warnings
        .iter()
        .map(|warning| {
            let prefix = if use_color {
                "⚠ Warning:".yellow().bold().to_string()
            } else {
                "⚠ Warning:".to_string()
            };
            format!("  {prefix} {warning}")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentsync::SyncResult;
    use std::collections::HashSet;

    fn render_apply_summary(dry_run: bool, result: &SyncResult) -> Vec<String> {
        render_apply_summary_with_color(dry_run, result, false)
    }

    #[test]
    fn apply_summary_preserves_exact_plain_contract() {
        assert_eq!(
            render_apply_summary(
                false,
                &SyncResult {
                    created: 2,
                    updated: 1,
                    skipped: 3,
                    removed: 0,
                    restored: 0,
                    errors: 1
                }
            ),
            vec![
                "✗ Sync completed with errors".to_string(),
                "  Created: 2".to_string(),
                "  Updated: 1".to_string(),
                "  Skipped: 3".to_string(),
                "  Removed: 0".to_string(),
                "  Errors: 1".to_string(),
            ]
        );
    }

    #[test]
    fn renderers_preserve_color_and_plain_paths() {
        let result = SyncResult {
            removed: 3,
            ..Default::default()
        };
        assert_eq!(
            render_clean_phase_with_color(true, false),
            vec![
                "➤ Clean".to_string(),
                "  Previewing managed symlink removals".to_string()
            ]
        );
        force_color();
        let colored_summary = render_apply_summary_with_color(false, &result, true);
        assert_eq!(
            colored_summary,
            vec![
                "\x1b[1;32m✔ Sync complete\x1b[0m".to_string(),
                "  \x1b[2mCreated\x1b[0m: \x1b[32m0\x1b[0m".to_string(),
                "  \x1b[2mUpdated\x1b[0m: \x1b[33m0\x1b[0m".to_string(),
                "  \x1b[2mSkipped\x1b[0m: \x1b[2m0\x1b[0m".to_string(),
                "  \x1b[2mRemoved\x1b[0m: \x1b[33m3\x1b[0m".to_string(),
                "  \x1b[2mErrors\x1b[0m: \x1b[2m0\x1b[0m".to_string(),
            ]
        );
        assert!(
            render_apply_summary_with_color(false, &result, false)
                .iter()
                .all(|line| !line.contains("\x1b["))
        );
    }

    #[test]
    fn init_footer_and_print_lines_contract_is_available_at_output_boundary() {
        assert!(init_next_steps_lines(true).is_none());
        assert_eq!(init_next_steps_lines(false).unwrap().len(), 3);
    }

    /// Force the `colored` crate to emit ANSI codes even when stdout is not a TTY
    /// (e.g., inside `cargo test` which pipes stdout).
    ///
    /// Does NOT unset on drop — the `HumanFormatter(use_color: false)` tests
    /// short-circuit before calling the `colored` crate, so the global override
    /// doesn't affect them. Avoiding unset prevents race conditions between
    /// parallel tests toggling the global flag.
    fn force_color() {
        colored::control::set_override(true);
    }

    #[test]
    fn render_banner_includes_current_version_inside_border() {
        let banner = render_banner("9.9.9");
        let version_line = banner
            .lines()
            .find(|line| line.contains("Version 9.9.9"))
            .expect("banner should include a version line");

        assert_eq!(version_line.chars().count(), 93);
        assert!(version_line.starts_with('║'));
        assert!(version_line.ends_with('║'));
    }

    #[test]
    fn format_label_success_colored() {
        force_color();
        let fmt = HumanFormatter::new(true);
        let result = fmt.format_label("✔", "installed", LabelKind::Success);
        assert!(result.contains("✔ installed"), "{result}");
        assert!(result.contains("\x1b["), "expected ANSI escape: {result}");
    }

    #[test]
    fn format_label_success_plain() {
        let fmt = HumanFormatter::new(false);
        let result = fmt.format_label("✔", "installed", LabelKind::Success);
        assert_eq!(result, "✔ installed");
        assert!(
            !result.contains("\x1b["),
            "unexpected ANSI escape: {result}"
        );
    }

    #[test]
    fn format_label_failure_colored() {
        force_color();
        let fmt = HumanFormatter::new(true);
        let result = fmt.format_label("✗", "failed", LabelKind::Failure);
        assert!(result.contains("✗ failed"), "{result}");
        assert!(result.contains("\x1b["), "expected ANSI escape: {result}");
    }

    #[test]
    fn format_label_failure_plain() {
        let fmt = HumanFormatter::new(false);
        let result = fmt.format_label("✗", "failed", LabelKind::Failure);
        assert_eq!(result, "✗ failed");
        assert!(
            !result.contains("\x1b["),
            "unexpected ANSI escape: {result}"
        );
    }

    #[test]
    fn format_label_info_colored() {
        force_color();
        let fmt = HumanFormatter::new(true);
        let result = fmt.format_label("i", "resolving", LabelKind::Info);
        assert!(result.contains("i resolving"), "{result}");
        assert!(result.contains("\x1b["), "expected ANSI escape: {result}");
    }

    #[test]
    fn format_label_info_plain() {
        let fmt = HumanFormatter::new(false);
        let result = fmt.format_label("i", "resolving", LabelKind::Info);
        assert_eq!(result, "i resolving");
    }

    #[test]
    fn format_label_warning_colored() {
        force_color();
        let fmt = HumanFormatter::new(true);
        let result = fmt.format_label("!", "warn", LabelKind::Warning);
        assert!(result.contains("! warn"), "{result}");
        assert!(result.contains("\x1b["), "expected ANSI escape: {result}");
    }

    #[test]
    fn format_label_warning_plain() {
        let fmt = HumanFormatter::new(false);
        let result = fmt.format_label("!", "warn", LabelKind::Warning);
        assert_eq!(result, "! warn");
    }

    #[test]
    fn format_label_muted_plain() {
        let fmt = HumanFormatter::new(false);
        let result = fmt.format_label("○", "skipped", LabelKind::Muted);
        assert_eq!(result, "○ skipped");
    }

    #[test]
    fn format_label_each_kind_uses_distinct_color() {
        force_color();
        let fmt = HumanFormatter::new(true);
        let info = fmt.format_label("i", "info", LabelKind::Info);
        let warn = fmt.format_label("!", "warn", LabelKind::Warning);
        let ok = fmt.format_label("✔", "ok", LabelKind::Success);
        let fail = fmt.format_label("✗", "fail", LabelKind::Failure);
        let muted = fmt.format_label("○", "muted", LabelKind::Muted);

        for c in [&info, &warn, &ok, &fail, &muted] {
            assert!(c.contains("\x1b["), "{c}");
        }

        let unique: HashSet<&String> = [&info, &warn, &ok, &fail, &muted].into_iter().collect();
        assert_eq!(unique.len(), 5);
    }

    #[test]
    fn format_heading_bold_when_colored() {
        force_color();
        let fmt = HumanFormatter::new(true);
        let result = fmt.format_heading("Summary");
        assert!(result.contains("\x1b["), "expected ANSI escape: {result}");
        assert!(result.contains("Summary"), "{result}");
    }

    #[test]
    fn format_heading_plain_when_no_color() {
        let fmt = HumanFormatter::new(false);
        let result = fmt.format_heading("Summary");
        assert_eq!(result, "Summary");
    }

    #[test]
    fn format_muted_plain_when_no_color() {
        let fmt = HumanFormatter::new(false);
        assert_eq!(fmt.format_muted("details"), "details");
    }

    #[test]
    fn format_muted_dimmed_when_colored() {
        force_color();
        let fmt = HumanFormatter::new(true);
        let result = fmt.format_muted("details");
        assert!(result.contains("details"), "{result}");
        assert!(result.contains("\x1b["), "expected ANSI escape: {result}");
    }

    #[test]
    fn format_key_value_plain() {
        let fmt = HumanFormatter::new(false);
        assert_eq!(fmt.format_key_value("Created", "2"), "Created: 2");
    }

    #[test]
    fn format_key_value_dims_label_when_colored() {
        force_color();
        let fmt = HumanFormatter::new(true);
        let result = fmt.format_key_value("Created", "2");
        assert!(result.contains("Created"), "{result}");
        assert!(result.contains(": 2"), "{result}");
        assert!(result.contains("\x1b["), "expected ANSI escape: {result}");
    }

    #[test]
    fn format_summary_line_plain() {
        let fmt = HumanFormatter::new(false);
        assert_eq!(
            fmt.format_summary_line("Errors", "0", LabelKind::Success),
            "Errors: 0"
        );
    }

    #[test]
    fn format_summary_line_colors_value_when_colored() {
        force_color();
        let fmt = HumanFormatter::new(true);
        let result = fmt.format_summary_line("Errors", "0", LabelKind::Success);
        assert!(result.contains("Errors"), "{result}");
        assert!(result.contains("0"), "{result}");
        assert!(result.contains("\x1b["), "expected ANSI escape: {result}");
    }

    #[test]
    fn format_hint_plain() {
        let fmt = HumanFormatter::new(false);
        assert_eq!(
            fmt.format_hint("Run agentsync apply"),
            "↳ Run agentsync apply"
        );
    }

    #[test]
    fn format_hint_colors_arrow_when_colored() {
        force_color();
        let fmt = HumanFormatter::new(true);
        let result = fmt.format_hint("Run agentsync apply");
        assert!(result.contains("↳"), "{result}");
        assert!(result.contains("Run agentsync apply"), "{result}");
        assert!(result.contains("\x1b["), "expected ANSI escape: {result}");
    }

    #[test]
    fn detect_output_mode_json_takes_priority() {
        assert_eq!(
            detect_output_mode(true, true, None, None, Some("xterm")),
            OutputMode::Json
        );
    }

    #[test]
    fn detect_output_mode_json_ignores_env_overrides() {
        assert_eq!(
            detect_output_mode(true, false, Some("1"), Some("0"), Some("dumb")),
            OutputMode::Json
        );
    }

    #[test]
    fn detect_output_mode_tty_with_color() {
        assert_eq!(
            detect_output_mode(false, true, None, None, Some("xterm-256color")),
            OutputMode::Human { use_color: true }
        );
    }

    #[test]
    fn detect_output_mode_no_tty_no_color() {
        assert_eq!(
            detect_output_mode(false, false, None, None, Some("xterm-256color")),
            OutputMode::Human { use_color: false }
        );
    }

    #[test]
    fn detect_output_mode_no_color_env() {
        assert_eq!(
            detect_output_mode(false, true, Some("1"), None, Some("xterm")),
            OutputMode::Human { use_color: false }
        );
    }

    #[test]
    fn detect_output_mode_empty_no_color_env_does_not_disable() {
        assert_eq!(
            detect_output_mode(false, true, Some(""), None, Some("xterm")),
            OutputMode::Human { use_color: true }
        );
    }

    #[test]
    fn detect_output_mode_clicolor_zero() {
        assert_eq!(
            detect_output_mode(false, true, None, Some("0"), Some("xterm")),
            OutputMode::Human { use_color: false }
        );
    }

    #[test]
    fn detect_output_mode_clicolor_nonzero_keeps_color() {
        assert_eq!(
            detect_output_mode(false, true, None, Some("1"), Some("xterm")),
            OutputMode::Human { use_color: true }
        );
    }

    #[test]
    fn detect_output_mode_term_dumb() {
        assert_eq!(
            detect_output_mode(false, true, None, None, Some("dumb")),
            OutputMode::Human { use_color: false }
        );
    }

    #[test]
    fn detect_output_mode_non_tty_human_output_is_plain_even_without_term() {
        assert_eq!(
            detect_output_mode(false, false, None, None, None),
            OutputMode::Human { use_color: false }
        );
    }

    #[test]
    fn detect_output_mode_no_color_value_disables_color_regardless_of_value() {
        assert_eq!(
            detect_output_mode(false, true, Some("false"), None, Some("xterm")),
            OutputMode::Human { use_color: false }
        );
    }

    #[test]
    fn detect_output_mode_clicolor_zero_disables_color_even_with_no_color_empty() {
        assert_eq!(
            detect_output_mode(false, true, Some(""), Some("0"), Some("xterm")),
            OutputMode::Human { use_color: false }
        );
    }

    #[test]
    fn detect_output_mode_term_dumb_case_insensitive() {
        assert_eq!(
            detect_output_mode(false, true, None, None, Some("DUMB")),
            OutputMode::Human { use_color: false }
        );
    }

    #[test]
    fn render_cli_error_human_single_error_without_causes_or_hint() {
        let err = anyhow::anyhow!("apply completed with 1 error(s)");
        let rendered = render_cli_error(&err, LogFormat::Human, false);
        assert_eq!(
            rendered,
            "✗ Command failed: apply completed with 1 error(s)"
        );
        assert!(!rendered.contains("\x1b["));
    }

    #[test]
    fn render_cli_error_human_renders_single_nested_multiline_cause() {
        let inner = anyhow::anyhow!("TOML parse error at line 2, column 5\n  |\n2 | foo = [");
        let err = inner.context("Failed to parse config file: /tmp/agentsync.toml");
        let rendered = render_cli_error(&err, LogFormat::Human, false);
        assert_eq!(
            rendered,
            concat!(
                "✗ Command failed: Failed to parse config file: /tmp/agentsync.toml\n",
                "  Caused by:\n",
                "    TOML parse error at line 2, column 5\n",
                "      |\n",
                "    2 | foo = ["
            )
        );
    }

    #[test]
    fn render_cli_error_human_renders_multiple_causes_with_indices() {
        let err = anyhow::anyhow!("permission denied")
            .context("Failed to open config file")
            .context("Could not load project");
        let rendered = render_cli_error(&err, LogFormat::Human, false);
        assert_eq!(
            rendered,
            concat!(
                "✗ Command failed: Could not load project\n",
                "  Caused by:\n",
                "    0: Failed to open config file\n",
                "    1: permission denied"
            )
        );
    }

    #[test]
    fn render_cli_error_human_includes_hint_for_missing_config() {
        let err: anyhow::Error = ConfigNotFoundError {
            start_dir: std::path::PathBuf::from("/tmp/empty"),
        }
        .into();
        let rendered = render_cli_error(&err, LogFormat::Human, false);
        assert!(rendered.contains("✗ Command failed:"));
        assert!(rendered.contains("Could not find agentsync.toml in /tmp/empty"));
        assert!(rendered.contains("  ↳ Run `agentsync init` to create a configuration file."));
        assert!(!rendered.contains("Caused by:"));
    }

    #[test]
    fn render_cli_error_human_colored_uses_ansi_and_plain_omits_ansi() {
        force_color();
        let err: anyhow::Error = ConfigNotFoundError {
            start_dir: std::path::PathBuf::from("/tmp/empty"),
        }
        .into();
        let err = err.context("Cannot apply configuration");
        let colored = render_cli_error(&err, LogFormat::Human, true);
        let plain = render_cli_error(&err, LogFormat::Human, false);
        assert!(
            colored.contains("\x1b["),
            "expected ANSI escapes: {colored}"
        );
        assert!(colored.contains("Command failed"));
        assert!(colored.contains("agentsync init"));
        assert!(!plain.contains("\x1b["), "unexpected ANSI escapes: {plain}");
    }

    #[test]
    fn render_cli_error_json_emits_single_valid_json_event_with_causes_and_hint() {
        let err: anyhow::Error = ConfigNotFoundError {
            start_dir: std::path::PathBuf::from("/tmp/empty"),
        }
        .into();
        let err = err.context("Cannot apply configuration");
        let rendered = render_cli_error(&err, LogFormat::Json, false);

        assert_eq!(rendered.lines().count(), 1, "must be single-line NDJSON");
        assert!(
            !rendered.contains("Error: "),
            "must not contain plaintext Error prefix: {rendered}"
        );
        let value: serde_json::Value = serde_json::from_str(&rendered).expect("must be valid JSON");
        assert_eq!(value["level"], "ERROR");
        assert_eq!(value["target"], "agentsync");
        assert_eq!(value["fields"]["message"], "Command failed");
        assert_eq!(value["fields"]["error"], "Cannot apply configuration");
        let causes = value["fields"]["causes"]
            .as_array()
            .expect("causes must be an array");
        assert_eq!(causes.len(), 1);
        assert!(
            causes[0]
                .as_str()
                .unwrap()
                .contains("Could not find agentsync.toml in /tmp/empty")
        );
        assert_eq!(value["fields"]["hint"], ConfigNotFoundError::HINT);
    }

    #[test]
    fn render_cli_error_json_omits_hint_when_absent() {
        let err = anyhow::anyhow!("inner failure").context("outer failure");
        let rendered = render_cli_error(&err, LogFormat::Json, false);
        let value: serde_json::Value = serde_json::from_str(&rendered).expect("must be valid JSON");
        assert_eq!(value["fields"]["message"], "Command failed");
        assert_eq!(value["fields"]["error"], "outer failure");
        assert_eq!(
            value["fields"]["causes"],
            serde_json::json!(["inner failure"])
        );
        assert!(value["fields"].get("hint").is_none());
    }
}
