//! What an update did, as lines for the interface, the terminal, or a pipe.

use std::env;
use std::io::{IsTerminal, stdout};

use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};

use crate::history::Change;
use crate::news::News;
use crate::runner::{Job, Runner, State};
use crate::text::{Notice, duration, notice, wrap};

pub fn icon(state: State) -> Span<'static> {
    match state {
        State::Waiting | State::Running => "·".dim(),
        State::Passed => "✓".green(),
        State::Failed => "✗".red(),
        State::Cancelled => "⊘".yellow(),
    }
}

pub fn log_line(text: String) -> Line<'static> {
    match notice(&text) {
        Some(Notice::Error) => text.red().into(),
        Some(Notice::Warning) => text.yellow().into(),
        None => text.into(),
    }
}

pub fn change_lines(changes: &[Change]) -> Vec<Line<'static>> {
    let width = changes.iter().map(|change| change.name.chars().count()).max().unwrap_or(0);
    changes
        .iter()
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
    let text = match job.elapsed() {
        time if time.is_zero() => what.to_string(),
        time => format!("{what} after {}", duration(time)),
    };
    Some(if job.state == State::Failed { text.red() } else { text.yellow() }.bold().into())
}

/// The end of a failed step's log, or the warnings in any other's.
fn from_log(job: &Job, failure_lines: usize, width: usize) -> Vec<Line<'static>> {
    let styled = |line: &String| {
        let style = log_line(line.clone()).spans[0].style;
        wrap(line, width).into_iter().map(move |part| Line::from(Span::styled(part, style)))
    };
    if job.state != State::Failed {
        return job.notices.iter().flat_map(styled).collect();
    }
    let log: Vec<String> = job.log.all_lines().filter(|line| !line.trim().is_empty()).collect();
    let hidden = log.len().saturating_sub(failure_lines);
    let mut lines = Vec::new();
    if hidden > 0 {
        // Only outside the interface, which has the whole log a key away.
        let place = if width == usize::MAX {
            format!(" in {}", job.log.path.display())
        } else {
            String::new()
        };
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
    lines.extend(change_lines(&job.suspects));
    lines
}

/// The lines beside a label on the first of them.
fn beside(label: Vec<Span<'static>>, lines: Vec<Line<'static>>) -> Vec<Line<'static>> {
    let indent = " ".repeat(Line::from(label.clone()).width());
    let mut label = Some(label);
    lines
        .into_iter()
        .map(|line| {
            let mut spans = label.take().unwrap_or_else(|| vec![indent.clone().into()]);
            spans.extend(line.spans);
            Line::from(spans)
        })
        .collect()
}

/// Whether a finished run left nothing to read.
pub fn all_quiet(runner: &Runner) -> bool {
    let is_quiet = |job: &Job| job.changes.is_empty() && job.notices.is_empty();
    runner.jobs.iter().all(|job| job.state == State::Passed && is_quiet(job))
}

/// The whole run: what needs attention, and then what changed.
pub fn run_lines(
    runner: &Runner,
    news: &News,
    failure_lines: usize,
    width: usize,
) -> Vec<Line<'static>> {
    let over = || runner.jobs.iter().filter(|job| job.state.is_over());
    let is_breaking = |change| news.position(change).is_some_and(|i| news.is_breaking(i));
    let mut changes: Vec<(&Change, bool)> =
        over().flat_map(|job| &job.changes).map(|change| (change, is_breaking(change))).collect();
    changes.sort_by_key(|(_, is_breaking)| !is_breaking);
    let steps = over().map(|job| &job.step.name);
    let names = steps.chain(changes.iter().map(|(change, _)| &change.name));
    let name_width = names.map(|name| name.chars().count()).max().unwrap_or(0);
    let room = width.saturating_sub(if width == usize::MAX { 0 } else { name_width + 4 });
    let attention: Vec<(&Job, Vec<Line>)> = over()
        .map(|job| {
            let mut lines: Vec<Line> = outcome(job).into_iter().collect();
            lines.extend(from_log(job, failure_lines, room));
            (job, lines)
        })
        .filter(|(_, lines)| !lines.is_empty())
        .collect();
    let label = |mark: Span<'static>, name: &str| {
        vec![mark, " ".into(), format!("{name:<name_width$}  ").bold()]
    };

    let mut lines = Vec::new();
    for (job, about) in attention {
        let mark = if job.state == State::Passed { "!".yellow() } else { icon(job.state) };
        lines.extend(beside(label(mark, &job.step.name), about));
    }
    if !lines.is_empty() && !changes.is_empty() {
        lines.push(Line::default());
    }
    for (change, is_breaking) in changes {
        let mut line = Line::from(amount(change));
        if is_breaking {
            line.push_span("   breaking change".yellow());
        }
        let mark = if is_breaking { "!".yellow().bold() } else { " ".into() };
        lines.extend(beside(label(mark, &change.name), vec![line]));
    }
    lines
}

pub fn verdict(runner: &Runner) -> Line<'static> {
    let count = |state| runner.jobs.iter().filter(|job| job.state == state).count();
    let (failed, cancelled) = (count(State::Failed), count(State::Cancelled));
    let all = || runner.jobs.iter().flat_map(|job| &job.changes);
    let changed = match all().count() {
        0 => None,
        n if all().all(|c| c.old.is_some() && c.new.is_some()) => Some(format!("{n} updated")),
        n => Some(format!("{n} changed")),
    };
    let counts = [
        (failed > 0).then(|| format!("{failed} failed")),
        (cancelled > 0).then(|| format!("{cancelled} cancelled")),
        changed.clone(),
    ];
    let counts = counts.into_iter().flatten().collect::<Vec<_>>().join(", ");
    let verdict = match () {
        () if failed > 0 => format!("✗ {counts}").red(),
        () if cancelled > 0 => format!("⊘ {counts}").yellow(),
        () if changed.is_some() => format!("✓ {counts}").green(),
        () if all_quiet(runner) => "✓ everything up to date".green(),
        () => "✓ done".green(),
    };
    let time = format!(" · {}", duration(runner.elapsed()));
    Line::from(vec![verdict.bold(), time.dim()])
}

/// What to do next, for under the verdict once the prompt is back.
pub fn next_step(runner: &Runner) -> Option<Span<'static>> {
    let name = env!("CARGO_PKG_NAME");
    if runner.jobs.iter().any(|job| job.state == State::Failed) {
        Some(" · run it again to retry".dim())
    } else if runner.jobs.iter().any(|job| !job.changes.is_empty()) {
        Some(format!(" · {name} for details").dim())
    } else {
        None
    }
}

pub fn print_lines(lines: &[Line]) {
    let no_colour = env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
    let colour = stdout().is_terminal() && !no_colour;
    for line in lines {
        println!("{}", to_ansi(line, colour));
    }
}

pub fn to_ansi(line: &Line, colour: bool) -> String {
    let mut out = String::new();
    for span in &line.spans {
        let codes = if colour { codes(span.style) } else { String::new() };
        if codes.is_empty() {
            out += &span.content;
        } else {
            out += &["\x1b[", &codes, "m", &span.content, "\x1b[0m"].concat();
        }
    }
    out.trim_end().to_string()
}

fn codes(style: Style) -> String {
    let mut codes = Vec::new();
    if style.add_modifier.contains(Modifier::BOLD) {
        codes.push("1");
    }
    if style.add_modifier.contains(Modifier::DIM) {
        codes.push("2");
    }
    match style.fg {
        Some(Color::Red) => codes.push("31"),
        Some(Color::Green) => codes.push("32"),
        Some(Color::Yellow) => codes.push("33"),
        Some(Color::Cyan) => codes.push("36"),
        _ => {}
    }
    codes.join(";")
}
