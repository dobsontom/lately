use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::{ListState, Paragraph};

use super::widgets::{Hint, SIDE_BY_SIDE, TextPane, list, pane, row, spinner, split};
use crate::news::News;
use crate::report;
use crate::runner::{Job, Runner, State};
use crate::text::duration;

const LIST_WIDTH: u16 = 32;
/// Only the end of a log is drawn, since it is wrapped again on every frame.
const LOG_LINES: usize = 2000;
const FAILURE_LINES: usize = 8;
const MIN_LINES: usize = 10;

pub struct RunView {
    pub runner: Runner,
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

    pub fn press(&mut self, key: KeyEvent) -> Result<(), String> {
        if self.text.press(key) {
            return Ok(());
        }
        let job = self.selected_job().map(|i| (i, &self.runner.jobs[i]));
        match (key.code, job) {
            (KeyCode::Down | KeyCode::Char('j'), _) => self.select(self.selected + 1),
            (KeyCode::Up | KeyCode::Char('k'), _) => self.select(self.selected.saturating_sub(1)),
            (KeyCode::Char('u'), _) if self.runner.is_done() => return self.run(None),
            (KeyCode::Char('u'), _) => return Err("an update is still running".into()),
            (KeyCode::Char('r'), Some((i, job))) if job.state.is_over() => {
                return self.run(Some(i));
            }
            (KeyCode::Char('r'), Some((_, job))) => {
                return Err(format!("{} has not finished yet", job.tool.name));
            }
            (KeyCode::Char('r'), None) => return Err("select a step to run it".into()),
            (KeyCode::Char('x'), Some((i, job))) if job.can_cancel() => self.runner.cancel(i),
            (KeyCode::Char('x'), Some((_, job))) if job.state == State::Running => {
                return Err(format!("{} is not safe to stop half way", job.tool.name));
            }
            (KeyCode::Char('x'), _) => {
                return Err("select a running or waiting step to cancel it".into());
            }
            _ => {}
        }
        Ok(())
    }

    fn select(&mut self, row: usize) {
        self.selected = row.min(self.runner.jobs.len());
        self.text.reset();
    }

    fn run(&mut self, step: Option<usize>) -> Result<(), String> {
        self.runner.run(step).map_err(|error| format!("{error:#}"))
    }

    pub fn text(&self, news: &News) -> Result<String, String> {
        let lines: Vec<Line> = match self.selected_job() {
            None => report::run_lines(&self.runner, news, usize::MAX, None),
            Some(i) => {
                let job = &self.runner.jobs[i];
                let mut lines = about_changes(job, news);
                if !lines.is_empty() {
                    lines.push(Line::default());
                }
                lines.extend(job.log.all_lines().map(Line::from));
                lines
            }
        };
        if lines.is_empty() {
            return Err("there is nothing here to open".into());
        }
        Ok(lines.iter().map(|line| line.to_string().trim_end().to_owned() + "\n").collect())
    }

    pub fn change_to_open(&self, news: &News) -> Option<usize> {
        let jobs = &self.runner.jobs;
        let jobs = self.selected_job().map_or(&jobs[..], |i| &jobs[i..=i]);
        let changes = jobs.iter().flat_map(|job| job.changes.iter().copied());
        changes.min_by_key(|&i| !news.items[i].is_breaking())
    }

    pub fn progress(&self) -> Line<'static> {
        let asked = || self.runner.jobs.iter().filter(|job| job.state != State::Idle);
        let over = asked().filter(|job| job.state.is_over()).count();
        let failed = asked().filter(|job| job.state == State::Failed).count();
        let mut spans = vec![
            " updating  ".bold(),
            spinner().cyan(),
            format!(" {over}/{}", asked().count()).bold(),
            format!(" · {}", duration(self.runner.elapsed)).dim(),
        ];
        if failed > 0 {
            spans.push(format!("  {failed} failed").red().bold());
        }
        Line::from(spans)
    }

    pub fn hints(&self, news: &News) -> Vec<Hint> {
        let mut hints = Vec::new();
        let job = self.selected_job().map(|i| &self.runner.jobs[i]);
        match job {
            Some(job) if job.can_cancel() => hints.push(("x", "cancel")),
            _ if self.runner.refusal.is_some() => {}
            Some(job) if job.state == State::Idle => hints.push(("r", "run step")),
            Some(job) if job.state.is_over() => hints.push(("r", "run again")),
            _ => {}
        }
        if self.runner.is_done() {
            hints.push(("u", "update all"));
        }
        if self.change_to_open(news).is_some() {
            hints.push(("enter", "read release notes"));
        }
        let has_text = match job {
            Some(job) => {
                let has_log = job.log.all_lines().next().is_some();
                has_log || !job.changes.is_empty() || !job.suspects.is_empty()
            }
            None => !self.runner.jobs.iter().all(report::is_quiet),
        };
        if has_text {
            hints.push(("e", "open in editor"));
        }
        hints.extend(self.text.hints());
        hints
    }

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
        let about = job.tool.about.as_deref().unwrap_or(job.command);
        let mut title = if job.state.is_over() && !job.elapsed.is_zero() {
            format!("{} · {} · {about}", job.tool.name, duration(job.elapsed))
        } else {
            format!("{} · {about}", job.tool.name)
        };
        let mut changes = about_changes(job, news);
        let log = job.log.all_lines().skip(job.log.lines.len().saturating_sub(LOG_LINES));
        let log: Vec<Line> = log.map(report::log_line).collect();
        if log.is_empty() {
            if changes.is_empty() {
                changes.push(self.nothing_logged(i).dim().into());
            }
            return self.text.draw(frame, right, &title, changes, false);
        }
        if !changes.is_empty() {
            let height = u16::try_from(changes.len() + 2).unwrap_or(u16::MAX);
            let height = Constraint::Length(height.min(right.height / 2));
            let [top, bottom] = Layout::vertical([height, Constraint::Min(3)]).areas(right);
            frame.render_widget(Paragraph::new(changes).block(pane(&title, false)), top);
            (right, title) = (bottom, "log".into());
        }
        self.text.draw(frame, right, &title, log, true);
    }

    fn draw_steps(&mut self, frame: &mut Frame, area: Rect, news: &News) {
        let width = usize::from(area.width).saturating_sub(4);
        let mut rows = vec!["summary".bold().into()];
        for (i, job) in self.runner.jobs.iter().enumerate() {
            let icon = match job.state {
                State::Running if job.cancelled.is_some() => spinner().yellow(),
                State::Running => spinner().cyan(),
                _ => report::icon(job, news),
            };
            let detail = match (job.state, &self.runner.waits_for(i)[..]) {
                (State::Idle, _) | (State::Waiting, []) => "".into(),
                (State::Waiting, [name]) => format!("after {name}").dim(),
                (State::Waiting, names) => format!("after {} others", names.len()).dim(),
                (State::Running, _) => duration(job.elapsed).dim(),
                (State::Passed, _) => count(job.changes.len()),
                (State::Failed, _) => "failed".red(),
                (State::Cancelled, _) => "cancelled".yellow(),
            };
            rows.push(row(icon, &job.tool.name, &detail, width));
        }
        self.list.select(Some(self.selected));
        let steps = list("steps", rows, news.config.settings.highlight, !self.text.is_focused);
        frame.render_stateful_widget(steps, area, &mut self.list);
    }

    fn summary(&self, news: &News, width: u16) -> Vec<Line<'static>> {
        let room = usize::from(width).saturating_sub(4);
        let lines = report::run_lines(&self.runner, news, FAILURE_LINES, Some(room));
        if !lines.is_empty() {
            return lines;
        }
        if !self.runner.has_run() {
            let all = ["u".magenta(), " updates everything, ".dim()];
            let one = ["r".magenta(), " only the step you select".dim()];
            return vec![Line::from_iter(all.into_iter().chain(one))];
        }
        let status = match () {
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

fn count(changes: usize) -> Span<'static> {
    match changes {
        0 => "".into(),
        1 => "1 change".cyan(),
        _ => format!("{changes} changes").cyan(),
    }
}

fn about_changes(job: &Job, news: &News) -> Vec<Line<'static>> {
    let mut lines = report::change_lines(&job.changes, news, 0);
    lines.extend(report::suspect_lines(job, news));
    lines
}
