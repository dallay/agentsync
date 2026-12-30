use agentsync::mcp_registry::{self, RegistryConfig};
use anyhow::Result;
use clap::Subcommand;

mod probe;

#[derive(Debug, Subcommand)]
pub enum McpCommand {
    /// Check MCP initialization only. Review configured destinations and commands first.
    Test(probe::Options),
    /// Search the official registry. Contacts only the registry, never listed servers.
    Search {
        /// Server name or substring (at least three characters).
        query: String,
        /// Maximum number of pages of 25 entries.
        #[arg(long, default_value_t=1, value_parser=clap::value_parser!(u8).range(1..=5))]
        pages: u8,
        /// Preview a disabled TOML entry for an exact registry ID under this local name.
        #[arg(long, value_name = "LOCAL_NAME")]
        propose: Option<String>,
        /// Emit the redacted versioned report.
        #[arg(long)]
        json: bool,
    },
}

pub fn run_mcp(cmd: McpCommand) -> Result<()> {
    let (query, pages, propose, json) = match cmd {
        McpCommand::Test(options) => return probe::run(options),
        McpCommand::Search {
            query,
            pages,
            propose,
            json,
        } => (query, pages, propose, json),
    };
    let config = RegistryConfig {
        network_enabled: true,
        ..Default::default()
    };
    let result = mcp_registry::search_registry(&config, &query, pages).and_then(|mut report| {
        if let Some(alias) = propose {
            report.propose(query.trim(), &alias)?;
        }
        Ok(report)
    });
    match result {
        Ok(report) if json => println!("{}", serde_json::to_string(&report)?),
        Ok(report) => print!("{}", report.human()),
        Err(error) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({"schema_version":1,"error":error.to_string(),"servers":[]})
                );
            }
            return Err(error);
        }
    }
    Ok(())
}
