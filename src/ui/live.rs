//! An update as one line, which most runs need no more than.

use std::io::{Result, Stdout, stdout};

use ratatui::crossterm::cursor::{Hide, MoveToColumn, Show};
use ratatui::crossterm::execute;
use ratatui::crossterm::style::Print;
use ratatui::crossterm::terminal::{Clear, ClearType, disable_raw_mode, enable_raw_mode, size};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};

use crate::report;
use crate::runner::{Runner, State};
use crate::text::duration;

/// The terminal while it holds the line. Dropping it takes the line away.
pub struct LiveLine {
    out: Stdout,
}

impl LiveLine {
    pub fn start() -> Result<LiveLine> {
        enable_raw_mode()?;
        let mut live = LiveLine { out: stdout() };
        execute!(live.out, Hide)?;
        Ok(live)
    }

    pub fn draw(&mut self, line: Line) -> Result<()> {
        let hint = "any key for details";
        // One short of the edge, where some terminals would wrap.
        let width = usize::from(size()?.0).saturating_sub(1);
        let mut line = cut(line, width);
        let gap = width.saturating_sub(line.width() + hint.len());
        if gap >= 2 {
            line.push_span(" ".repeat(gap));
            line.push_span(hint.dim());
        }
        let text = report::to_ansi(&line, true);
        execute!(self.out, MoveToColumn(0), Clear(ClearType::CurrentLine), Print(text))
    }
}

impl Drop for LiveLine {
    fn drop(&mut self) {
        let _ = execute!(self.out, MoveToColumn(0), Clear(ClearType::CurrentLine), Show);
        let _ = disable_raw_mode();
    }
}

fn cut(line: Line, width: usize) -> Line<'static> {
    let mut room = width;
    let spans = line.spans.into_iter().map(|span| {
        let text: String = span.content.chars().take(room).collect();
        room -= text.chars().count();
        Span::styled(text, span.style)
    });
    Line::from_iter(spans)
}

pub fn progress(runner: &Runner, spinner: &'static str, is_stopping: bool) -> Line<'static> {
    let in_state = |state| runner.jobs.iter().filter(move |job| job.state == state);
    let running = || in_state(State::Running).map(|job| job.step.name.as_str());
    if runner.is_done() {
        return Line::from(vec![spinner.cyan(), " reading release notes".dim()]);
    }
    if is_stopping {
        let names = running().collect::<Vec<_>>().join(", ");
        return format!("{spinner} stopping {names}, ctrl-c again to leave it running")
            .yellow()
            .into();
    }
    let over = runner.jobs.iter().filter(|job| job.state.is_over()).count();
    let failed = in_state(State::Failed).count();
    let mut spans = vec![
        spinner.cyan(),
        format!(" {over}/{} · {}", runner.jobs.len(), duration(runner.elapsed())).into(),
    ];
    if failed > 0 {
        spans.push(format!(" · {failed} failed").red());
    }
    spans.push(format!("   {}", running().collect::<Vec<_>>().join(" · ")).dim());
    Line::from(spans)
}
