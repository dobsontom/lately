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
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};

use config::Config;
use history::Store;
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
    let config = load_config(&cli.config.unwrap_or_else(paths::config_file))?;
    // Leaked, since threads that nothing waits for use both until the end.
    let config: &Config = Box::leak(Box::new(config));
    let store: &Store = Box::leak(Box::new(Store::open(paths::state_dir())?));
    let is_interactive = stdin().is_terminal() && stdout().is_terminal();
    let runner = cli.command.map(|Action::Update| Runner::new(config, store, is_interactive));
    let runner = runner.transpose()?;
    let news = News::load(config, store);
    if is_interactive {
        return ui::App::new(news, runner, cli.name.unwrap_or_default()).open();
    }
    match runner {
        Some(runner) => Ok(update_plainly(news, runner)),
        None => print_changes(news, cli.name.as_deref()).map(|()| true),
    }
}

/// With no terminal to draw on: each step as it ends, and then what they did.
fn update_plainly(mut news: News, mut runner: Runner) -> bool {
    const FAILURE_LINES: usize = 40;
    let mut done_at = None;
    loop {
        for i in runner.tick(&news.look) {
            let job = &runner.jobs[i];
            let time = text::duration(job.elapsed());
            println!("{} {} {time}", report::icon(job.state).content, job.step.name);
            news.reload();
        }
        news.tick(None);
        if runner.is_done() {
            let waited = done_at.get_or_insert_with(Instant::now).elapsed();
            if waited > NOTES_WAIT || !news.is_checking() {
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
fn print_changes(mut news: News, name: Option<&str>) -> Result<()> {
    news.look.wait();
    news.reload();
    for warning in &news.look.warnings {
        eprintln!("warning: {warning}");
    }
    let Some(name) = name else {
        for i in (0..news.items.len()).rev().filter(|&i| news.is_unread(i)) {
            let change = &news.items[i].change;
            println!("{:<14}{:<24}{}", change.tool, change.name, change.summary());
        }
        return Ok(());
    };
    let change = news.items.iter().map(|item| &item.change).rfind(|change| change.name == name);
    let change = change.with_context(|| format!("no change to {name} seen yet"))?;
    let notes = news::fetch(news.config, change)?;
    println!("{} {}\n{}\n\n{}", change.name, change.versions(), notes.url, notes.text);
    Ok(())
}
