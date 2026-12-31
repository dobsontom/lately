//! The interface.

mod changes;
mod live;
mod run;
mod widgets;

use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::{DefaultTerminal, Frame};

use crate::look::Look;
use crate::news::{NOTES_WAIT, News};
use crate::report;
use crate::runner::{Runner, State};
use changes::ChangesView;
use live::LiveLine;
use run::{Pressed, RunView};
use widgets::{Hint, pane};

const TICK: Duration = Duration::from_millis(80);
const SPINNER: [&str; 8] = ["⣾", "⣽", "⣻", "⢿", "⡿", "⣟", "⣯", "⣷"];
/// How much of a failed step's log is left in the terminal.
const FAILURE_LINES: usize = 12;

const RUN_HELP: &[Hint] = &[
    ("tab", "switch between the update and the changes"),
    ("enter", "read what the selected step brought"),
    ("x", "cancel the selected step"),
    ("r", "run the selected step again"),
    ("R", "run again whatever failed or was cancelled"),
];
const HELP: &[Hint] = &[
    ("j k", "select"),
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

#[derive(PartialEq)]
enum Quit {
    No,
    Asked,
    /// Cancelling what can be, and waiting for the rest.
    Stopping,
    Now,
}

pub struct App {
    news: News,
    changes: ChangesView,
    run: Option<RunView>,
    view: View,
    /// The look at what is installed, until it is over.
    looking: Option<JoinHandle<Look>>,
    look: Look,
    message: String,
    has_read: bool,
    /// Whether a key has been pressed. Until then, an update with nothing to read
    /// closes by itself.
    is_used: bool,
    help: bool,
    quit: Quit,
    frame: usize,
}

impl App {
    fn new(news: News, filter: String, view: View) -> App {
        App {
            news,
            changes: ChangesView::new(filter),
            run: None,
            view,
            looking: None,
            look: Look::default(),
            message: String::new(),
            has_read: view == View::Changes,
            is_used: false,
            help: false,
            quit: Quit::No,
            frame: 0,
        }
    }

    /// Shows the changes. Returns what the look at what is installed could not
    /// do.
    pub fn browse(news: News, filter: String, looking: JoinHandle<Look>) -> Result<Vec<String>> {
        let mut app = App::new(news, filter, View::Changes);
        app.looking = Some(looking);
        app.open()?;
        Ok(app.look.warnings)
    }

    /// Follows an update to its end, on one line if compact. Returns whether
    /// everything passed.
    pub fn update(news: News, runner: Runner) -> Result<bool> {
        let mut app = App::new(news, String::new(), View::Run);
        app.run = Some(RunView::new(runner));
        if !app.news.settings().compact || app.follow()? {
            app.open()?;
        }
        let Some(RunView { runner, .. }) = &app.run else {
            return Ok(true);
        };
        report::print_lines(&report::run_lines(runner, &app.news, FAILURE_LINES, usize::MAX));
        for job in runner.jobs.iter().filter(|job| !job.state.is_over()) {
            println!("{} is still running: {}", job.step.name, job.log.path.display());
        }
        let mut last = report::verdict(runner);
        last.spans.extend(report::next_step(runner));
        report::print_lines(&[last]);
        Ok(runner.passed())
    }

    /// Shows the update as one line until it is over. Returns whether a key asked
    /// for the whole interface first.
    fn follow(&mut self) -> Result<bool> {
        let mut live = LiveLine::start()?;
        let mut done_at = None;
        loop {
            self.tick();
            let Some(RunView { runner, .. }) = &self.run else {
                return Ok(false);
            };
            if runner.is_done() {
                let waited = done_at.get_or_insert_with(Instant::now).elapsed();
                let is_awaiting = waited < NOTES_WAIT && self.news.is_awaiting(runner.changes());
                if !is_awaiting || self.quit == Quit::Stopping {
                    return Ok(false);
                }
            }
            let is_stopping = self.quit == Quit::Stopping;
            live.draw(live::progress(runner, self.spinner(), is_stopping))?;
            for key in keys_within(TICK)? {
                if !is_ctrl_c(key) {
                    self.is_used = true;
                    return Ok(true);
                }
                if self.quit == Quit::Stopping {
                    return Ok(false);
                }
                self.quit = Quit::Stopping;
                if let Some(run) = &mut self.run {
                    run.runner.cancel_all();
                }
            }
        }
    }

    fn open(&mut self) -> Result<()> {
        ratatui::run(|terminal| self.event_loop(terminal))?;
        if self.has_read { self.news.mark_read() } else { Ok(()) }
    }

    fn event_loop(&mut self, terminal: &mut DefaultTerminal) -> std::io::Result<()> {
        loop {
            self.tick();
            let is_over = self.run.as_ref().is_none_or(|run| run.runner.is_done());
            let is_quiet = self.run.as_ref().is_some_and(|run| report::all_quiet(&run.runner));
            if self.quit == Quit::Now
                || (self.quit == Quit::Stopping && is_over)
                || (is_quiet && !self.is_used)
            {
                return Ok(());
            }
            terminal.draw(|frame| self.draw(frame))?;
            for key in keys_within(TICK)? {
                self.press(key);
            }
        }
    }

    fn tick(&mut self) {
        self.frame += 1;
        if let Some(looking) = self.looking.take_if(|looking| looking.is_finished()) {
            self.look = looking.join().expect("no panic");
            self.news.reload();
        }
        if self.run.as_mut().is_some_and(|run| !run.runner.tick().is_empty()) {
            self.news.reload();
        }
        let open = match self.view {
            View::Changes => self.changes.tick(&self.news),
            View::Run => None,
        };
        self.news.tick(open);
    }

    fn spinner(&self) -> &'static str {
        SPINNER[self.frame % SPINNER.len()]
    }

    // === Keys ===

    fn press(&mut self, key: KeyEvent) {
        self.is_used = true;
        self.message.clear();
        if self.changes.is_typing && !is_ctrl_c(key) {
            self.changes.press(key, &mut self.news);
            return;
        }
        if is_ctrl_c(key) || key.code == KeyCode::Char('q') {
            return self.ask_to_quit();
        }
        if self.quit == Quit::Asked {
            self.quit = Quit::No;
            return;
        }
        if self.help {
            self.help = false;
            return;
        }
        match (key.code, self.view) {
            (KeyCode::Char('?'), _) => self.help = true,
            (KeyCode::Tab | KeyCode::BackTab, View::Run) => self.show(View::Changes),
            (KeyCode::Tab | KeyCode::BackTab, View::Changes) => self.show(View::Run),
            (KeyCode::Esc, View::Changes) if self.changes.filter.is_empty() => {
                self.show(View::Run);
            }
            (KeyCode::Esc, View::Changes) => self.changes.clear_filter(),
            (_, View::Changes) => {
                self.message = self.changes.press(key, &mut self.news).unwrap_or_default();
            }
            (_, View::Run) => {
                let Some(run) = &mut self.run else { return };
                match run.press(key, &self.news) {
                    Pressed::Nothing => {}
                    Pressed::Say(message) => self.message = message,
                    Pressed::Open(change) => {
                        self.changes.clear_filter();
                        self.changes.select(change);
                        self.show(View::Changes);
                    }
                }
            }
        }
    }

    fn show(&mut self, view: View) {
        if self.run.is_some() {
            self.view = view;
            self.has_read |= view == View::Changes;
        }
    }

    fn ask_to_quit(&mut self) {
        let runner = self.run.as_mut().map(|run| &mut run.runner);
        let Some(runner) = runner.filter(|runner| !runner.is_done()) else {
            self.quit = Quit::Now;
            return;
        };
        self.quit = match self.quit {
            Quit::No => Quit::Asked,
            Quit::Asked => {
                runner.cancel_all();
                Quit::Stopping
            }
            Quit::Stopping | Quit::Now => Quit::Now,
        };
    }

    // === Drawing ===

    fn draw(&mut self, frame: &mut Frame) {
        let width = self.news.settings().width;
        let area = Rect::new(0, 0, width, self.height()).intersection(frame.area());
        let [header, body, footer] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(3), Constraint::Length(1)])
                .areas(area);
        let spinner = self.spinner();
        frame.render_widget(self.header(spinner), header);
        if self.run.is_some() {
            frame.render_widget(self.tabs().right_aligned(), header);
        }
        match (&mut self.run, self.view) {
            _ if self.help => self.draw_help(frame, body),
            (Some(run), View::Run) => run.draw(frame, body, &self.news, spinner),
            _ if self.news.changes.is_empty() => self.draw_welcome(frame, body),
            _ => self.changes.draw(frame, body, &self.news, spinner),
        }
        frame.render_widget(self.footer(usize::from(footer.width)), footer);
    }

    fn height(&self) -> u16 {
        let most = self.news.settings().height;
        let lines = match (&self.run, self.view) {
            _ if self.help => RUN_HELP.len() + HELP.len(),
            (Some(run), View::Run) => run.height(&self.news),
            _ => return most,
        };
        u16::try_from(lines + 4).unwrap_or(u16::MAX).min(most)
    }

    fn header(&self, spinner: &'static str) -> Line<'static> {
        let mut spans = vec![concat!(" ", env!("CARGO_PKG_NAME"), "  ").bold()];
        let doing = match &self.run {
            Some(run) if !run.runner.is_done() => {
                spans.extend(live::progress(&run.runner, spinner, false).spans.into_iter().take(3));
                return Line::from(spans);
            }
            _ if self.looking.is_some() => Some("looking at what is installed"),
            _ if self.news.is_checking() => Some("reading release notes"),
            _ => None,
        };
        if let Some(run) = &self.run {
            spans.extend(report::verdict(&run.runner).spans);
            spans.push("  ".into());
        }
        if let Some(doing) = doing {
            spans.extend([format!("{spinner} ").cyan(), doing.dim()]);
        } else if self.run.is_none() && self.news.unread() > 0 {
            spans.push(format!("{} unread", self.news.unread()).dim());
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
        if self.looking.is_none() {
            let Look { packages, tools, .. } = self.look;
            if tools > 0 {
                lines.push(format!("Following {packages} packages from {tools} tools.").into());
                lines.push(Line::default());
            }
            lines.push("Nothing has changed yet. Once something does, it will be here with".into());
            lines.push("its release notes, however it was updated.".into());
        }
        frame.render_widget(Paragraph::new(lines).block(pane("changes")), area);
    }

    fn draw_help(&self, frame: &mut Frame, area: Rect) {
        let run = if self.run.is_some() { RUN_HELP } else { &[] };
        let lines: Vec<Line> = run
            .iter()
            .chain(HELP)
            .map(|(key, does)| Line::from(vec![format!("{key:<8}").cyan(), (*does).into()]))
            .collect();
        frame.render_widget(Paragraph::new(lines).block(pane("keys")), area);
    }

    fn footer(&self, width: usize) -> Line<'static> {
        match self.quit {
            Quit::Asked => {
                return " still running: q again cancels what is left, any other key carries on"
                    .yellow()
                    .into();
            }
            Quit::Stopping => {
                let jobs = self.run.iter().flat_map(|run| &run.runner.jobs);
                let running = jobs.filter(|job| job.state == State::Running);
                let names = running.map(|job| job.step.name.as_str()).collect::<Vec<_>>();
                let names = names.join(", ");
                return format!(" stopping {names}: q again leaves it running").yellow().into();
            }
            Quit::No | Quit::Now => {}
        }
        if self.changes.is_typing {
            return format!(" /{}▏", self.changes.filter).into();
        }
        if !self.message.is_empty() {
            return format!(" {}", self.message).yellow().into();
        }
        if self.help {
            return " any key goes back".dim().into();
        }
        let mut hints = match (&self.run, self.view) {
            (Some(run), View::Run) => run.hints(&self.news),
            _ => self.changes.hints(&self.news),
        };
        if self.run.is_some() {
            let other = if self.view == View::Run { "all changes" } else { "back to the update" };
            hints.push(("tab", other));
        }
        fit_hints(hints, width)
    }
}

/// Every key pressed by the end of the wait, which the first one cuts short.
fn keys_within(wait: Duration) -> std::io::Result<Vec<KeyEvent>> {
    let mut keys = Vec::new();
    let mut wait = wait;
    while event::poll(wait)? {
        wait = Duration::ZERO;
        if let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            keys.push(key);
        }
    }
    Ok(keys)
}

fn is_ctrl_c(key: KeyEvent) -> bool {
    key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL)
}

/// As many of the keys as there is room for, with the last two always there.
fn fit_hints(mut hints: Vec<Hint>, width: usize) -> Line<'static> {
    let line = |hints: &[Hint]| {
        let last = [("?", "all keys"), ("q", "quit")];
        let spans = hints.iter().chain(&last).flat_map(|(key, does)| {
            [Span::from(format!(" {key}")).cyan(), format!(" {does} ").dim()]
        });
        Line::from_iter(spans)
    };
    while line(&hints).width() > width && hints.pop().is_some() {}
    line(&hints)
}
