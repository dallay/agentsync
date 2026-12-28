use agentsync::{
    adapter_generation::{
        AdapterGenerationPlan, AdapterGenerationResult, generate_adapter_files,
        preview_adapter_generation,
    },
    config::Config,
    profile::resolve_project_config,
};
use anyhow::Result;
use clap::{Args, Subcommand};
use std::path::PathBuf;

#[derive(Args, Debug)]
pub struct AdapterArgs {
    #[command(subcommand)]
    pub action: AdapterCommand,
}

#[derive(Subcommand, Debug)]
pub enum AdapterCommand {
    /// Show native output candidates and compatibility losses without writing files.
    Preview(AdapterPreviewArgs),
    /// Write generated native agent files after explicit review.
    Generate(AdapterGenerateArgs),
}

#[derive(Args, Debug)]
pub struct AdapterPreviewArgs {
    /// Target provider schema (for example: opencode, codex, or claude).
    #[arg(long)]
    provider: String,
    /// Output machine-readable JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Args, Debug)]
pub struct AdapterGenerateArgs {
    /// Target provider schema (for example: opencode or codex).
    #[arg(long)]
    provider: String,
    /// Confirm fields whose mapping requires human review.
    #[arg(long)]
    accept_review: bool,
    /// Output machine-readable JSON.
    #[arg(long)]
    json: bool,
}

pub fn run_adapter(args: AdapterArgs, project_root: PathBuf) -> Result<()> {
    let config_path = Config::find_config(&project_root)?;
    let effective = resolve_project_config(&config_path)?;
    let project_root = Config::project_root(&config_path);

    match args.action {
        AdapterCommand::Preview(args) => {
            let plan = preview_adapter_generation(
                &effective.config.agent_definitions,
                &args.provider,
                &project_root,
            )?;
            print_plan(&plan, args.json)
        }
        AdapterCommand::Generate(args) => {
            let result = generate_adapter_files(
                &effective.config.agent_definitions,
                &args.provider,
                &project_root,
                args.accept_review,
            )?;
            print_generation_result(&result, args.json)
        }
    }
}

fn print_plan(plan: &AdapterGenerationPlan, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string(plan)?);
        return Ok(());
    }

    println!("Adapter generation preview for {}", plan.provider);
    for entry in &plan.entries {
        println!(
            "{} -> {} [{}]",
            entry.definition_id,
            entry.destination.as_deref().unwrap_or("no output path"),
            entry.status.as_str()
        );
        if let Some(content) = &entry.content {
            println!("\n{content}");
        }
        for field in &entry.report.fields {
            if let Some(reason) = &field.reason {
                println!(
                    "  {}: {} — {}",
                    field.field.as_str(),
                    field.disposition.as_str(),
                    reason
                );
            }
        }
    }
    Ok(())
}

fn print_generation_result(result: &AdapterGenerationResult, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string(result)?);
        return Ok(());
    }

    println!("Generated {} native agent file(s).", result.generated.len());
    for path in &result.generated {
        println!("  {path}");
    }
    if !result.unchanged.is_empty() {
        println!("Already current:");
        for path in &result.unchanged {
            println!("  {path}");
        }
    }
    Ok(())
}
