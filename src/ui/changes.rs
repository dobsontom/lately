//! The changes, newest first, beside what the selected one brought.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use jiff::{SignedDuration, Timestamp};
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::ListState;

use super::markdown;
use super::widgets::{Hint, TextPane, list, row, spinner, split};
use crate::history::{Change, short};
use crate::news::{Item, News};
use crate::text;

const LIST_WIDTH: u16 = 44;
/// How long a selection rests before its notes are fetched, so moving down the
/// list does not fetch everything on the way.
const REST: Duration = Duration::from_millis(200);

const RECENT: SignedDuration = SignedDuration::from_mins(15);

#[derive(Default)]
pub struct ChangesView {
    /// The change's place in the news, which holds while newer ones arrive. None
    /// for the newest.
    pub selected: Option<usize>,
    /// The change last shown.
    open: Option<usize>,
    /// When a key last changed the selection.
    moved: Option<Instant>,
    list: ListState,
    notes: TextPane,
    /// The last notes shown, by their change and width, since laying out long ones
    /// takes a few milliseconds.
    laid_out: Option<(usize, usize, Vec<Line<'static>>)>,
    pub filter: String,
}

impl ChangesView {
    pub fn new(filter: String) -> ChangesView {
        ChangesView { filter, ..ChangesView::default() }
    }

    /// Newest first.
    fn shown(&self, news: &News) -> Vec<usize> {
        let filter = self.filter.to_lowercase();
        let matches = |change: &Change| {
            change.name.to_lowercase().contains(&filter) || change.tool.to_lowercase() == filter
        };
        (0..news.items.len()).rev().filter(|&i| matches(&news.items[i].change)).collect()
    }

    fn selected(&self, news: &News) -> Option<usize> {
        let shown = self.shown(news);
        self.selected.filter(|i| shown.contains(i)).or(shown.first().copied())
    }

    pub fn tick(&mut self, news: &mut News) {
        let selected = self.selected(news);
        if self.open != selected {
            self.open = selected;
            self.notes.reset();
        }
        if let Some(i) = selected
            && (news.has_kept(i) || self.moved.is_none_or(|moved| moved.elapsed() >= REST))
        {
            news.fetch(i);
        }
    }

    /// An error is for the user to read.
    pub fn press(&mut self, key: KeyEvent, news: &mut News) -> Result<(), String> {
        if self.notes.press(key) {
            return Ok(());
        }
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => self.select_by(1, news),
            KeyCode::Up | KeyCode::Char('k') => self.select_by(-1, news),
            KeyCode::Char('o') => return self.open_in_browser(news),
            KeyCode::Char('e') => return self.explain(news),
            _ => {}
        }
        Ok(())
    }

    /// Returns whether there is more to type.
    pub fn type_in(&mut self, key: KeyEvent) -> bool {
        self.moved = Some(Instant::now());
        match key.code {
            KeyCode::Enter => return false,
            KeyCode::Esc => {
                self.filter.clear();
                return false;
            }
            KeyCode::Backspace => {
                self.filter.pop();
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.filter.push(c);
            }
            _ => {}
        }
        true
    }

    fn select_by(&mut self, by: isize, news: &News) {
        self.moved = Some(Instant::now());
        let (shown, selected) = (self.shown(news), self.selected(news));
        let at = shown.iter().position(|&i| Some(i) == selected).unwrap_or(0);
        self.selected = shown.get(at.saturating_add_signed(by)).copied().or(selected);
    }

    fn explain(&mut self, news: &mut News) -> Result<(), String> {
        if news.config.settings.explain.is_none() {
            return Err("set `explain` in the config to ask what affects yours".into());
        }
        let has_notes = |i: &usize| !matches!(news.items[*i].notes.get(), Some(Err(_)));
        let selected = self.selected(news).filter(has_notes);
        let i = selected.ok_or("there are no release notes to explain")?;
        if !news.items[i].explanation.is_waiting() {
            news.explain(i);
        }
        self.notes.reset();
        Ok(())
    }

    fn open_in_browser(&self, news: &News) -> Result<(), String> {
        let selected = self.selected(news).map(|i| &news.items[i]);
        let Some(Ok(notes)) = selected.and_then(|item| item.notes.get()) else {
            return Err("there are no release notes to open".into());
        };
        let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        Command::new(opener)
            .arg(&notes.url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(drop)
            .map_err(|error| format!("could not run {opener}: {error}"))
    }

    /// The keys worth offering now, the most useful first.
    pub fn hints(&self, news: &News) -> Vec<Hint> {
        let mut hints = Vec::new();
        if news.items.is_empty() {
            return hints;
        }
        let selected = self.selected(news).map(|i| &news.items[i]);
        if let Some(item) = selected
            && matches!(item.notes.get(), Some(Ok(_)))
        {
            let is_asked = item.explanation.is_waiting() || item.explanation.get().is_some();
            if news.config.settings.explain.is_some() && !is_asked {
                hints.push(("e", "ask what affects my config"));
            }
            hints.push(("o", "open in browser"));
        }
        if !self.filter.is_empty() {
            hints.push(("esc", "show all"));
        }
        hints.extend(self.notes.hints());
        hints.push(("/", "filter"));
        hints
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, news: &News) {
        let [left, right] = split(area, LIST_WIDTH);
        self.draw_list(frame, left, news);

        let Some(i) = self.selected(news) else {
            let nothing = "nothing here has changed since it was first looked at".dim();
            return self.notes.draw(frame, right, "notes", vec![nothing.into()], false);
        };
        let item = &news.items[i];
        let width = usize::from(right.width).saturating_sub(4);
        let mut lines = explanation_lines(item, width);
        lines.extend(match item.notes.get() {
            Some(Ok(notes)) => {
                let kept = self.laid_out.take_if(|(of, at, _)| (*of, *at) == (i, width));
                let laid_out =
                    kept.unwrap_or_else(|| (i, width, markdown::lines(&notes.text, width)));
                self.laid_out.insert(laid_out).2.clone()
            }
            Some(Err(error)) => error.lines().map(|line| line.to_string().dim().into()).collect(),
            None => vec!["fetching…".dim().into()],
        });
        let change = &item.change;
        let title = format!("{} {} · {}", change.name, change.versions(), change.tool);
        self.notes.draw(frame, right, &title, lines, false);
    }

    fn draw_list(&mut self, frame: &mut Frame, area: Rect, news: &News) {
        let selected = self.selected(news);
        let width = usize::from(area.width).saturating_sub(4);
        let mut rows = Vec::new();
        let now = Timestamp::now();
        let mut section = String::new();
        for i in self.shown(news) {
            let item = &news.items[i];
            let change = &item.change;
            let its_section = if now.duration_since(change.time) < RECENT {
                "recent".to_string()
            } else {
                text::day_name(text::day(change.time))
            };
            if its_section != section {
                if !rows.is_empty() {
                    rows.push(Line::default());
                }
                rows.push(its_section.clone().bold().into());
                section = its_section;
            }
            if Some(i) == selected {
                self.list.select(Some(rows.len()));
            }
            let icon = match () {
                () if item.explanation.is_waiting() => spinner().magenta(),
                () if matches!(item.explanation.get(), Some(Ok(_))) => "✦".magenta(),
                () if item.notes.is_waiting() => spinner().cyan(),
                () if item.is_breaking() => "!".yellow().bold(),
                () if news.unread().contains(&i) => "•".cyan(),
                () => " ".into(),
            };
            let room = width.saturating_sub(change.name.chars().count() + 3);
            let detail = match (change.summary(), &change.new) {
                (summary, Some(new)) if summary.chars().count() > room => {
                    format!("→ {}", short(new))
                }
                (summary, _) => summary,
            };
            rows.push(row(icon, &change.name, &detail, width));
        }
        let title = match self.filter.as_str() {
            "" => "changes".to_string(),
            filter => format!("changes matching {filter}"),
        };
        // The padding keeps a section's heading in view with its first change.
        let changes = list(&title, rows, news.config.settings.highlight).scroll_padding(1);
        frame.render_stateful_widget(changes, area, &mut self.list);
    }
}

fn explanation_lines(item: &Item, width: usize) -> Vec<Line<'static>> {
    let bar = "▎ ".magenta();
    let inner = width.saturating_sub(bar.width());
    let answer: Vec<Line> = match item.explanation.get() {
        None if item.explanation.is_waiting() => {
            vec![format!("{} reading these beside your config", spinner()).magenta().into()]
        }
        None => return Vec::new(),
        Some(Err(error)) => {
            let parts = error.lines().flat_map(|line| text::wrap(line, inner));
            parts.map(|part| part.red().into()).collect()
        }
        Some(Ok(text)) => markdown::lines(text, inner),
    };
    let mut lines = vec!["What this means for your config".magenta().bold().into()];
    lines.extend(answer);
    for line in &mut lines {
        line.spans.insert(0, bar.clone());
    }
    let rule = format!("{:─<width$}", "── Release notes ");
    lines.extend([Line::default(), rule.dim().into(), Line::default()]);
    lines
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::config::Config;
    use crate::history::Store;

    fn drawn(view: &mut ChangesView, news: &News) -> String {
        let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
        terminal.draw(|frame| view.draw(frame, frame.area(), news)).unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn a_selected_change_stays_open_while_newer_ones_arrive() {
        let dir = tempfile::tempdir().unwrap();
        let store: &Store = Box::leak(Box::new(Store::open(dir.path().into()).unwrap()));
        let brew = &Config::parse("[brew]\nversions = 'true'").unwrap().tools[0];
        let install = |jq: &str, fd: &str| {
            let versions = [("jq", jq), ("fd", fd)].map(|(n, v)| (n.to_string(), v.to_string()));
            store.record(brew, &versions.into()).unwrap();
        };
        install("1.8.0", "10.3.0");
        install("1.8.1", "10.3.0");
        install("1.8.2", "10.3.0");
        let mut news = News::load(Box::leak(Box::default()), store);
        let mut view = ChangesView::default();
        assert!(drawn(&mut view, &news).contains(" jq 1.8.1 → 1.8.2 · brew "));

        view.press(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE), &mut news).unwrap();
        install("1.8.2", "10.4.0");
        news.reload();
        let screen = drawn(&mut view, &news);
        assert!(screen.contains(" jq 1.8.0 → 1.8.1 · brew "), "{screen}");
        assert!(screen.contains("10.3.0 → 10.4.0"), "{screen}");
    }
}
