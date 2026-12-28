use crate::output::{OutputMode, print_header};
use agentsync::config::Config;
use agentsync::import::{
    ConflictStrategy, McpImportPlan, plan_mcp_import_for_agents, render_mcp_import_preview,
    resolve_target_agents, write_mcp_import_to_config,
};
use anyhow::Result;
use clap::{ArgAction, Args};
use colored::Colorize;
use serde::Serialize;
use std::path::PathBuf;

/// Arguments for the `agentsync import` command.
#[derive(Args, Debug)]
pub struct ImportArgs {
    /// Comma-separated MCP agent IDs to import from (defaults to auto-discovering project-level configs)
    #[arg(short, long, value_delimiter = ',')]
    pub targets: Option<Vec<String>>,

    /// Preview discovered MCP servers and diffs without writing to disk (default unless --apply is passed)
    #[arg(long, conflicts_with = "apply")]
    pub dry_run: bool,

    /// Write merged [mcp_servers.<name>] entries into .agents/agentsync.toml
    #[arg(long)]
    pub apply: bool,

    /// Conflict resolution policy for existing entries and cross-agent collisions
    #[arg(long, value_enum, default_value_t = ConflictStrategy::Keep)]
    pub on_conflict: ConflictStrategy,

    /// Replace opaque plaintext secrets with ${ENV_VAR} placeholders when writing (default: true)
    #[arg(
        long,
        default_value_t = true,
        num_args = 0..=1,
        default_missing_value = "true",
        action = ArgAction::Set
    )]
    pub redact_secrets: bool,

    /// Output machine-readable JSON summary with per-agent counts and redacted diffs
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Serialize)]
struct ImportJsonReport {
    dry_run: bool,
    applied: bool,
    config_path: String,
    servers_written: usize,
    #[serde(flatten)]
    plan: McpImportPlan,
}

pub fn run_import(args: ImportArgs, project_root: PathBuf) -> Result<()> {
    let effective_dry_run = args.dry_run || !args.apply;

    let (config_path, existing_config) = match Config::find_config(&project_root) {
        Ok(path) => {
            let config = Config::load_without_agent_definitions(&path)?;
            (path, config)
        }
        Err(_) => (
            project_root.join(".agents").join("agentsync.toml"),
            Config::default(),
        ),
    };

    let target_agents = resolve_target_agents(&project_root, args.targets.as_deref())?;
    let plan = plan_mcp_import_for_agents(
        &project_root,
        &target_agents,
        &existing_config,
        args.on_conflict,
        args.redact_secrets,
    )?;

    let mut applied = false;
    let mut servers_written = 0usize;

    if !effective_dry_run && !plan.servers_to_write.is_empty() {
        write_mcp_import_to_config(&config_path, &plan.servers_to_write, args.on_conflict)?;
        applied = true;
        servers_written = plan.servers_to_write.len();
    }

    let display_config_path = config_path
        .strip_prefix(&project_root)
        .unwrap_or(&config_path)
        .display()
        .to_string();

    if args.json {
        let report = ImportJsonReport {
            dry_run: effective_dry_run,
            applied,
            config_path: display_config_path,
            servers_written,
            plan,
        };
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    let use_color = match crate::output::output_mode(args.json) {
        OutputMode::Json => false,
        OutputMode::Human { use_color } => use_color,
    };

    print_header();
    if effective_dry_run {
        println!(
            "{}\n",
            if use_color {
                "DRY RUN — previewing native MCP import (no files will be modified)"
                    .yellow()
                    .bold()
                    .to_string()
            } else {
                "DRY RUN — previewing native MCP import (no files will be modified)".to_string()
            }
        );
    }

    for line in render_mcp_import_preview(&plan, use_color) {
        println!("{line}");
    }

    println!();
    if applied {
        let msg = format!(
            "✔ Imported {} MCP server(s) into {}",
            servers_written, display_config_path
        );
        println!(
            "{}",
            if use_color {
                msg.green().bold().to_string()
            } else {
                msg
            }
        );
    } else if effective_dry_run {
        if plan.servers_to_write.is_empty() {
            println!("No MCP server changes to apply.");
        } else {
            let msg = format!(
                "Run `agentsync import --apply` to write {} server(s) into {}.",
                plan.servers_to_write.len(),
                display_config_path
            );
            println!(
                "{}",
                if use_color {
                    msg.cyan().to_string()
                } else {
                    msg
                }
            );
        }
    } else {
        println!("No MCP server changes to apply.");
    }

    Ok(())
}
