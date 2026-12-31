//! Offline policy inventory and validation.
use agentsync::config::Config;
use agentsync::policy::{
    PolicyReport, evaluate_resolved_policies, list_policies, policies_dir_for_project,
};
use agentsync::profile::resolve_project_config_without_agent_definitions;
use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};
use serde_json::json;
use std::path::PathBuf;

const POLICY_LIST_OUTPUT_SCHEMA_VERSION: u32 = 1;
const POLICY_CHECK_OUTPUT_SCHEMA_VERSION: u32 = 2;

#[derive(Debug, Subcommand)]
enum Action {
    /// List policy files without evaluating them.
    List,
    /// Check every pack against the effective project configuration.
    #[command(alias = "validate")]
    Check,
}

/// Arguments shared by policy list, policy check and the original bare command.
#[derive(Parser, Debug)]
pub struct PolicyArgs {
    #[command(subcommand)]
    action: Option<Action>,
    /// Project root (defaults to CWD).
    #[arg(short, long, global = true)]
    project_root: Option<PathBuf>,
    /// Emit a versioned JSON result.
    #[arg(long, global = true)]
    json: bool,
}

/// Evaluate local policies without writes or network access.
pub fn run_policy(args: PolicyArgs) -> Result<()> {
    let json_output = args.json;
    let output_schema_version = if matches!(&args.action, Some(Action::List)) {
        POLICY_LIST_OUTPUT_SCHEMA_VERSION
    } else {
        POLICY_CHECK_OUTPUT_SCHEMA_VERSION
    };
    let result = execute(args);
    if json_output && let Err(error) = &result {
        println!(
            "{}",
            json!({"schema_version":output_schema_version, "passed":false, "error":error.to_string()})
        );
    }
    result
}

fn execute(args: PolicyArgs) -> Result<()> {
    let root = args
        .project_root
        .unwrap_or_else(|| PathBuf::from("."))
        .canonicalize()
        .map_err(|_| anyhow::anyhow!("Cannot resolve project root"))?;
    let names = list_policies(&policies_dir_for_project(&root))?;
    if matches!(args.action, Some(Action::List)) {
        if args.json {
            println!(
                "{}",
                json!({"schema_version":POLICY_LIST_OUTPUT_SCHEMA_VERSION,"policies":names})
            );
        } else {
            for name in names {
                println!("{name}");
            }
        }
        return Ok(());
    }
    let reports = if names.is_empty() {
        Vec::new()
    } else {
        let path = Config::find_config(&root)
            .map_err(|_| anyhow::anyhow!("Missing project configuration"))?;
        ensure!(
            Config::project_root(&path) == root,
            "No configuration in selected project"
        );
        let resolved = resolve_project_config_without_agent_definitions(&path).map_err(|_| {
            anyhow::anyhow!("Cannot resolve project configuration and active profiles")
        })?;
        evaluate_resolved_policies(&root, &resolved.config, &resolved.origins, &names)?
    };
    let passed = reports.iter().all(PolicyReport::passed);
    if args.json {
        println!(
            "{}",
            json!({"schema_version":POLICY_CHECK_OUTPUT_SCHEMA_VERSION, "passed":passed, "reports":reports})
        );
    } else if reports.is_empty() {
        println!("No policies found in .agents/policies");
    } else {
        for report in reports {
            println!(
                "Policy '{}' — {} findings",
                report.policy_name, report.total
            );
            for d in report.diagnostics {
                println!(
                    "  {} [{}] {} — {}",
                    d.severity, d.rule_id, d.source_path, d.message
                );
            }
        }
        println!(
            "{}",
            if passed {
                "All policies passed"
            } else {
                "Policy validation failed"
            }
        );
    }
    if !passed {
        std::process::exit(1);
    }
    Ok(())
}
