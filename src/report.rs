//! What an update did, as lines for the interface, the terminal, or a pipe.

use std::fmt::Display;
use std::io::Write;

use anstream::eprintln;
use ratatui::backend::IntoCrossterm;
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};

use crate::history::Change;
use crate::news::News;
use crate::runner::{Job, Runner, State};
use crate::text::{duration, notice, wrap};

pub fn icon(state: State) -> Span<'static> {
    match state {
        State::Waiting | State::Running => "·".dim(),
        State::Passed => "✓".green(),
        State::Failed => "✗".red(),
        State::Cancelled => "⊘".yellow(),
    }
}

pub fn change_lines<'a>(changes: impl Iterator<Item = &'a Change> + Clone) -> Vec<Line<'static>> {
    let width = changes.clone().map(|change| change.name.chars().count()).max().unwrap_or(0);
    changes
        .map(|change| Line::from(vec![format!("{:<width$}  ", change.name).into(), amount(change)]))
        .collect()
}

fn amount(change: &Change) -> Span<'static> {
    let text = change.summary();
    match (&change.old, &change.new) {
        (None, _) => text.green(),
        (_, None) => text.red(),
        _ => text.cyan(),
    }
}

fn outcome(job: &Job) -> Option<Line<'static>> {
    let what = match job.state {
        State::Failed => "failed",
        State::Cancelled => "cancelled",
        _ => return None,
    };
    let text = match job.elapsed {
        time if time.is_zero() => what.to_string(),
        time => format!("{what} after {}", duration(time)),
    };
    Some(if job.state == State::Failed { text.red() } else { text.yellow() }.bold().into())
}

/// The end of a failed step's log, or the warnings in any other's.
fn from_log(job: &Job, failure_lines: usize, width: Option<usize>) -> Vec<Line<'static>> {
    let styled = |line: &String| {
        let style = Style { fg: notice(line), ..Style::new() };
        let parts = wrap(line, width.unwrap_or(usize::MAX));
        parts.into_iter().map(move |part| Line::from(Span::styled(part, style)))
    };
    if job.state != State::Failed {
        return job.notices.iter().flat_map(styled).collect();
    }
    let log: Vec<String> = job.log.all_lines().filter(|line| !line.trim().is_empty()).collect();
    let hidden = log.len().saturating_sub(failure_lines);
    let mut lines = Vec::new();
    if hidden > 0 {
        // Only outside the interface, which has the whole log a key away.
        let place =
            if width.is_none() { format!(" in {}", job.log.path.display()) } else { String::new() };
        lines.push(format!("… {hidden} earlier lines{place}").dim().into());
    }
    lines.extend(log[hidden..].iter().flat_map(styled));
    lines.extend(suspect_lines(job));
    lines
}

/// What a failed check might be down to.
pub fn suspect_lines(job: &Job) -> Vec<Line<'static>> {
    if job.suspects.is_empty() {
        return Vec::new();
    }
    let mut lines = vec!["changed since it last passed:".bold().into()];
    lines.extend(change_lines(job.suspects.iter()));
    lines
}

/// Whether a finished run left nothing to read.
pub fn all_quiet(runner: &Runner, news: &News) -> bool {
    let is_quiet = |job: &Job| job.changes(news).next().is_none() && job.notices.is_empty();
    runner.jobs.iter().all(|job| job.state == State::Passed && is_quiet(job))
}

/// The whole run: what needs attention, and then what changed.
pub fn run_lines(
    runner: &Runner,
    news: &News,
    failure_lines: usize,
    width: Option<usize>,
) -> Vec<Line<'static>> {
    let jobs = &runner.jobs;
    let changes = jobs.iter().flat_map(|job| job.changes(news)).map(|i| &news.items[i]);
    let mut changes: Vec<_> = changes.map(|item| (item.is_breaking(), &item.change)).collect();
    changes.sort_by_key(|(is_breaking, _)| !is_breaking);
    let names = jobs.iter().map(|job| &job.tool.name);
    let names = names.chain(changes.iter().map(|(_, change)| &change.name));
    let name_width = names.map(|name| name.chars().count()).max().unwrap_or(0);
    let label = |mark: Span<'static>, name: &str| {
        vec![mark, " ".into(), format!("{name:<name_width$}  ").bold()]
    };

    let room = width.map(|width| width.saturating_sub(name_width + 4));
    let mut lines = Vec::new();
    for job in jobs {
        let about = outcome(job).into_iter().chain(from_log(job, failure_lines, room));
        for (i, line) in about.enumerate() {
            let label = match job.state {
                _ if i > 0 => label(" ".into(), ""),
                State::Passed => label("!".yellow(), &job.tool.name),
                state => label(icon(state), &job.tool.name),
            };
            lines.push(label.into_iter().chain(line.spans).collect());
        }
    }
    if !lines.is_empty() && !changes.is_empty() {
        lines.push(Line::default());
    }
    for (is_breaking, change) in changes {
        let mark = if is_breaking { "!".yellow().bold() } else { " ".into() };
        let mut line = label(mark, &change.name);
        line.push(amount(change));
        line.extend(is_breaking.then(|| "   breaking change".yellow()));
        lines.push(line.into());
    }
    lines
}

pub fn verdict(runner: &Runner, news: &News) -> Line<'static> {
    let count = |state| runner.jobs.iter().filter(|job| job.state == state).count();
    let (failed, cancelled) = (count(State::Failed), count(State::Cancelled));
    let running = count(State::Running);
    let changes = || runner.jobs.iter().flat_map(|job| job.changes(news));
    let is_all_updates = changes().all(|i| news.items[i].can_break());
    let counts = [
        (failed, "failed"),
        (cancelled, "cancelled"),
        (running, "still running"),
        (changes().count(), if is_all_updates { "updated" } else { "changed" }),
    ];
    let counts = counts.iter().filter(|(count, _)| *count > 0);
    let counts = counts.map(|(count, what)| format!("{count} {what}")).collect::<Vec<_>>();
    let counts = counts.join(", ");
    let verdict = match () {
        () if failed > 0 => format!("✗ {counts}").red(),
        () if cancelled + running > 0 => format!("⊘ {counts}").yellow(),
        () if !counts.is_empty() => format!("✓ {counts}").green(),
        () if all_quiet(runner, news) => "✓ everything up to date".green(),
        () => "✓ done".green(),
    };
    let time = format!(" · {}", duration(runner.elapsed));
    Line::from(vec![verdict.bold(), time.dim()])
}

pub fn print(runner: &Runner, news: &News, failure_lines: usize) {
    let mut lines = run_lines(runner, news, failure_lines, None);
    for job in runner.jobs.iter().filter(|job| job.state == State::Running) {
        let log = job.log.path.display();
        lines.push(format!("{} is still running: {log}", job.tool.name).into());
    }
    let next = if runner.jobs.iter().any(|job| job.state == State::Failed) {
        " · run it again to retry"
    } else if runner.jobs.iter().any(|job| job.changes(news).next().is_some()) {
        concat!(" · ", env!("CARGO_PKG_NAME"), " for details")
    } else {
        ""
    };
    let mut last = verdict(runner, news);
    last.push_span(next.dim());
    lines.push(last);
    for line in lines {
        let styled = line.iter().map(|span| span.style.into_crossterm().apply(&span.content));
        say(styled.map(|span| span.to_string()).collect::<String>());
    }
    print_warnings(news);
}

/// Prints a line, or goes on without it. An update has to end its steps and
/// record what they did even where nothing more can be written.
pub fn say(line: impl Display) {
    let _ = writeln!(anstream::stdout(), "{line}");
}

pub fn print_warnings(news: &News) {
    for (tool, error) in &news.failures {
        eprintln!("warning: {tool}: {error}");
    }
}
