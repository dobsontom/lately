//! The changes, newest first, beside what the selected one brought.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::{ListItem, ListState};

use super::widgets::{Hint, TextPane, list, row, spinner, split};
use crate::history::Change;
use crate::news::{Item, News};
use crate::notes::is_breaking;
use crate::text;

const LIST_WIDTH: u16 = 44;
/// How long a selection rests before its notes are fetched, so moving down the
/// list does not fetch everything on the way.
const REST: Duration = Duration::from_millis(200);

pub struct ChangesView {
    /// The change's place in the news, which holds while newer ones arrive. None
    /// for the newest.
    pub selected: Option<usize>,
    /// The change last shown, and since when.
    open: Option<usize>,
    opened: Instant,
    list: ListState,
    notes: TextPane,
    pub filter: String,
    pub is_typing: bool,
}

impl ChangesView {
    pub fn new(filter: String) -> ChangesView {
        ChangesView {
            selected: None,
            open: None,
            opened: Instant::now(),
            list: ListState::default(),
            notes: TextPane::default(),
            filter,
            is_typing: false,
        }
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
            self.opened = Instant::now();
            self.notes.reset();
        }
        if let Some(i) = selected
            && (news.has_kept(i) || self.opened.elapsed() >= REST)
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
            KeyCode::Char('/') => self.is_typing = true,
            KeyCode::Char('o') => return self.open_in_browser(news),
            KeyCode::Char('e') => return self.explain(news),
            _ => {}
        }
        Ok(())
    }

    pub fn type_in(&mut self, key: KeyCode) {
        match key {
            KeyCode::Enter => self.is_typing = false,
            KeyCode::Esc => self.clear_filter(),
            KeyCode::Backspace => {
                self.filter.pop();
            }
            KeyCode::Char(c) => self.filter.push(c),
            _ => {}
        }
    }

    pub fn clear_filter(&mut self) {
        self.is_typing = false;
        self.filter.clear();
    }

    fn select_by(&mut self, by: isize, news: &News) {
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
        if self.notes.can_scroll() {
            hints.push(("^d/^u", "scroll"));
        }
        hints.extend([("j/k", "select"), ("/", "filter")]);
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
        let mut lines = explanation_lines(item);
        lines.extend(match item.notes.get() {
            Some(Ok(notes)) => notes_lines(&notes.text),
            Some(Err(error)) => vec![error.clone().dim().into()],
            None => vec!["fetching…".dim().into()],
        });
        let change = &item.change;
        let title = format!("{} {} · {}", change.name, change.versions(), change.tool);
        self.notes.draw(frame, right, &title, lines, false);
    }

    fn draw_list(&mut self, frame: &mut Frame, area: Rect, news: &News) {
        let selected = self.selected(news);
        let width = usize::from(area.width).saturating_sub(4);
        let mut rows: Vec<ListItem> = Vec::new();
        let mut last_day = None;
        for i in self.shown(news) {
            let item = &news.items[i];
            let change = &item.change;
            let day = text::day(change.time);
            if last_day.replace(day) != Some(day) {
                rows.push(ListItem::new(text::day_name(day).bold()));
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
                (summary, Some(new)) if summary.chars().count() > room => format!("→ {new}"),
                (summary, _) => summary,
            };
            rows.push(ListItem::new(row(icon, &change.name, &detail, width)));
        }
        let title = match self.filter.as_str() {
            "" => "changes".to_string(),
            filter => format!("changes matching {filter}"),
        };
        // The padding keeps a day's heading in view with its first change.
        let changes = list(&title, rows, news.config.settings.highlight).scroll_padding(1);
        frame.render_stateful_widget(changes, area, &mut self.list);
    }
}

fn explanation_lines(item: &Item) -> Vec<Line<'static>> {
    let mut lines: Vec<Line> = match item.explanation.get() {
        None if item.explanation.is_waiting() => {
            vec![format!("{} reading these beside your config", spinner()).magenta().into()]
        }
        None => return Vec::new(),
        Some(Err(error)) => vec![error.clone().red().into()],
        Some(Ok(text)) => std::iter::once("For your config".magenta().bold().into())
            .chain(text.lines().map(|line| line.to_string().into()))
            .collect(),
    };
    lines.extend([Line::default(), "Release notes".dim().into()]);
    lines
}

/// Release notes with their headings and breaking changes picked out.
fn notes_lines(text: &str) -> Vec<Line<'static>> {
    text.lines()
        .map(|line| {
            let line = without_addresses(line);
            let heading = line.starts_with('#').then(|| line.trim_start_matches(['#', ' ']));
            match heading {
                _ if is_breaking(&line) => {
                    heading.unwrap_or(&line).to_string().yellow().bold().into()
                }
                Some(heading) => heading.to_string().cyan().bold().into(),
                None => line.into(),
            }
        })
        .collect()
}

/// A line with each Markdown link cut to its words.
fn without_addresses(line: &str) -> String {
    let mut parts = line.split("](");
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        match (out.rsplit_once('['), part.split_once(')')) {
            (Some((before, words)), Some((address, after))) if !address.contains(' ') => {
                let before = before.strip_suffix('!').unwrap_or(before);
                out = [before, words, after].concat();
            }
            _ => out = [&out, "](", part].concat(),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::KeyModifiers;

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
        let mut view = ChangesView::new(String::new());
        assert!(drawn(&mut view, &news).contains(" jq 1.8.1 → 1.8.2 · brew "));

        view.press(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE), &mut news).unwrap();
        install("1.8.2", "10.4.0");
        news.reload();
        let screen = drawn(&mut view, &news);
        assert!(screen.contains(" jq 1.8.0 → 1.8.1 · brew "), "{screen}");
        assert!(screen.contains("10.3.0 → 10.4.0"), "{screen}");
    }

    #[test]
    fn links_are_cut_to_their_words() {
        let line =
            "* fix it ([#12](https://a.b/12)) in [`x`](https://a.b), see f[0](a b) and ![](c)";
        assert_eq!(without_addresses(line), "* fix it (#12) in `x`, see f[0](a b) and ");
    }
}
