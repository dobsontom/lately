//! See what changed in the tools you've installed, and whether it matters to you.

mod config;
mod history;
mod notes;
mod paths;
mod shell;
mod versions;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::Parser;

use config::Config;
use history::State;

/// See what changed in the tools you've installed, and whether it matters to you.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Show the release notes for the last change to this package.
    name: Option<String>,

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
    let state = State::open(paths::state_dir())?;
    for (tool, read) in versions::read_all(&config.tools) {
        let recorded = read.and_then(|now| {
            state.record(&tool.name, &now, |change| versions::count_commits(tool, change))
        });
        if let Err(error) = recorded {
            eprintln!("warning: {}: {error:#}", tool.name);
        }
    }
    let history = state.history();
    if let Some(name) = cli.name {
        let change = history.iter().rfind(|change| change.name == name);
        let change = change.with_context(|| format!("no change to {name} seen yet"))?;
        let tool = config.tools.iter().find(|tool| tool.name == change.tool);
        let tool = tool.with_context(|| format!("[{}] is not in the config", change.tool))?;
        let notes = notes::fetch(tool, change)?;
        let flag = if notes.is_breaking() { "  breaking change" } else { "" };
        println!("{} {}{flag}\n{}\n\n{}", change.name, change.versions(), notes.url, notes.text);
        return Ok(());
    }
    for change in history.iter().rev() {
        println!("{:<14}{:<24}{}", change.tool, change.name, change.summary());
    }
    Ok(())
}
