//! See what changed in the tools you've installed, and whether it matters to you.

mod config;
mod paths;
mod shell;
mod versions;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;
use clap::Parser;

use config::Config;

/// See what changed in the tools you've installed, and whether it matters to you.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// The config to read, in place of ~/.config/lately/config.toml.
    #[arg(long, value_name = "FILE")]
    config: Option<PathBuf>,
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    let config = Config::load(&cli.config.unwrap_or_else(paths::config_file))?;
    for (tool, read) in versions::read_all(&config.tools) {
        match read {
            Ok(versions) => println!("{}: {} installed", tool.name, versions.len()),
            Err(error) => eprintln!("warning: {}: {error:#}", tool.name),
        }
    }
    Ok(())
}
