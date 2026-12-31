//! See what changed in the tools you've installed, and whether it matters to you.

mod config;
mod explain;
mod history;
mod look;
mod news;
mod notes;
mod paths;
mod report;
mod runner;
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
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};

use config::Config;
use history::State;
use look::Look;
use news::{NOTES_WAIT, News};
use runner::Runner;

/// See what changed in the tools you've installed, and whether it matters to you.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Action>,

    /// Show only the changes to packages with this in their name.
    name: Option<String>,

    /// The config to read, in place of ~/.config/lately/config.toml.
    #[arg(long, value_name = "FILE", global = true)]
    config: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Action {
    /// Run the update of every tool that has one, and show what they changed.
    Update,
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::from(2)
        }
    }
}

/// Returns whether everything it ran passed.
fn run(cli: Cli) -> Result<bool> {
    let config = Arc::new(load_config(&cli.config.unwrap_or_else(paths::config_file))?);
    let state = Arc::new(State::open(paths::state_dir())?);
    let is_interactive = stdin().is_terminal() && stdout().is_terminal();
    if let Some(Action::Update) = cli.command {
        let runner = Runner::new(Arc::clone(&config), Arc::clone(&state), is_interactive)?;
        let is_compact = config.settings.compact;
        let news = News::load(config, state);
        return if is_interactive {
            ui::App::update(news, runner, is_compact)
        } else {
            Ok(update_plainly(news, runner))
        };
    }

    let warnings = if is_interactive {
        let news = News::load(Arc::clone(&config), Arc::clone(&state));
        let looking = thread::spawn(move || Look::take(&config, &state));
        ui::App::browse(news, cli.name.unwrap_or_default(), looking)?
    } else {
        let look = Look::take(&config, &state);
        print_changes(&config, &state, cli.name.as_deref())?;
        look.warnings
    };
    for warning in warnings {
        eprintln!("warning: {warning}");
    }
    Ok(true)
}

/// With no terminal to draw on: each step as it ends, and then what they did.
fn update_plainly(mut news: News, mut runner: Runner) -> bool {
    const FAILURE_LINES: usize = 40;
    let mut done_at = None;
    loop {
        for i in runner.tick() {
            let job = &runner.jobs[i];
            let time = text::duration(job.elapsed());
            println!("{} {} {time}", report::icon(job.state).content, job.step.name);
            news.reload();
        }
        news.tick(None);
        if runner.is_done() {
            let waited = done_at.get_or_insert_with(Instant::now).elapsed();
            if waited > NOTES_WAIT || !news.is_awaiting(runner.changes()) {
                break;
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
    println!();
    report::print_lines(&report::run_lines(&runner, &news, FAILURE_LINES, usize::MAX));
    report::print_lines(&[report::verdict(&runner)]);
    runner.passed()
}

fn load_config(path: &Path) -> Result<Config> {
    if !path.exists() {
        bail!(
            "there is no config at {} yet: {}#configuration has one to start from",
            path.display(),
            env!("CARGO_PKG_REPOSITORY")
        );
    }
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
