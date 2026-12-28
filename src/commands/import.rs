use agentsync::import::{
    ConflictPolicy, McpImportPlan, apply_mcp_import, format_plan_preview_lines, plan_mcp_import,
};
use anyhow::Result;
use clap::Args;
use colored::Colorize;
use std::path::PathBuf;

#[derive(Args, Debug)]
pub struct ImportArgs {
    /// Comma-separated MCP agent IDs to import (defaults to auto-discovering project-level configs).
    #[arg(short, long, value_delimiter = ',')]
    pub targets: Option<Vec<String>>,

    /// Preview discovered MCP servers and diffs without writing to disk (default unless --apply is passed).
    #[arg(long, conflicts_with = "apply")]
    pub dry_run: bool,

    /// Write merged [mcp_servers.<name>] entries into .agents/agentsync.toml.
    #[arg(long)]
    pub apply: bool,

    /// Conflict resolution policy for existing entries and cross-agent server name collisions.
    #[arg(long, value_enum, default_value_t = ConflictPolicy::Keep)]
    pub on_conflict: ConflictPolicy,

    /// Emit machine-readable JSON output with per-agent counts and redacted server diffs.
    #[arg(long)]
    pub json: bool,

    /// Replace plaintext secret literals with ${ENV_VAR} placeholders when writing config (default: true).
    #[arg(
        long,
        default_value_t = true,
        num_args = 0..=1,
        default_missing_value = "true",
        action = clap::ArgAction::Set
    )]
    pub redact_secrets: bool,
}

pub fn run_import(args: ImportArgs, project_root: PathBuf) -> Result<()> {
    let is_dry_run = !args.apply || args.dry_run;
    let mut plan = plan_mcp_import(
        &project_root,
        args.targets.as_deref(),
        args.on_conflict,
        is_dry_run,
        args.redact_secrets,
    )?;

    if !is_dry_run {
        let applied_summary = apply_mcp_import(&project_root, &plan)?;
        plan.merge_summary = applied_summary;
    }

    if args.json {
        println!("{}", serde_json::to_string_pretty(&plan)?);
    } else {
        print_human(&plan);
    }

    Ok(())
}

fn print_human(plan: &McpImportPlan) {
    if plan.dry_run {
        println!(
            "{}",
            "MCP Import Preview (dry-run — no files will be modified)"
                .cyan()
                .bold()
        );
    } else {
        println!("{}", "MCP Import Summary".green().bold());
    }

    println!("Target config: {}", plan.config_path);
    println!("Conflict policy: {}", plan.on_conflict.as_str());
    println!();

    for line in format_plan_preview_lines(plan) {
        println!("{line}");
    }

    println!();
    if plan.dry_run {
        if plan.has_changes() {
            println!(
                "Projected merge: +{} added, ~{} overwritten, ={} kept ({} collision(s) skipped).",
                plan.merge_summary.added.len(),
                plan.merge_summary.overwritten.len(),
                plan.merge_summary.kept.len(),
                plan.skipped_collisions.len()
            );
            println!(
                "{}",
                "Run `agentsync import --apply` to write these MCP servers into agentsync.toml."
                    .dimmed()
            );
        } else {
            println!("No changes to apply.");
        }
    } else if plan.has_changes() {
        println!(
            "{} Updated {}: +{} added, ~{} overwritten, ={} kept ({} collision(s) skipped).",
            "✔".green(),
            plan.config_path,
            plan.merge_summary.added.len(),
            plan.merge_summary.overwritten.len(),
            plan.merge_summary.kept.len(),
            plan.skipped_collisions.len()
        );
        println!(
            "{}",
            "Source native MCP files were left untouched. Run `agentsync apply` to reconcile downstream configs."
                .dimmed()
        );
    } else {
        println!("No changes written to {}.", plan.config_path);
    }
}
