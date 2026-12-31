//! What an update did, as lines for the interface, the terminal, or a pipe.

use anstream::println;
use ratatui::backend::IntoCrossterm;
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};

use crate::history::Change;
use crate::news::{Item, News};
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
    let (breaking, other): (Vec<&Item>, Vec<_>) = changes.partition(|item| item.is_breaking());
    let changes = || breaking.iter().chain(&other).map(|item| &item.change);
    let names = jobs.iter().map(|job| &job.tool.name).chain(changes().map(|change| &change.name));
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
    if !lines.is_empty() && changes().next().is_some() {
        lines.push(Line::default());
    }
    for Item { change, .. } in breaking {
        let mut line = label("!".yellow().bold(), &change.name);
        line.extend([amount(change), "   breaking change".yellow()]);
        lines.push(line.into());
    }
    for Item { change, .. } in other {
        let mut line = label(" ".into(), &change.name);
        line.push(amount(change));
        lines.push(line.into());
    }
    lines
}

pub fn verdict(runner: &Runner, news: &News) -> Line<'static> {
    let count = |state| runner.jobs.iter().filter(|job| job.state == state).count();
    let (failed, cancelled) = (count(State::Failed), count(State::Cancelled));
    let running = count(State::Running);
    let all = || runner.jobs.iter().flat_map(|job| job.changes(news));
    let changed = match all().count() {
        0 => None,
        n if all().all(|i| news.items[i].can_break()) => Some(format!("{n} updated")),
        n => Some(format!("{n} changed")),
    };
    let counts = [
        (failed > 0).then(|| format!("{failed} failed")),
        (cancelled > 0).then(|| format!("{cancelled} cancelled")),
        (running > 0).then(|| format!("{running} still running")),
        changed.clone(),
    ];
    let counts = counts.into_iter().flatten().collect::<Vec<_>>().join(", ");
    let verdict = match () {
        () if failed > 0 => format!("✗ {counts}").red(),
        () if cancelled + running > 0 => format!("⊘ {counts}").yellow(),
        () if changed.is_some() => format!("✓ {counts}").green(),
        () if all_quiet(runner, news) => "✓ everything up to date".green(),
        () => "✓ done".green(),
    };
    let time = format!(" · {}", duration(runner.elapsed));
    Line::from(vec![verdict.bold(), time.dim()])
}

/// What to do next, for under the verdict once the prompt is back.
fn next_step(runner: &Runner, news: &News) -> Option<Span<'static>> {
    let name = env!("CARGO_PKG_NAME");
    if runner.jobs.iter().any(|job| job.state == State::Failed) {
        Some(" · run it again to retry".dim())
    } else if runner.jobs.iter().any(|job| job.changes(news).next().is_some()) {
        Some(format!(" · {name} for details").dim())
    } else {
        None
    }
}

pub fn print(runner: &Runner, news: &News, failure_lines: usize) {
    let mut lines = run_lines(runner, news, failure_lines, None);
    for job in runner.jobs.iter().filter(|job| job.state == State::Running) {
        let log = job.log.path.display();
        lines.push(format!("{} is still running: {log}", job.tool.name).into());
    }
    let mut last = verdict(runner, news);
    last.spans.extend(next_step(runner, news));
    lines.push(last);
    for line in lines {
        let styled = line.iter().map(|span| span.style.into_crossterm().apply(&span.content));
        println!("{}", styled.map(|span| span.to_string()).collect::<String>());
    }
    print_warnings(news);
}

pub fn print_warnings(news: &News) {
    for (tool, error) in &news.failures {
        eprintln!("warning: {tool}: {error}");
    }
}
