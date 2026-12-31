//! An update in full: its steps, beside a summary or the selected one's log.

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::{ListState, Paragraph};

use super::widgets::{Hint, SIDE_BY_SIDE, TextPane, list, pane, row, spinner, split};
use crate::news::News;
use crate::report;
use crate::runner::{Runner, State};
use crate::text::{duration, notice};

const LIST_WIDTH: u16 = 32;
/// The end of a log is all that is drawn, since wrapping it costs time on every
/// frame.
const LOG_LINES: usize = 2000;
const FAILURE_LINES: usize = 8;
const MIN_LINES: usize = 10;

pub struct RunView {
    pub runner: Runner,
    /// The summary, and then each step.
    selected: usize,
    list: ListState,
    text: TextPane,
}

impl RunView {
    pub fn new(runner: Runner) -> RunView {
        RunView { runner, selected: 0, list: ListState::default(), text: TextPane::default() }
    }

    fn selected_job(&self) -> Option<usize> {
        self.selected.checked_sub(1)
    }

    /// An error is for the user to read.
    pub fn press(&mut self, key: KeyEvent) -> Result<(), String> {
        if self.text.press(key) {
            return Ok(());
        }
        let job = self.selected_job().map(|i| (i, &self.runner.jobs[i]));
        match (key.code, job) {
            (KeyCode::Down | KeyCode::Char('j'), _) => self.select(self.selected + 1),
            (KeyCode::Up | KeyCode::Char('k'), _) => self.select(self.selected.saturating_sub(1)),
            (KeyCode::Char('x'), Some((i, job))) if job.can_cancel() => self.runner.cancel(i),
            (KeyCode::Char('x'), Some((_, job))) if job.state == State::Running => {
                return Err(format!("{} is not safe to stop half way", job.tool.name));
            }
            (KeyCode::Char('x'), _) => {
                return Err("select a running or waiting step to cancel it".into());
            }
            (KeyCode::Char('r'), _) if self.can_run() => {
                return self.runner.run(self.selected_job()).map_err(|error| format!("{error:#}"));
            }
            (KeyCode::Char('r'), _) => return Err("that is still running".into()),
            (KeyCode::Char('R'), _) => {
                return self.runner.retry_failed().map_err(|error| format!("{error:#}"));
            }
            _ => {}
        }
        Ok(())
    }

    fn select(&mut self, row: usize) {
        self.selected = row.min(self.runner.jobs.len());
        self.text.reset();
    }

    /// Whether the selected step is not running, or none is.
    fn can_run(&self) -> bool {
        let is_over = |i: usize| self.runner.jobs[i].state.is_over();
        self.selected_job().map_or_else(|| self.runner.is_done(), is_over)
    }

    /// The selected step's first breaking change, or else its first.
    pub fn change_to_open(&self, news: &News) -> Option<usize> {
        let jobs = &self.runner.jobs;
        let jobs = self.selected_job().map_or(&jobs[..], |i| &jobs[i..=i]);
        let changes = jobs.iter().flat_map(|job| job.changes.iter().copied());
        changes.min_by_key(|&i| !news.items[i].is_breaking())
    }

    pub fn progress(&self) -> Vec<Span<'static>> {
        let in_state = |state| self.runner.jobs.iter().filter(move |job| job.state == state);
        let asked = || self.runner.jobs.iter().filter(|job| job.state != State::Idle);
        let over = asked().filter(|job| job.state.is_over()).count();
        let failed = in_state(State::Failed).count();
        let mut spans = vec![
            spinner().cyan(),
            format!(" {over}/{} · {}", asked().count(), duration(self.runner.elapsed)).into(),
        ];
        if failed > 0 {
            spans.push(format!(" · {failed} failed").red());
        }
        let running: Vec<&str> =
            in_state(State::Running).map(|job| job.tool.name.as_str()).collect();
        spans.push(format!("   {}", running.join(" · ")).dim());
        spans
    }

    pub fn hints(&self, news: &News) -> Vec<Hint> {
        let mut hints = Vec::new();
        let job = self.selected_job().map(|i| &self.runner.jobs[i]);
        let is_new = job.map_or(!self.runner.has_run(), |job| job.state == State::Idle);
        match job {
            None if self.can_run() && is_new => hints.push(("r", "update everything")),
            Some(_) if self.can_run() && is_new => hints.push(("r", "run this step")),
            _ if self.can_run() => hints.push(("r", "run again")),
            Some(job) if job.can_cancel() => hints.push(("x", "cancel")),
            _ => {}
        }
        let unfinished = |state| matches!(state, State::Failed | State::Cancelled);
        if self.runner.jobs.iter().any(|job| unfinished(job.state)) {
            hints.push(("R", "retry failed"));
        }
        if self.change_to_open(news).is_some() {
            hints.push(("enter", "release notes"));
        }
        hints.extend(self.text.hints());
        hints
    }

    /// How many lines it needs, so a short run leaves the rest of the terminal
    /// as it was.
    pub fn height(&self, news: &News, width: u16) -> usize {
        let steps = self.runner.jobs.len() + 1;
        if width < SIDE_BY_SIDE {
            return steps + 2 + self.summary(news, width).len();
        }
        self.summary(news, width - LIST_WIDTH).len().max(steps).max(MIN_LINES)
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, news: &News) {
        let [left, mut right] = split(area, LIST_WIDTH);
        self.draw_steps(frame, left, news);

        let Some(i) = self.selected_job() else {
            let lines = self.summary(news, right.width);
            return self.text.draw(frame, right, "summary", lines, false);
        };
        let job = &self.runner.jobs[i];
        let mut title =
            format!("{} · {}", job.tool.name, job.tool.about.as_deref().unwrap_or(job.command));
        let mut changes = report::change_lines(job.changes.iter().map(|&i| &news.items[i].change));
        changes.extend(report::suspect_lines(job));
        let log = job.log.all_lines().skip(job.log.lines.len().saturating_sub(LOG_LINES));
        let coloured = |line: String| {
            let colour = notice(&line).unwrap_or_default();
            Line::from(line).fg(colour)
        };
        let log: Vec<Line> = log.map(coloured).collect();
        if log.is_empty() {
            let nothing = || vec![self.nothing_logged(i).into()];
            let lines = if changes.is_empty() { nothing() } else { changes };
            return self.text.draw(frame, right, &title, lines, false);
        }
        if !changes.is_empty() {
            let height = u16::try_from(changes.len() + 2).unwrap_or(u16::MAX);
            let height = Constraint::Length(height.min(right.height / 2));
            let [top, bottom] = Layout::vertical([height, Constraint::Min(3)]).areas(right);
            frame.render_widget(Paragraph::new(changes).block(pane(&title)), top);
            (right, title) = (bottom, "log".into());
        }
        self.text.draw(frame, right, &title, log, true);
    }

    fn draw_steps(&mut self, frame: &mut Frame, area: Rect, news: &News) {
        let width = usize::from(area.width).saturating_sub(4);
        let changed = self.runner.jobs.iter().map(|job| job.changes.len()).sum();
        let mut rows = vec![row(" ".into(), "summary", &count(changed), width).bold()];
        for (i, job) in self.runner.jobs.iter().enumerate() {
            let icon = match job.state {
                State::Running if job.cancelled.is_some() => spinner().yellow(),
                State::Running => spinner().cyan(),
                state => report::icon(state),
            };
            let detail = match (job.state, &self.runner.waits_for(i)[..]) {
                (State::Idle, _) | (State::Waiting, []) => String::new(),
                (State::Waiting, [name]) => format!("after {name}"),
                (State::Waiting, names) => format!("after {} others", names.len()),
                _ => format!("{} {}", count(job.changes.len()), duration(job.elapsed)),
            };
            rows.push(row(icon, &job.tool.name, detail.trim(), width));
        }
        self.list.select(Some(self.selected));
        let steps = list("steps", rows, news.config.settings.highlight);
        frame.render_stateful_widget(steps, area, &mut self.list);
    }

    /// For a pane this wide.
    fn summary(&self, news: &News, width: u16) -> Vec<Line<'static>> {
        let room = usize::from(width).saturating_sub(4);
        let lines = report::run_lines(&self.runner, news, FAILURE_LINES, Some(room));
        if !lines.is_empty() {
            return lines;
        }
        let status = match () {
            () if !self.runner.has_run() => "r updates everything, or only the step you select",
            () if !self.runner.is_done() => "nothing yet",
            () if report::all_quiet(&self.runner) => "everything is up to date",
            () => "nothing changed",
        };
        vec![status.dim().into()]
    }

    fn nothing_logged(&self, i: usize) -> String {
        match (self.runner.jobs[i].state, &self.runner.waits_for(i)[..]) {
            (State::Idle, _) => "not run yet".into(),
            (State::Waiting, []) => "about to start".into(),
            (State::Waiting, names) => format!("waiting for {}", names.join(", ")),
            (State::Running, _) => "running, with nothing printed yet".into(),
            (State::Passed, _) => "nothing to update".into(),
            (State::Failed, _) => "failed without printing anything".into(),
            (State::Cancelled, _) => "cancelled before it printed anything".into(),
        }
    }
}

fn count(changes: usize) -> String {
    if changes == 0 { String::new() } else { format!("+{changes}") }
}
