//! The interface.

mod changes;
mod widgets;

use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::{DefaultTerminal, Frame};

use crate::look::Look;
use crate::news::News;
use changes::ChangesView;
use widgets::{Hint, pane};

const MAX_WIDTH: u16 = 130;
const MAX_HEIGHT: u16 = 32;
const TICK: Duration = Duration::from_millis(80);
const SPINNER: [&str; 8] = ["⣾", "⣽", "⣻", "⢿", "⡿", "⣟", "⣯", "⣷"];
const HELP: &[Hint] = &[
    ("j k", "select a change"),
    ("^d ^u", "scroll its notes by half a page"),
    ("g G", "scroll to the top or the end"),
    ("o", "open the notes in a browser"),
    ("/", "filter by name or tool"),
    ("esc", "go back, or clear the filter"),
    ("q", "quit"),
];

pub struct App {
    news: News,
    changes: ChangesView,
    /// The look at what is installed, until it is over.
    looking: Option<JoinHandle<Look>>,
    look: Look,
    message: String,
    help: bool,
    quit: bool,
    frame: usize,
}

impl App {
    pub fn new(news: News, filter: String, looking: JoinHandle<Look>) -> App {
        App {
            news,
            changes: ChangesView::new(filter),
            looking: Some(looking),
            look: Look::default(),
            message: String::new(),
            help: false,
            quit: false,
            frame: 0,
        }
    }

    /// Returns what the look at what is installed could not do.
    pub fn run(mut self) -> Result<Vec<String>> {
        ratatui::run(|terminal| self.event_loop(terminal))?;
        self.news.mark_read()?;
        Ok(self.look.warnings)
    }

    fn event_loop(&mut self, terminal: &mut DefaultTerminal) -> std::io::Result<()> {
        while !self.quit {
            self.tick();
            terminal.draw(|frame| self.draw(frame))?;
            if event::poll(TICK)? {
                while event::poll(Duration::ZERO)? {
                    if let Event::Key(key) = event::read()?
                        && key.kind == KeyEventKind::Press
                    {
                        self.press(key);
                    }
                }
            }
        }
        Ok(())
    }

    fn tick(&mut self) {
        self.frame += 1;
        if let Some(looking) = self.looking.take_if(|looking| looking.is_finished()) {
            self.look = looking.join().expect("no panic");
            self.news.reload();
        }
        let open = self.changes.tick(&self.news);
        self.news.tick(open);
    }

    fn press(&mut self, key: KeyEvent) {
        self.message.clear();
        let ctrl_c =
            key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl_c || (key.code == KeyCode::Char('q') && !self.changes.is_typing) {
            self.quit = true;
        } else if self.help {
            self.help = false;
        } else if self.changes.is_typing {
            self.changes.press(key, &self.news);
        } else {
            match key.code {
                KeyCode::Char('?') => self.help = true,
                KeyCode::Esc => self.changes.clear_filter(),
                _ => self.message = self.changes.press(key, &self.news).unwrap_or_default(),
            }
        }
    }

    // === Drawing ===

    fn draw(&mut self, frame: &mut Frame) {
        let area = Rect::new(0, 0, MAX_WIDTH, MAX_HEIGHT).intersection(frame.area());
        let [header, body, footer] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(3), Constraint::Length(1)])
                .areas(area);
        let spinner = SPINNER[self.frame % SPINNER.len()];
        frame.render_widget(self.header(spinner), header);
        if self.help {
            draw_help(frame, body);
        } else if self.news.changes.is_empty() {
            self.draw_welcome(frame, body);
        } else {
            self.changes.draw(frame, body, &self.news, spinner);
        }
        frame.render_widget(self.footer(usize::from(footer.width)), footer);
    }

    fn header(&self, spinner: &'static str) -> Line<'static> {
        let mut spans = vec![concat!(" ", env!("CARGO_PKG_NAME")).bold()];
        let doing = if self.looking.is_some() {
            Some("looking at what is installed")
        } else if self.news.is_checking() {
            Some("reading release notes")
        } else {
            None
        };
        if let Some(doing) = doing {
            spans.extend([format!("  {spinner} ").cyan(), doing.dim()]);
        } else if self.news.unread() > 0 {
            spans.push(format!("  {} unread", self.news.unread()).dim());
        }
        Line::from(spans)
    }

    fn draw_welcome(&self, frame: &mut Frame, area: Rect) {
        let mut lines: Vec<Line> = Vec::new();
        if self.looking.is_none() {
            let Look { packages, tools, .. } = self.look;
            lines.push(format!("Following {packages} packages from {tools} tools.").into());
            lines.push(Line::default());
            lines.push("Nothing has changed yet. Once something does, it will be here with".into());
            lines.push("its release notes, however it was updated.".into());
        }
        frame.render_widget(Paragraph::new(lines).block(pane("changes")), area);
    }

    fn footer(&self, width: usize) -> Line<'static> {
        if self.changes.is_typing {
            return format!(" /{}▏", self.changes.filter).into();
        }
        if !self.message.is_empty() {
            return format!(" {}", self.message).yellow().into();
        }
        if self.help {
            return " any key goes back".dim().into();
        }
        fit_hints(self.changes.hints(&self.news), width)
    }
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

fn draw_help(frame: &mut Frame, area: Rect) {
    let lines: Vec<Line> = HELP
        .iter()
        .map(|(key, does)| Line::from(vec![format!("{key:<8}").cyan(), (*does).into()]))
        .collect();
    frame.render_widget(Paragraph::new(lines).block(pane("keys")), area);
}
