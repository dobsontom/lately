mod cache;
mod config;
mod explain;
mod history;
mod log;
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
use std::fs::{self, File};
use std::io::{ErrorKind, IsTerminal, Write, stdin, stdout};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use anstream::{eprintln, println};
use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};

use config::Config;
use history::Store;
use news::{Item, News};
use runner::Runner;

/// Update all your command-line tools at once, with release notes, breaking changes, and what
/// affects your config.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Action>,

    /// Show only one tool's changes, or those to packages with this in their name.
    name: Option<String>,

    /// The config to read, in place of ~/.config/lately/config.toml.
    #[arg(long, value_name = "FILE", global = true)]
    config: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Action {
    /// Run the update of every tool that has one, and show what they changed.
    #[command(visible_aliases = ["up", "upgrade"])]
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

fn run(cli: Cli) -> Result<bool> {
    let is_update = matches!(cli.command, Some(Action::Update));
    let path = cli.config.clone().unwrap_or_else(paths::config_file);
    let is_starter = cli.config.is_none() && write_starter(&path)?;
    if is_starter {
        eprintln!("wrote {} to start from", path.display());
        if is_update {
            bail!("read it through before running the updates in it");
        }
    }
    let config = load_config(&path)?;
    // Leaked, since threads that nothing waits for use both until the end.
    let config: &Config = Box::leak(Box::new(config));
    let store: &Store = Box::leak(Box::new(Store::open(paths::state_dir())?));
    let is_interactive = stdin().is_terminal() && stdout().is_terminal();
    if !is_update && !is_interactive {
        return print_changes(News::load(config, store), cli.name.as_deref()).map(|()| true);
    }
    let mut runner = Runner::new(config, store, is_interactive);
    if is_update {
        runner.run(None)?;
    }
    let news = News::load(config, store);
    if is_interactive {
        let starter = is_starter.then_some(path);
        return ui::App::new(news, runner, cli.name.unwrap_or_default(), starter).open();
    }
    Ok(update_plainly(news, runner))
}

fn write_starter(path: &Path) -> Result<bool> {
    let write = || {
        fs::create_dir_all(path.parent().unwrap_or(path))?;
        File::create_new(path)?.write_all(include_bytes!("../config.example.toml"))
    };
    match write() {
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(false),
        result => {
            result.map(|()| true).with_context(|| format!("could not write {}", path.display()))
        }
    }
}

fn load_config(path: &Path) -> Result<Config> {
    let text =
        fs::read_to_string(path).with_context(|| format!("could not read {}", path.display()))?;
    let config = Config::parse(&text).with_context(|| format!("in {}", path.display()))?;
    // Its commands run from the folder it is really in, past any symlink, so they
    // can name scripts beside it, and never pick up settings from wherever this was
    // started.
    let file = path.canonicalize()?;
    env::set_current_dir(file.parent().unwrap_or(&file))?;
    Ok(config)
}

fn print_changes(mut news: News, name: Option<&str>) -> Result<()> {
    news.wait();
    report::print_warnings(&news);
    let Some(name) = name else {
        for Item { change, .. } in news.items[news.unread()].iter().rev() {
            println!("{:<13} {:<23} {}", change.tool, change.name, change.summary());
        }
        return Ok(());
    };
    let change = news.items.iter().map(|item| &item.change).rfind(|change| change.name == name);
    let change = change.with_context(|| format!("no change to {name} seen yet"))?;
    let notes = notes::fetch(news.config, change)?;
    println!("{} {}\n{}\n\n{}", change.name, change.versions(), notes.url, notes.text);
    Ok(())
}

fn update_plainly(mut news: News, mut runner: Runner) -> bool {
    const FAILURE_LINES: usize = 40;
    const TICK: Duration = Duration::from_millis(20);
    /// How long to wait to find out if any of the changes are breaking.
    const NOTES_WAIT: Duration = Duration::from_secs(5);
    let mut left: Vec<usize> = (0..runner.jobs.len()).collect();
    while !left.is_empty() {
        news.tick();
        runner.tick(&mut news);
        for i in left.extract_if(.., |&mut i| runner.jobs[i].state.is_over()) {
            let job = &runner.jobs[i];
            let time = text::duration(job.elapsed);
            let icon = report::icon(job).content;
            report::say(format_args!("{icon} {} {time}", job.tool.name));
        }
        thread::sleep(TICK);
    }
    let done = Instant::now();
    let own: Vec<_> = runner.jobs.iter().flat_map(|job| &job.changes).collect();
    while news.checking().any(|i| own.contains(&&i)) && done.elapsed() < NOTES_WAIT {
        news.tick();
        thread::sleep(TICK);
    }
    report::say("");
    report::print(&runner, &news, FAILURE_LINES);
    runner.passed()
}
