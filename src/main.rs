//! See what changed in the tools you've installed, and whether it matters to you.

mod config;
mod history;
mod look;
mod news;
mod notes;
mod paths;
mod shell;
mod text;
mod ui;
mod versions;

use std::env;
use std::io::{IsTerminal, stdin, stdout};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::thread;

use anyhow::{Context, Result};
use clap::Parser;

use config::Config;
use history::State;
use look::Look;
use news::News;

/// See what changed in the tools you've installed, and whether it matters to you.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Show only the changes to packages with this in their name.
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
    let config = Arc::new(load_config(&cli.config.unwrap_or_else(paths::config_file))?);
    let state = Arc::new(State::open(paths::state_dir())?);
    let warnings = if stdin().is_terminal() && stdout().is_terminal() {
        let news = News::load(Arc::clone(&config), Arc::clone(&state));
        let looking = thread::spawn(move || Look::take(&config, &state));
        ui::App::new(news, cli.name.unwrap_or_default(), looking).run()?
    } else {
        let look = Look::take(&config, &state);
        print_changes(&config, &state, cli.name.as_deref())?;
        look.warnings
    };
    for warning in warnings {
        eprintln!("warning: {warning}");
    }
    Ok(())
}

fn load_config(path: &Path) -> Result<Config> {
    let config = Config::load(path)?;
    // Its commands run from its own folder, so they can name scripts beside it,
    // and never pick up settings from wherever this was started.
    let folder = path.canonicalize()?.parent().map(Path::to_path_buf).unwrap_or_default();
    env::set_current_dir(&folder)
        .with_context(|| format!("could not enter {}", folder.display()))?;
    Ok(config)
}

/// Without a terminal: every unread change, or the last to one package with its
/// release notes.
fn print_changes(config: &Config, state: &State, name: Option<&str>) -> Result<()> {
    let history = state.history();
    let Some(name) = name else {
        let seen = state.seen();
        for change in history.iter().rev().filter(|c| seen.is_none_or(|seen| c.time > seen)) {
            println!("{:<14}{:<24}{}", change.tool, change.name, change.summary());
        }
        return Ok(());
    };
    let change = history.iter().rfind(|change| change.name == name);
    let change = change.with_context(|| format!("no change to {name} seen yet"))?;
    let tool = config.tool(&change.tool);
    let tool = tool.with_context(|| format!("[{}] is not in the config", change.tool))?;
    let notes = notes::cached(tool, change)?;
    println!("{} {}\n{}\n\n{}", change.name, change.versions(), notes.url, notes.text);
    Ok(())
}
