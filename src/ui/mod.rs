//! The interface.

mod changes;
mod markdown;
mod run;
mod widgets;

use std::mem;
use std::time::Duration;

use anyhow::Result;
use ratatui::crossterm::event::{self, KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::{DefaultTerminal, Frame};

use crate::news::News;
use crate::report;
use crate::runner::{Runner, State};
use changes::ChangesView;
use run::RunView;
use widgets::{Hint, pane, spinner};

const TICK: Duration = Duration::from_millis(80);
/// Shorter, since each step waits for a tick to see that the last one ended.
const RUN_TICK: Duration = Duration::from_millis(20);
/// How much of a failed step's log is left in the terminal.
const FAILURE_LINES: usize = 12;

const RUN_HELP: &[Hint] = &[
    ("tab", "switch between the update and the changes"),
    ("enter", "read what the selected step brought"),
    ("x", "cancel the selected step"),
    ("r", "run the selected step, or all of them from the summary"),
    ("R", "run again whatever failed or was cancelled"),
];
const HELP: &[Hint] = &[
    ("j k", "select, or scroll the text once inside it"),
    ("l h", "move into the text beside the list, and back"),
    ("^d ^u", "scroll by half a page"),
    ("g G", "scroll to the top or the end"),
    ("o", "open the release notes in a browser"),
    ("e", "ask what in them affects your config"),
    ("/", "filter the changes by name or tool"),
    ("esc", "go back, or clear the filter"),
    ("q", "quit"),
];

#[derive(Clone, Copy, PartialEq)]
enum View {
    Run,
    Changes,
}

/// What the footer says in place of the keys, and so what the next key answers.
#[derive(Default, PartialEq)]
enum Prompt {
    #[default]
    None,
    Message(String),
    Help,
    Filter,
    Quit,
}

#[derive(PartialEq)]
enum Quit {
    No,
    /// Cancelling what can be, and waiting for the rest.
    Stopping,
    Now,
}

pub struct App {
    news: News,
    changes: ChangesView,
    run: Option<RunView>,
    view: View,
    has_read: bool,
    /// Whether a key has been pressed. Until then, an update with nothing to read
    /// closes by itself.
    is_used: bool,
    prompt: Prompt,
    quit: Quit,
}

impl App {
    /// Shows the changes, or an update that is under way.
    pub fn new(news: News, runner: Runner, filter: String) -> App {
        App {
            news,
            view: if runner.is_done() { View::Changes } else { View::Run },
            has_read: false,
            changes: ChangesView::new(filter),
            run: (!runner.jobs.is_empty()).then(|| RunView::new(runner)),
            is_used: false,
            prompt: Prompt::None,
            quit: Quit::No,
        }
    }

    /// Returns whether everything it ran passed.
    pub fn open(mut self) -> Result<bool> {
        ratatui::run(|terminal| self.event_loop(terminal))?;
        if self.has_read {
            self.news.mark_read()?;
        }
        let Some(runner) = self.update() else {
            report::print_warnings(&self.news);
            return Ok(true);
        };
        report::print(runner, &self.news, FAILURE_LINES);
        Ok(runner.passed())
    }

    /// Once any of it has been run.
    fn update(&self) -> Option<&Runner> {
        self.run.as_ref().map(|run| &run.runner).filter(|runner| runner.has_run())
    }

    fn event_loop(&mut self, terminal: &mut DefaultTerminal) -> std::io::Result<()> {
        loop {
            self.tick();
            let is_over = self.run.as_ref().is_none_or(|run| run.runner.is_done());
            let is_quiet = self.run.as_ref().is_some_and(|run| report::all_quiet(&run.runner));
            if is_over && self.prompt == Prompt::Quit {
                self.prompt = Prompt::None;
            }
            if self.quit == Quit::Now
                || (self.quit == Quit::Stopping && is_over)
                || (is_quiet && !self.is_used)
            {
                return Ok(());
            }
            terminal.draw(|frame| self.draw(frame))?;
            // Every key pressed by the end of the wait, which the first cuts short.
            let mut wait = if is_over { TICK } else { RUN_TICK };
            while event::poll(wait)? {
                wait = Duration::ZERO;
                if let Some(key) = event::read()?.as_key_press_event() {
                    self.press(key);
                }
            }
        }
    }

    fn tick(&mut self) {
        if self.view == View::Changes {
            self.changes.tick(&mut self.news);
            self.has_read |= self.changes.filter.is_empty();
        }
        self.news.tick();
        if let Some(run) = &mut self.run {
            run.runner.tick(&mut self.news);
        }
    }

    // === Keys ===

    fn press(&mut self, key: KeyEvent) {
        self.is_used = true;
        let is_ctrl_c =
            key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL);
        let prompt = mem::take(&mut self.prompt);
        let is_typing = prompt == Prompt::Filter;
        match prompt {
            _ if is_ctrl_c || (key.code == KeyCode::Char('q') && !is_typing) => {
                self.ask_to_quit(prompt == Prompt::Quit);
            }
            Prompt::Filter if self.changes.type_in(key) => self.prompt = Prompt::Filter,
            Prompt::Filter | Prompt::Help | Prompt::Quit => {}
            Prompt::None | Prompt::Message(_) => {
                if let Err(message) = self.act_on(key) {
                    self.prompt = Prompt::Message(message);
                }
            }
        }
    }

    /// An error is for the user to read.
    fn act_on(&mut self, key: KeyEvent) -> Result<(), String> {
        match (key.code, self.run.as_mut().filter(|_| self.view == View::Run)) {
            (KeyCode::Char('?'), _) => self.prompt = Prompt::Help,
            (KeyCode::Tab | KeyCode::BackTab, Some(_)) => self.show(View::Changes),
            (KeyCode::Enter, Some(run)) => {
                let change = run.change_to_open(&self.news).ok_or("nothing has changed here")?;
                self.changes.filter.clear();
                self.changes.selected = Some(change);
                self.show(View::Changes);
            }
            (KeyCode::Char('r' | 'R'), Some(_)) if self.quit == Quit::Stopping => {
                return Err("stopping, so nothing more is started".into());
            }
            (_, Some(run)) => return run.press(key),
            (KeyCode::Tab | KeyCode::BackTab, None) => self.show(View::Run),
            (KeyCode::Esc, None) if self.changes.filter.is_empty() => self.show(View::Run),
            (KeyCode::Esc, None) => self.changes.filter.clear(),
            (KeyCode::Char('/'), None) => self.prompt = Prompt::Filter,
            (_, None) => return self.changes.press(key, &mut self.news),
        }
        Ok(())
    }

    fn show(&mut self, view: View) {
        if self.run.is_some() {
            self.view = view;
        }
    }

    fn ask_to_quit(&mut self, is_asked: bool) {
        let runner = self.run.as_mut().map(|run| &mut run.runner);
        match runner.filter(|runner| !runner.is_done()) {
            Some(runner) if is_asked => {
                runner.cancel_all();
                self.quit = Quit::Stopping;
            }
            Some(_) if self.quit == Quit::No => self.prompt = Prompt::Quit,
            _ => self.quit = Quit::Now,
        }
    }

    // === Drawing ===

    fn draw(&mut self, frame: &mut Frame) {
        let width = self.news.config.settings.width.unwrap_or(160).min(frame.area().width);
        let area = Rect::new(0, 0, width, self.height(width)).intersection(frame.area());
        let [header, body, footer] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(3), Constraint::Length(1)])
                .areas(area);
        frame.render_widget(self.header(), header);
        if self.run.is_some() {
            frame.render_widget(self.tabs().right_aligned(), header);
        }
        match (&mut self.run, self.view) {
            _ if self.prompt == Prompt::Help => self.draw_help(frame, body),
            (Some(run), View::Run) => run.draw(frame, body, &self.news),
            _ if self.news.items.is_empty() => self.draw_welcome(frame, body),
            _ => self.changes.draw(frame, body, &self.news),
        }
        frame.render_widget(self.footer(usize::from(footer.width)), footer);
    }

    fn height(&self, width: u16) -> u16 {
        let most = self.news.config.settings.height.unwrap_or(50);
        let lines = match (&self.run, self.view) {
            _ if self.prompt == Prompt::Help => self.keys().count(),
            (Some(run), View::Run) => run.height(&self.news, width),
            _ => return most,
        };
        u16::try_from(lines + 4).unwrap_or(u16::MAX).min(most)
    }

    fn header(&self) -> Line<'static> {
        let mut spans = vec![concat!(" ", env!("CARGO_PKG_NAME"), "  ").bold()];
        let doing = match &self.run {
            Some(run) if !run.runner.is_done() => {
                spans.extend(run.progress());
                return Line::from(spans);
            }
            _ if self.news.is_looking() => Some("looking at what is installed"),
            _ if self.news.checking().next().is_some() => Some("reading release notes"),
            _ => None,
        };
        let update = self.update();
        if let Some(runner) = update {
            spans.extend(report::verdict(runner, &self.news).spans);
            spans.push("  ".into());
        }
        if let Some(doing) = doing {
            spans.extend([format!("{} ", spinner()).cyan(), doing.dim()]);
        } else if update.is_none() && !self.news.unread().is_empty() {
            spans.push(format!("{} unread", self.news.unread().len()).dim());
        }
        Line::from(spans)
    }

    fn tabs(&self) -> Line<'static> {
        let tab = |view, label: &'static str| {
            let label = format!(" {label} ");
            if self.view == view { label.bold().reversed() } else { label.dim() }
        };
        Line::from(vec![tab(View::Run, "Update"), " ".into(), tab(View::Changes, "Changes")])
    }

    fn draw_welcome(&self, frame: &mut Frame, area: Rect) {
        let mut lines: Vec<Line> = Vec::new();
        if !self.news.is_looking() {
            let (packages, tools) = self.news.following();
            if tools > 0 {
                lines.push(format!("Following {packages} packages from {tools} tools.").into());
                lines.push(Line::default());
            }
            lines.push("Nothing has changed yet. Once something does, it will be here with".into());
            lines.push("its release notes, however it was updated.".into());
        }
        frame.render_widget(Paragraph::new(lines).block(pane("changes")), area);
    }

    fn keys(&self) -> impl Iterator<Item = &'static Hint> {
        let run = if self.run.is_some() { RUN_HELP } else { &[] };
        run.iter().chain(HELP)
    }

    fn draw_help(&self, frame: &mut Frame, area: Rect) {
        let lines: Vec<Line> = self
            .keys()
            .map(|(key, does)| Line::from(vec![format!("{key:<8}").cyan(), (*does).into()]))
            .collect();
        frame.render_widget(Paragraph::new(lines).block(pane("keys")), area);
    }

    fn footer(&self, width: usize) -> Line<'static> {
        match &self.prompt {
            Prompt::None => {}
            Prompt::Message(message) => return format!(" {message}").yellow().into(),
            Prompt::Help => return " any key goes back".dim().into(),
            Prompt::Filter => return format!(" /{}▏", self.changes.filter).into(),
            Prompt::Quit => {
                return " still running: q again cancels what is left, any other key carries on"
                    .yellow()
                    .into();
            }
        }
        if self.quit == Quit::Stopping {
            let jobs = self.run.iter().flat_map(|run| &run.runner.jobs);
            let running = jobs.filter(|job| job.state == State::Running);
            let names = running.map(|job| job.tool.name.as_str()).collect::<Vec<_>>().join(", ");
            return format!(" stopping {names}: q again leaves it running").yellow().into();
        }
        let mut hints = match (&self.run, self.view) {
            (Some(run), View::Run) => run.hints(&self.news),
            _ => self.changes.hints(&self.news),
        };
        if self.run.is_some() {
            let other = match self.view {
                View::Run => "all changes",
                View::Changes if self.update().is_some() => "back to the update",
                View::Changes => "update",
            };
            hints.push(("tab", other));
        }
        fit_hints(hints, width)
    }
}

/// As many of the keys as there is room for, with the last two always there.
fn fit_hints(mut hints: Vec<Hint>, width: usize) -> Line<'static> {
    let line = |hints: &[Hint]| {
        let last = [("?", "all keys"), ("q", "quit")];
        let spans = hints
            .iter()
            .chain(&last)
            .flat_map(|(key, does)| [format!(" {key}").cyan(), format!(" {does} ").dim()]);
        Line::from_iter(spans)
    };
    while line(&hints).width() > width && hints.pop().is_some() {}
    line(&hints)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::Store;

    #[test]
    fn a_key_answers_what_the_footer_asks() {
        let dir = tempfile::tempdir().unwrap();
        let store: &Store = Box::leak(Box::new(Store::open(dir.path().into()).unwrap()));
        let config = Box::leak(Box::default());
        let runner = Runner::new(config, store, true);
        let news = News::load(config, store);
        let mut app = App::new(news, runner, String::new());
        let mut press = |key: KeyCode| {
            app.press(KeyEvent::new(key, KeyModifiers::NONE));
            (app.footer(80).to_string(), app.quit == Quit::Now)
        };
        assert_eq!(press(KeyCode::Char('/')), (" /▏".into(), false));
        assert_eq!(press(KeyCode::Char('q')), (" /q▏".into(), false));
        press(KeyCode::Enter);
        assert_eq!(press(KeyCode::Char('?')), (" any key goes back".into(), false));
        assert_ne!(press(KeyCode::Char('/')).0, " /q▏");
        assert!(press(KeyCode::Char('q')).1);
    }
}
