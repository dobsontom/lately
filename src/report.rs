use std::fmt::Display;
use std::io::Write;

use anstream::eprintln;
use ratatui::backend::IntoCrossterm;
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};

use crate::news::{Item, News};
use crate::runner::{Job, Runner, State};
use crate::text::{count, duration, notice, wrap};

pub fn print(runner: &Runner, news: &News, failure_lines: usize) {
    let mut lines = run_lines(runner, news, failure_lines, None);
    for job in runner.jobs.iter().filter(|job| job.state == State::Running) {
        let log = job.log.path.display();
        lines.push(format!("{} is still running: {log}", job.tool.name).into());
    }
    let next = if runner.jobs.iter().any(|job| job.state == State::Failed) {
        " · run it again to retry"
    } else if runner.jobs.iter().any(|job| !job.changes.is_empty()) {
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

/// Not `println!`, which can panic: an update has to end its steps and record what
/// they did even where nothing more can be written.
pub fn say(line: impl Display) {
    let _ = writeln!(anstream::stdout(), "{line}");
}

pub fn print_warnings(news: &News) {
    for (tool, error) in &news.failures {
        eprintln!("warning: {tool}: {error}");
    }
}

pub fn run_lines(
    runner: &Runner,
    news: &News,
    failure_lines: usize,
    width: Option<usize>,
) -> Vec<Line<'static>> {
    let jobs = &runner.jobs;
    let changes: Vec<_> = jobs.iter().flat_map(|job| job.changes.iter().copied()).collect();
    let names = jobs.iter().map(|job| &job.tool.name);
    let names = names.chain(changes.iter().map(|&i| &news.items[i].change.name));
    let name_width = names.map(|name| name.chars().count()).max().unwrap_or(0);

    let mut lines = Vec::new();
    for job in jobs {
        let about = outcome(job).into_iter().chain(from_log(job, news, failure_lines, width));
        for (i, line) in about.enumerate() {
            let (mark, name) =
                if i > 0 { (" ".into(), "") } else { (icon(job), job.tool.name.as_str()) };
            lines.push(label(mark, name, name_width).into_iter().chain(line.spans).collect());
        }
    }
    if !lines.is_empty() && !changes.is_empty() {
        lines.push(Line::default());
    }
    lines.extend(change_lines(&changes, news, name_width));
    let fit = |line| wrap(line, name_width + 4, width.unwrap_or(usize::MAX));
    lines.into_iter().flat_map(fit).collect()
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

fn from_log(
    job: &Job,
    news: &News,
    failure_lines: usize,
    width: Option<usize>,
) -> Vec<Line<'static>> {
    if job.state != State::Failed {
        return job.notices.iter().cloned().map(log_line).collect();
    }
    let log: Vec<String> = job.log.all_lines().filter(|line| !line.trim().is_empty()).collect();
    let (earlier, last) = log.split_at(log.len().saturating_sub(failure_lines));
    let errors = earlier.iter().filter(|line| notice(line) == Some(Color::Red));
    let errors = errors.filter(|line| !news.config.settings.hides(line));
    let errors: Vec<_> = errors.take(failure_lines).collect();
    let hidden = earlier.len() - errors.len();
    let mut lines = Vec::new();
    if hidden > 0 {
        // Only outside the interface, which has the whole log a key away.
        let place =
            if width.is_none() { format!(" in {}", job.log.path.display()) } else { String::new() };
        lines.push(format!("… {}{place}", count(hidden, "earlier line")).dim().into());
    }
    lines.extend(errors.into_iter().chain(last).cloned().map(log_line));
    lines.extend(suspect_lines(job, news));
    lines
}

pub fn log_line(line: String) -> Line<'static> {
    let style = Style { fg: notice(&line), ..Style::new() };
    Span::styled(line, style).into()
}

pub fn suspect_lines(job: &Job, news: &News) -> Vec<Line<'static>> {
    if job.suspects.is_empty() {
        return Vec::new();
    }
    let mut lines = vec!["changed since it last passed".bold().into()];
    lines.extend(change_lines(&job.suspects, news, 0));
    lines
}

pub fn change_lines(changes: &[usize], news: &News, min_width: usize) -> Vec<Line<'static>> {
    let mut items: Vec<_> = changes.iter().map(|&i| &news.items[i]).collect();
    items.sort_by_key(|item| !item.is_breaking());
    let widths = items.iter().map(|item| item.change.name.chars().count());
    let width = widths.max().unwrap_or(0).max(min_width);
    let line = |item: &Item| {
        let (mark, note) = if item.is_breaking() {
            ("!".yellow().bold(), "  breaking change")
        } else {
            (" ".into(), "")
        };
        let [mark, name] = label(mark, &item.change.name, width);
        Line::from(vec![mark, name, item.change.summary().cyan(), note.yellow()])
    };
    items.into_iter().map(line).collect()
}

fn label(mark: Span<'static>, name: &str, width: usize) -> [Span<'static>; 2] {
    [mark, format!(" {name:<width$}  ").bold()]
}

pub fn icon(job: &Job) -> Span<'static> {
    match job.state {
        State::Idle => " ".into(),
        State::Waiting | State::Running => "·".dim(),
        State::Passed if !job.notices.is_empty() => "!".yellow().bold(),
        State::Passed => "✓".green(),
        State::Failed => "✗".red(),
        State::Cancelled => "⊘".yellow(),
    }
}

pub fn verdict(runner: &Runner, news: &News) -> Line<'static> {
    let count = |state| runner.jobs.iter().filter(|job| job.state == state).count();
    let (failed, cancelled) = (count(State::Failed), count(State::Cancelled));
    let running = count(State::Running);
    let changes = || runner.jobs.iter().flat_map(|job| &job.changes);
    let is_all_updates = changes().all(|&i| news.items[i].can_break());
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
        () if all_quiet(runner) => "✓ everything is up to date".green(),
        () => "✓ done".green(),
    };
    let time = format!(" · {}", duration(runner.elapsed));
    Line::from(vec![verdict.bold(), time.dim()])
}

pub fn all_quiet(runner: &Runner) -> bool {
    runner.jobs.iter().all(|job| job.state == State::Passed && is_quiet(job))
}

/// Whether `run_lines` has nothing to say about it.
pub fn is_quiet(job: &Job) -> bool {
    let is_bad = matches!(job.state, State::Failed | State::Cancelled);
    !is_bad && job.changes.is_empty() && job.notices.is_empty()
}
