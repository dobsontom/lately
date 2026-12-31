//! An update in full: its steps, beside a summary or the selected one's log.

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::{ListItem, ListState, Paragraph};

use super::widgets::{Hint, SIDE_BY_SIDE, TextPane, list, pane, row};
use crate::history::Change;
use crate::news::News;
use crate::report;
use crate::runner::{Runner, State};
use crate::text::{day, day_name, duration};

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

pub enum Pressed {
    Nothing,
    Say(String),
    /// A change to show the notes of.
    Open(usize),
}

impl RunView {
    pub fn new(runner: Runner) -> RunView {
        RunView { runner, selected: 0, list: ListState::default(), text: TextPane::default() }
    }

    fn selected_job(&self) -> Option<usize> {
        self.selected.checked_sub(1)
    }

    pub fn press(&mut self, key: KeyEvent, news: &News) -> Pressed {
        if self.text.press(key) {
            return Pressed::Nothing;
        }
        let job = self.selected_job().map(|i| (i, &self.runner.jobs[i]));
        match (key.code, job) {
            (KeyCode::Down | KeyCode::Char('j'), _) => self.select(self.selected + 1),
            (KeyCode::Up | KeyCode::Char('k'), _) => self.select(self.selected.saturating_sub(1)),
            (KeyCode::Enter, _) => {
                return self
                    .change_to_open(news)
                    .map_or(Pressed::Say("nothing has changed here".into()), Pressed::Open);
            }
            (KeyCode::Char('x'), Some((_, job)))
                if job.state == State::Running && !job.step.can_cancel =>
            {
                return Pressed::Say(format!("{} is not safe to stop half way", job.step.name));
            }
            (KeyCode::Char('x'), Some((i, job))) if !job.state.is_over() => self.runner.cancel(i),
            (KeyCode::Char('x'), _) => {
                return Pressed::Say("select a running or waiting step to cancel it".into());
            }
            (KeyCode::Char('r'), Some((i, job))) if job.state.is_over() => self.runner.retry(i),
            (KeyCode::Char('r'), _) => {
                return Pressed::Say("select a finished step to run it again".into());
            }
            (KeyCode::Char('R'), _) => self.runner.retry_failed(),
            _ => {}
        }
        Pressed::Nothing
    }

    fn select(&mut self, row: usize) {
        self.selected = row.min(self.runner.jobs.len());
        self.text.reset();
    }

    /// The selected step's first breaking change, or else its first.
    fn change_to_open(&self, news: &News) -> Option<usize> {
        let jobs = &self.runner.jobs;
        let jobs = self.selected_job().map_or(&jobs[..], |i| &jobs[i..=i]);
        let changes = jobs.iter().flat_map(|job| &job.changes);
        let changes: Vec<usize> = changes.filter_map(|change| news.position(change)).collect();
        let breaking = changes.iter().find(|&&i| news.items[i].is_breaking());
        breaking.or(changes.first()).copied()
    }

    pub fn progress(&self, spinner: &'static str) -> Vec<Span<'static>> {
        let in_state = |state| self.runner.jobs.iter().filter(move |job| job.state == state);
        let over = self.runner.jobs.iter().filter(|job| job.state.is_over()).count();
        let failed = in_state(State::Failed).count();
        let mut spans = vec![
            spinner.cyan(),
            format!(" {over}/{} · {}", self.runner.jobs.len(), duration(self.runner.elapsed()))
                .into(),
        ];
        if failed > 0 {
            spans.push(format!(" · {failed} failed").red());
        }
        let running: Vec<&str> =
            in_state(State::Running).map(|job| job.step.name.as_str()).collect();
        spans.push(format!("   {}", running.join(" · ")).dim());
        spans
    }

    pub fn hints(&self, news: &News) -> Vec<Hint> {
        let mut hints = Vec::new();
        match self.selected_job().map(|i| &self.runner.jobs[i]) {
            Some(job) if job.state.is_over() => hints.push(("r", "run again")),
            Some(job) if job.state == State::Waiting || job.step.can_cancel => {
                hints.push(("x", "cancel"));
            }
            _ => {}
        }
        let unfinished = |state| matches!(state, State::Failed | State::Cancelled);
        if self.runner.jobs.iter().any(|job| unfinished(job.state)) {
            hints.push(("R", "retry failed"));
        }
        if self.change_to_open(news).is_some() {
            hints.push(("enter", "release notes"));
        }
        if self.text.can_scroll() {
            hints.push(("^d/^u", "scroll"));
        }
        hints.push(("j/k", "select"));
        hints
    }

    /// How many lines it needs, so a short run leaves the rest of the terminal
    /// as it was.
    pub fn height(&self, news: &News) -> usize {
        let steps = self.runner.jobs.len() + 1;
        self.summary(news, 80).len().max(steps).max(MIN_LINES)
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, news: &News, spinner: &'static str) {
        let sides = if area.width < SIDE_BY_SIDE {
            Layout::vertical([Constraint::Percentage(40), Constraint::Min(3)])
        } else {
            Layout::horizontal([Constraint::Length(LIST_WIDTH), Constraint::Min(20)])
        };
        let [left, right] = sides.areas(area);
        self.draw_steps(frame, left, news, spinner);

        let Some(i) = self.selected_job() else {
            let lines = self.summary(news, usize::from(right.width).saturating_sub(4));
            return self.text.draw(frame, right, "summary", lines, false);
        };
        let job = &self.runner.jobs[i];
        let title = format!("{} · {}", job.step.name, job.step.about);
        let log: Vec<String> = job.log.all_lines().collect();
        let log: Vec<Line> = log[log.len().saturating_sub(LOG_LINES)..]
            .iter()
            .map(|line| Line::styled(line.clone(), report::log_style(line)))
            .collect();
        if log.is_empty() && job.changes.is_empty() {
            let lines = self.nothing_logged(i, news);
            return self.text.draw(frame, right, &title, lines, false);
        }
        let mut changes = report::change_lines(&job.changes);
        changes.extend(report::suspect_lines(job));
        if log.is_empty() {
            return self.text.draw(frame, right, &title, changes, false);
        }
        if changes.is_empty() {
            return self.text.draw(frame, right, &title, log, true);
        }
        let height = u16::try_from(changes.len() + 2).unwrap_or(u16::MAX).min(right.height / 2);
        let [top, bottom] =
            Layout::vertical([Constraint::Length(height), Constraint::Min(3)]).areas(right);
        frame.render_widget(Paragraph::new(changes).block(pane(&title)), top);
        self.text.draw(frame, bottom, "log", log, true);
    }

    fn draw_steps(&mut self, frame: &mut Frame, area: Rect, news: &News, spinner: &'static str) {
        let width = usize::from(area.width).saturating_sub(4);
        let changed = self.runner.jobs.iter().map(|job| job.changes.len()).sum();
        let mut rows =
            vec![ListItem::new(row(" ".into(), "summary", &count(changed), width).bold())];
        for (i, job) in self.runner.jobs.iter().enumerate() {
            let icon = match job.state {
                State::Running if job.is_cancelling() => spinner.yellow(),
                State::Running => spinner.cyan(),
                state => report::icon(state),
            };
            let detail = match (job.state, &self.runner.waits_for(i)[..]) {
                (State::Waiting, []) => String::new(),
                (State::Waiting, [name]) => format!("after {name}"),
                (State::Waiting, names) => format!("after {} others", names.len()),
                _ => format!("{} {}", count(job.changes.len()), duration(job.elapsed())),
            };
            rows.push(ListItem::new(row(icon, &job.step.name, detail.trim(), width)));
        }
        self.list.select(Some(self.selected));
        let steps = list("steps", rows, news.config.settings.highlight);
        frame.render_stateful_widget(steps, area, &mut self.list);
    }

    fn summary(&self, news: &News, width: usize) -> Vec<Line<'static>> {
        let lines = report::run_lines(&self.runner, news, FAILURE_LINES, Some(width));
        if !lines.is_empty() {
            return lines;
        }
        let is_done = self.runner.is_done();
        vec![if is_done { "everything is up to date" } else { "nothing yet" }.dim().into()]
    }

    fn nothing_logged(&self, i: usize, news: &News) -> Vec<Line<'static>> {
        let job = &self.runner.jobs[i];
        let status = match (job.state, &self.runner.waits_for(i)[..]) {
            (State::Waiting, []) => "about to start".into(),
            (State::Waiting, names) => format!("waiting for {}", names.join(", ")),
            (State::Running, _) => "running, with nothing printed yet".into(),
            (State::Passed, _) => "nothing to update".into(),
            (State::Failed, _) => "failed without printing anything".into(),
            (State::Cancelled, _) => "cancelled before it printed anything".into(),
        };
        let mut lines = vec![status.into()];
        let changes = || news.items.iter().map(|item| &item.change);
        let past = || changes().filter(|change| change.tool == job.step.name);
        if let Some(last) = past().next_back() {
            let changes: Vec<Change> =
                past().filter(|change| change.time == last.time).cloned().collect();
            let when = format!("last changed {}:", day_name(day(last.time)));
            lines.extend([Line::default(), when.dim().into()]);
            lines.extend(report::change_lines(&changes));
        }
        lines
    }
}

fn count(changes: usize) -> String {
    if changes == 0 { String::new() } else { format!("+{changes}") }
}
