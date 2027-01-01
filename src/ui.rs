mod changes;
mod editor;
mod markdown;
mod run;
mod widgets;

use std::io;
use std::mem;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use ratatui::crossterm::event::{self, KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::{DefaultTerminal, Frame};

use crate::news::{Item, News};
use crate::report;
use crate::runner::{Runner, State};
use crate::text::count;
use changes::ChangesView;
use run::RunView;
use widgets::{Hint, pane, spinner};

const TICK: Duration = Duration::from_millis(80);
/// Shorter, since each step waits for a tick to see that the last one ended.
const RUN_TICK: Duration = Duration::from_millis(20);
const FAILURE_LINES: usize = 12;

const UPDATE_HELP: &[Hint] = &[
    ("u", "update everything"),
    ("r", "run the selected step"),
    ("x", "cancel the selected step"),
];
const CHANGES_HELP: &[Hint] = &[
    ("c", "check if the selected change affects your config"),
    ("C", "check every unchecked change in the list"),
    ("enter", "read the release notes"),
    ("m", "show more (older changes), or show less"),
    ("/", "filter by name or tool, including older changes"),
    ("o", "open the release notes in a browser"),
];
const GENERAL_HELP: &[Hint] = &[
    ("j/k", "move through the list, or scroll the text"),
    ("h/l", "switch between the list and the text"),
    ("g/G", "go to the top or bottom"),
    ("^d/^u", "scroll the text by half a page"),
    ("e", "open the text in your editor, to search or copy it"),
    ("tab", "switch between the update and changes views"),
    ("esc", "go back, or clear the filter"),
    ("q", "quit"),
];

#[derive(Clone, Copy, PartialEq)]
enum View {
    Run,
    Changes,
}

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
    Stopping,
    Now,
}

pub struct App {
    news: News,
    changes: ChangesView,
    run: RunView,
    view: View,
    /// The ending of the file to give the editor, and what goes in it.
    to_edit: Option<(&'static str, String)>,
    is_used: bool,
    prompt: Prompt,
    quit: Quit,
}

impl App {
    pub fn new(news: News, mut runner: Runner, filter: String, starter: Option<PathBuf>) -> App {
        runner.refusal = starter.map(|config| {
            let config = config.display();
            format!("read your new config, then reopen lately to run its updates: {config}")
        });
        let view = if runner.is_done() { View::Changes } else { View::Run };
        App {
            news,
            changes: ChangesView::new(filter),
            run: RunView::new(runner),
            view,
            to_edit: None,
            is_used: false,
            prompt: Prompt::None,
            quit: Quit::No,
        }
    }

    pub fn open(mut self) -> Result<bool> {
        ratatui::run(|terminal| self.event_loop(terminal))?;
        self.news.save_read()?;
        let runner = &self.run.runner;
        if runner.has_run() {
            report::print(runner, &self.news, FAILURE_LINES);
        } else {
            report::print_warnings(&self.news);
        }
        Ok(runner.passed())
    }

    fn event_loop(&mut self, terminal: &mut DefaultTerminal) -> io::Result<()> {
        loop {
            self.tick();
            let runner = &self.run.runner;
            let is_over = runner.is_done();
            let is_quiet = runner.has_run() && report::all_quiet(runner);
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
            // After the first key, takes any others already waiting before it draws.
            let mut wait = if is_over { TICK } else { RUN_TICK };
            while event::poll(wait)? {
                wait = Duration::ZERO;
                if let Some(key) = event::read()?.as_key_press_event() {
                    self.press(key);
                }
                if let Some((ending, text)) = self.to_edit.take()
                    && let Err(error) = editor::open(terminal, ending, &text, || self.tick())
                {
                    self.prompt = Prompt::Message(format!("{error:#}"));
                }
            }
        }
    }

    fn tick(&mut self) {
        if self.view == View::Changes {
            self.changes.tick(&mut self.news);
            if self.changes.filter.is_empty() {
                self.news.read();
            }
        }
        self.news.tick();
        self.run.runner.tick(&mut self.news);
    }

    fn has_updates(&self) -> bool {
        !self.run.runner.jobs.is_empty()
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

    fn act_on(&mut self, key: KeyEvent) -> Result<(), String> {
        let is_ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match (key.code, self.view) {
            (KeyCode::Char(_), View::Run) if is_ctrl => return self.run.press(key),
            (KeyCode::Char(_), View::Changes) if is_ctrl => {
                return self.changes.press(key, &mut self.news);
            }
            (KeyCode::Char('?'), _) => self.prompt = Prompt::Help,
            (KeyCode::Char('e'), View::Run) => {
                self.to_edit = Some((".log", self.run.text(&self.news)?));
            }
            (KeyCode::Char('e'), View::Changes) => {
                self.to_edit = Some((".md", self.changes.text(&self.news)?));
            }
            (KeyCode::Char('u'), _) => {
                if self.run.runner.is_done() {
                    self.run.run(None)?;
                } else if self.view == View::Run {
                    return Err("an update is still running".into());
                }
                self.show(View::Run);
            }
            (KeyCode::Tab | KeyCode::BackTab, View::Run) => self.show(View::Changes),
            (KeyCode::Enter, View::Run) => {
                let change = self.run.change_to_open(&self.news);
                self.changes.open(change.ok_or("nothing has changed here")?);
                self.show(View::Changes);
            }
            (_, View::Run) => return self.run.press(key),
            (KeyCode::Tab | KeyCode::BackTab, View::Changes) => self.show(View::Run),
            (KeyCode::Esc, View::Changes) => {
                if !self.changes.step_back() && self.run.runner.has_run() {
                    self.show(View::Run);
                }
            }
            (KeyCode::Char('/'), View::Changes) => self.prompt = Prompt::Filter,
            (_, View::Changes) => return self.changes.press(key, &mut self.news),
        }
        Ok(())
    }

    fn show(&mut self, view: View) {
        if self.has_updates() {
            self.view = view;
        }
    }

    fn ask_to_quit(&mut self, is_asked: bool) {
        if self.run.runner.is_done() || self.quit == Quit::Stopping {
            self.quit = Quit::Now;
        } else if is_asked {
            self.run.runner.cancel_all();
            self.quit = Quit::Stopping;
        } else {
            self.prompt = Prompt::Quit;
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
        frame.render_widget(self.tabs().right_aligned(), header);
        match self.view {
            _ if self.prompt == Prompt::Help => {
                let block = pane("help", true);
                frame.render_widget(Paragraph::new(self.help()).block(block), body);
            }
            View::Run => self.run.draw(frame, body, &self.news),
            View::Changes if self.news.items.is_empty() => self.draw_welcome(frame, body),
            View::Changes => self.changes.draw(frame, body, &self.news),
        }
        frame.render_widget(self.footer(usize::from(footer.width)), footer);
    }

    fn height(&self, width: u16) -> u16 {
        let most = self.news.config.settings.height.unwrap_or(50);
        let lines = match self.view {
            _ if self.prompt == Prompt::Help => self.help().len(),
            View::Run => self.run.height(&self.news, width),
            View::Changes => return most,
        };
        u16::try_from(lines + 4).unwrap_or(u16::MAX).min(most)
    }

    fn header(&self) -> Line<'static> {
        let runner = &self.run.runner;
        if !runner.is_done() {
            return self.run.progress();
        }
        let Some(explained) = self.news.explained() else {
            return self.thinking();
        };
        let mut spans = vec![concat!(" ", env!("CARGO_PKG_NAME"), "  ").bold()];
        if runner.has_run() {
            spans.extend(report::verdict(runner, &self.news).spans);
            spans.push("  ".into());
        }
        if self.view == View::Changes {
            spans.extend(affected(&explained.collect::<Vec<_>>()));
        }
        let doing = match () {
            () if self.news.is_looking() => Some("looking at what is installed"),
            () if self.news.checking().next().is_some() => Some("loading release notes"),
            () => None,
        };
        if let Some(doing) = doing {
            spans.extend([format!("{} ", spinner()).cyan(), doing.dim()]);
        }
        Line::from(spans)
    }

    fn thinking(&self) -> Line<'static> {
        let mut spans = vec![" thinking  ".bold(), spinner().magenta()];
        let (over, asked) = self.news.explain_progress();
        if asked > 1 {
            spans.push(format!(" {over}/{asked}").bold());
        }
        Line::from(spans)
    }

    fn tabs(&self) -> Line<'static> {
        let open = Style::new().bold().reversed();
        let tab = |view, label: Span<'static>| {
            if self.view == view { label.style(open) } else { label }
        };
        let mut spans = Vec::new();
        if self.has_updates() {
            spans.extend([tab(View::Run, " update ".dim()), " ".into()]);
        }
        spans.push(tab(View::Changes, " changes ".dim()));
        let new = self.news.unread().len();
        if new > 0 {
            spans.push(tab(View::Changes, format!("· {new} new ").cyan()));
        }
        Line::from(spans)
    }

    fn help(&self) -> Vec<Line<'static>> {
        let keys = |hints: &[Hint]| {
            let hints = hints.iter().filter(|(key, _)| self.has_updates() || *key != "tab");
            hints.map(|(key, does)| (key.magenta(), *does)).collect()
        };
        let symbols = vec![
            ("!".yellow().bold(), "a likely breaking change, or a step that gave a warning"),
            ("✦".magenta(), "a change that affects your config"),
            ("?".yellow().bold(), "a change that could not be checked against your config"),
        ];
        let mut groups = vec![
            ("changes", keys(CHANGES_HELP)),
            ("general", keys(GENERAL_HELP)),
            ("symbols", symbols),
        ];
        if self.has_updates() {
            groups.insert(0, ("update", keys(UPDATE_HELP)));
        }
        let mut lines = Vec::new();
        for (name, rows) in groups {
            if !lines.is_empty() {
                lines.push(Line::default());
            }
            for (i, (mark, does)) in rows.into_iter().enumerate() {
                let name = if i == 0 { name } else { "" };
                let mark = Span::styled(format!("{:<8}", mark.content), mark.style);
                lines.push(vec![format!("{name:<10}").bold(), mark, does.into()].into());
            }
        }
        lines
    }

    fn draw_welcome(&self, frame: &mut Frame, area: Rect) {
        let mut lines: Vec<Line> = Vec::new();
        if !self.news.is_looking() {
            let (packages, tools) = self.news.following();
            if tools > 0 {
                let (packages, tools) = (count(packages, "package"), count(tools, "tool"));
                let following = format!("following {packages} from {tools}");
                lines.extend([following.dim().into(), Line::default()]);
            }
            lines.extend([
                "nothing has changed yet, but once something does it will be here".dim().into(),
                "with its release notes, however it was updated".dim().into(),
            ]);
        }
        let block = pane("changes", true);
        frame.render_widget(Paragraph::new(lines).block(block), area);
    }

    fn footer(&self, width: usize) -> Line<'static> {
        match &self.prompt {
            Prompt::None => {}
            Prompt::Message(message) => return format!(" {message}").yellow().into(),
            Prompt::Help => return vec![" any key".magenta(), " goes back".dim()].into(),
            Prompt::Filter => {
                return vec![" /".magenta(), format!("{}▏", self.changes.filter).into()].into();
            }
            Prompt::Quit => {
                let mut line = Line::from(" still running ".yellow());
                line.extend(hint("q", "cancel what is left"));
                line.extend(hint("any other key", "carry on"));
                return line;
            }
        }
        if self.quit == Quit::Stopping {
            let running = self.run.runner.jobs.iter().filter(|job| job.state == State::Running);
            let names = running.map(|job| job.tool.name.as_str()).collect::<Vec<_>>().join(", ");
            let mut line = Line::from(format!(" stopping {names} ").yellow());
            line.extend(hint("q", "quit without waiting"));
            return line;
        }
        let mut hints = match self.view {
            View::Run => self.run.hints(&self.news),
            View::Changes => self.changes.hints(&self.news),
        };
        let runner = &self.run.runner;
        if runner.refusal.is_none() && self.has_updates() && runner.is_done() {
            hints.insert(0, ("u", "update all"));
        }
        if self.has_updates() {
            let editor = hints.iter().position(|(key, _)| *key == "e");
            hints.insert(editor.unwrap_or(hints.len()), ("tab", "switch view"));
        }
        fit_hints(hints, width)
    }
}

/// Nothing for a single one, whose answer is already on screen.
fn affected(explained: &[&Item]) -> Vec<Span<'static>> {
    if explained.len() < 2 {
        return Vec::new();
    }
    let failed = explained.iter().filter(|item| item.explanation.has_failed()).count();
    let checked = explained.len() - failed;
    let mut spans = match explained.iter().filter(|item| item.affects_config()).count() {
        _ if checked == 0 => Vec::new(),
        0 => vec![format!("none of {checked} affect your config  ").dim()],
        1 => vec!["✦".magenta(), format!(" 1 of {checked} affects your config  ").into()],
        some => vec!["✦".magenta(), format!(" {some} of {checked} affect your config  ").into()],
    };
    if failed > 0 {
        spans.extend(["?".yellow().bold(), format!(" {failed} could not be checked  ").into()]);
    }
    spans
}

fn hint(key: &str, does: &str) -> [Span<'static>; 2] {
    [format!(" {key}").magenta(), format!(" {does} ").dim()]
}

/// Drops hints from the end where there is no room, so callers put the most useful
/// first.
fn fit_hints(mut hints: Vec<Hint>, width: usize) -> Line<'static> {
    let line = |hints: &[Hint]| {
        let last = [("?", "help"), ("q", "quit")];
        Line::from_iter(hints.iter().chain(&last).flat_map(|(key, does)| hint(key, does)))
    };
    while line(&hints).width() > width && hints.pop().is_some() {}
    line(&hints)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::history::Store;
    use std::path::Path;
    use std::time::Instant;
    use std::{fs, thread};

    /// Opened on the change from jq 1 to 2, with an update to 3 to run.
    fn opened(dir: &Path, starter: Option<PathBuf>) -> App {
        let list = dir.join("list");
        let list = list.display();
        let config = format!("[brew]\nversions = 'cat {list}'\nupdate = 'echo jq 3 > {list}'");
        let config = Box::leak(Box::new(Config::parse(&config).unwrap()));
        let store: &Store = Box::leak(Box::new(Store::open(dir.join("state")).unwrap()));
        for version in ["jq 1", "jq 2"] {
            fs::write(dir.join("list"), version).unwrap();
            News::load(config, store).wait();
        }
        let mut app = App::new(
            News::load(config, store),
            Runner::new(config, store, true),
            String::new(),
            starter,
        );
        until(&mut app, |app| app.has_updates() && !app.news.is_looking());
        app
    }

    fn until(app: &mut App, is_so: impl Fn(&App) -> bool) {
        let started = Instant::now();
        while !is_so(app) {
            assert!(started.elapsed() < Duration::from_secs(10), "waited too long");
            app.tick();
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_key_answers_what_the_footer_asks() {
        let dir = tempfile::tempdir().unwrap();
        let store: &Store = Box::leak(Box::new(Store::open(dir.path().into()).unwrap()));
        let config = Box::leak(Box::default());
        let runner = Runner::new(config, store, true);
        let news = News::load(config, store);
        let mut app = App::new(news, runner, String::new(), None);
        let mut press = |key: KeyCode| {
            app.press(key.into());
            (app.footer(80).to_string(), app.quit == Quit::Now)
        };
        assert_eq!(press(KeyCode::Char('/')), (" /▏".into(), false));
        assert_eq!(press(KeyCode::Char('q')), (" /q▏".into(), false));
        press(KeyCode::Enter);
        assert_eq!(press(KeyCode::Char('?')), (" any key goes back".into(), false));
        assert_ne!(press(KeyCode::Char('/')).0, " /q▏");
        assert!(press(KeyCode::Char('q')).1);
    }

    #[test]
    fn what_an_update_changed_is_unread_until_it_is_on_screen() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = opened(dir.path(), None);
        let unread = |app: &App| {
            app.news.save_read().unwrap();
            News::load(app.news.config, app.news.store).unread().len()
        };
        app.press(KeyCode::Char('u').into());
        until(&mut app, |app| app.run.runner.is_done());
        app.tick();
        assert!(app.view == View::Run && app.news.items.len() == 2);
        assert_eq!(unread(&app), 1);
        app.press(KeyCode::Tab.into());
        app.tick();
        assert_eq!(unread(&app), 0);
    }

    #[test]
    fn only_a_plain_key_updates_and_not_from_a_config_nobody_has_read() {
        let [u, j, r] = ['u', 'j', 'r'].map(KeyCode::Char);
        for key in [u, r] {
            let dir = tempfile::tempdir().unwrap();
            let mut app = opened(dir.path(), None);
            app.press(KeyCode::Tab.into());
            app.press(j.into());
            app.press(KeyEvent::new(key, KeyModifiers::CONTROL));
            assert!(!app.run.runner.has_run(), "ctrl with {key}");
            app.press(key.into());
            assert!(app.run.runner.has_run(), "{key}");
        }

        let dir = tempfile::tempdir().unwrap();
        let mut app = opened(dir.path(), Some("lately/config.toml".into()));
        for key in [u, KeyCode::Tab, j, u, r] {
            app.press(key.into());
        }
        assert!(app.view == View::Run && !app.run.runner.has_run());
        assert!(app.footer(80).to_string().contains("run its updates: lately/config.toml"));
    }

    #[test]
    fn esc_goes_back_one_step_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = opened(dir.path(), None);
        app.press(KeyCode::Esc.into());
        assert!(app.view == View::Changes, "there is no update to go back to");

        app.press(KeyCode::Char('u').into());
        until(&mut app, |app| app.run.runner.is_done());
        let [slash, j] = ['/', 'j'].map(KeyCode::Char);
        for key in [KeyCode::Enter, slash, j, KeyCode::Enter, KeyCode::Enter] {
            app.press(key.into());
        }
        let clears_next = |app: &App| app.footer(200).to_string().contains("esc clear filter");
        assert!(!clears_next(&app), "it is in the text, so esc leaves that first");
        let mut back = || {
            app.press(KeyCode::Esc.into());
            (clears_next(&app), app.changes.filter.clone(), app.view == View::Changes)
        };
        assert_eq!(back(), (true, "j".into(), true));
        assert_eq!(back(), (false, String::new(), true));
        assert_eq!(back(), (false, String::new(), false));
    }
}
