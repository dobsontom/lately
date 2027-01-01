use std::mem;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::ListState;

use super::markdown;
use super::widgets::{Hint, TextPane, list, row, spinner, split};
use crate::explain::Explanation;
use crate::history::Change;
use crate::news::{Item, News};
use crate::text;
use crate::versions::short;

const LIST_WIDTH: u16 = 44;
const ANSWER_WIDTH: usize = 80;
/// How long a selection rests before its notes are fetched, so moving down the
/// list does not fetch everything on the way.
const REST: Duration = Duration::from_millis(200);

#[derive(Default)]
pub struct ChangesView {
    pub filter: String,
    /// The oldest change to keep listed, as newer ones arrive or a filter is cleared.
    oldest: Option<usize>,
    selected: Option<usize>,
    open: Option<usize>,
    moved: Option<Instant>,
    list: ListState,
    notes: TextPane,
    /// Kept between frames, since the longest notes take a few milliseconds to lay
    /// out.
    laid_out: Option<(usize, usize, Vec<Line<'static>>)>,
}

impl ChangesView {
    pub fn new(filter: String) -> ChangesView {
        ChangesView { filter, ..ChangesView::default() }
    }

    fn selected(&self, news: &News) -> Option<usize> {
        let shown = self.shown(news);
        self.selected.filter(|i| shown.contains(i)).or(shown.first().copied())
    }

    fn shown(&self, news: &News) -> Vec<usize> {
        let filter = self.filter.to_lowercase();
        let matches = |change: &Change| {
            change.name.to_lowercase().contains(&filter) || change.tool.to_lowercase() == filter
        };
        let listed = self.hidden(news)..news.items.len();
        listed.rev().filter(|&i| matches(&news.items[i].change)).collect()
    }

    /// How many older changes are left out. A filter looks through them all.
    fn hidden(&self, news: &News) -> usize {
        let older = if self.filter.is_empty() { news.latest().start } else { 0 };
        self.oldest.map_or(older, |oldest| oldest.min(older))
    }

    pub fn tick(&mut self, news: &mut News) {
        let selected = self.selected(news);
        if self.open != selected {
            self.open = selected;
            self.notes.reset();
        }
        if let Some(i) = selected
            && self.moved.is_none_or(|moved| moved.elapsed() >= REST)
        {
            news.fetch(i);
        }
    }

    pub fn press(&mut self, key: KeyEvent, news: &mut News) -> Result<(), String> {
        if self.notes.press(key) {
            return Ok(());
        }
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => self.select_by(1, news),
            KeyCode::Up | KeyCode::Char('k') => self.select_by(-1, news),
            KeyCode::Home | KeyCode::Char('g') => self.select_by(isize::MIN, news),
            KeyCode::End | KeyCode::Char('G') => self.select_by(isize::MAX, news),
            KeyCode::Char('c') => return self.explain(news),
            KeyCode::Char('C') => return self.explain_all(news),
            KeyCode::Char('m') if self.filter.is_empty() => {
                self.oldest = (self.hidden(news) > 0).then_some(0);
            }
            KeyCode::Char('o') => return self.open_in_browser(news),
            _ => {}
        }
        Ok(())
    }

    fn select_by(&mut self, by: isize, news: &News) {
        self.moved = Some(Instant::now());
        let (shown, selected) = (self.shown(news), self.selected(news));
        let at = shown.iter().position(|&i| Some(i) == selected).unwrap_or(0);
        let to = at.saturating_add_signed(by).min(shown.len().saturating_sub(1));
        self.selected = shown.get(to).copied().or(selected);
        self.oldest = self.oldest.into_iter().chain(self.selected).min();
    }

    fn explain(&mut self, news: &mut News) -> Result<(), String> {
        needs_explain(news)?;
        let selected = self.selected(news).filter(|&i| !news.items[i].notes.has_failed());
        let i = selected.ok_or("there are no release notes to check")?;
        if !news.items[i].explanation.is_waiting() {
            news.explain(&[i]);
        }
        self.notes.reset();
        Ok(())
    }

    fn explain_all(&self, news: &mut News) -> Result<(), String> {
        needs_explain(news)?;
        let unexplained = self.unexplained(news);
        if unexplained.is_empty() {
            return Err("there is nothing left to check".into());
        }
        news.explain(&unexplained);
        Ok(())
    }

    fn unexplained(&self, news: &News) -> Vec<usize> {
        let mut shown = self.shown(news);
        shown.retain(|&i| {
            let Item { change, notes, explanation } = &news.items[i];
            let is_left = !explanation.is_asked() || explanation.has_failed();
            is_left && change.new.is_some() && !notes.has_failed()
        });
        shown
    }

    fn open_in_browser(&self, news: &News) -> Result<(), String> {
        let notes = self.selected(news).and_then(|i| news.items[i].notes.value());
        let notes = notes.ok_or("there are no release notes to open")?;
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

    pub fn text(&self, news: &News) -> Result<String, String> {
        let i = self.selected(news).ok_or("there is nothing here to open")?;
        let Item { notes, explanation, .. } = &news.items[i];
        let notes = &notes.value().ok_or("there are no release notes to open")?.text;
        Ok(match explanation.value() {
            Some(Explanation { text, .. }) => {
                format!("# Effect on your config\n\n{text}\n\n# Release notes\n\n{notes}")
            }
            None => notes.clone(),
        })
    }

    /// Whether there was anything to leave before the list itself.
    pub fn step_back(&mut self) -> bool {
        mem::take(&mut self.notes.is_focused) || !mem::take(&mut self.filter).is_empty()
    }

    pub fn open(&mut self, change: usize) {
        self.selected = Some(change);
        self.filter.clear();
        self.notes.is_focused = false;
    }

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

    pub fn hints(&self, news: &News) -> Vec<Hint> {
        let mut hints = Vec::new();
        if news.items.is_empty() {
            return hints;
        }
        let open = self.selected(news);
        let selected = open.map(|i| &news.items[i]).filter(|item| item.notes.value().is_some());
        if needs_explain(news).is_ok() {
            if let Some(item) = selected
                && !item.explanation.is_waiting()
            {
                let is_asked = item.explanation.is_asked();
                hints.push(("c", if is_asked { "check again" } else { "check against config" }));
            }
            if self.unexplained(news).iter().any(|&i| Some(i) != open) {
                hints.push(("C", "check all"));
            }
        }
        if self.filter.is_empty() && news.latest().start > 0 {
            hints.push(("m", if self.hidden(news) > 0 { "show more" } else { "show less" }));
        }
        if !self.filter.is_empty() && !self.notes.is_focused {
            hints.push(("esc", "clear filter"));
        }
        if selected.is_some() {
            hints.extend([("e", "open in editor"), ("o", "open in browser")]);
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
                let lay_out = || (i, width, markdown::lines(&notes.text, &notes.url, width));
                self.laid_out.insert(kept.unwrap_or_else(lay_out)).2.clone()
            }
            Some(Err(error)) => error.lines().map(|line| line.to_string().dim().into()).collect(),
            None => vec![Line::from(vec![spinner().cyan(), " reading release notes".dim()])],
        });
        let change = &item.change;
        let (name, tool, age) = (&change.name, &change.tool, text::age(change.time));
        let title = format!("{name} {} · {tool} · {age}", change.versions());
        self.notes.draw(frame, right, &title, lines, false);
    }

    fn draw_list(&mut self, frame: &mut Frame, area: Rect, news: &News) {
        let selected = self.selected(news);
        let width = usize::from(area.width).saturating_sub(4);
        let mut rows = Vec::new();
        let mut section = String::new();
        for i in self.shown(news) {
            let item = &news.items[i];
            let change = &item.change;
            let its_section = match () {
                () if !news.latest().contains(&i) => text::age(change.time),
                () if news.unread().is_empty() => "latest".into(),
                () => "new".into(),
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
            let check = match () {
                () if item.explanation.is_waiting() => spinner().magenta(),
                () if item.affects_config() => "✦".magenta(),
                () if item.explanation.has_failed() => "?".yellow().bold(),
                () => " ".into(),
            };
            let breaking = match () {
                () if item.is_breaking() => "!".yellow().bold(),
                () if item.notes.is_waiting() && !item.explanation.is_waiting() => spinner().cyan(),
                () => " ".into(),
            };
            let room = width.saturating_sub(change.name.chars().count() + 4);
            let detail = match (change.summary(), &change.new) {
                (summary, Some(new)) if summary.chars().count() > room => {
                    format!("→ {}", short(new))
                }
                (summary, _) => summary,
            };
            let mut line = row(check, &change.name, &detail.dim(), width.saturating_sub(1));
            line.spans.insert(0, breaking);
            rows.push(line);
        }
        let hidden = self.hidden(news);
        if hidden > 0 {
            let (section, does) = (text::count(hidden, "older change"), " show more");
            let room = width.saturating_sub(2 + section.len() + does.len());
            let key = format!("{:>room$}", "m").magenta();
            let closed = Line::from(vec!["▸ ".into(), section.bold(), key, does.dim()]);
            rows.extend([Line::default(), closed]);
        }
        let title = match self.filter.as_str() {
            "" => "changes".to_string(),
            filter => format!("changes matching {filter}"),
        };
        let changes = list(&title, rows, news.config.settings.highlight, !self.notes.is_focused);
        // The padding keeps a section's heading in view with its first change.
        frame.render_stateful_widget(changes.scroll_padding(1), area, &mut self.list);
    }
}

fn needs_explain(news: &News) -> Result<(), String> {
    let settings = &news.config.settings;
    if settings.explain.is_none() || settings.config.is_empty() {
        return Err("set `explain` and `config` in [settings] to check against your config".into());
    }
    Ok(())
}

fn explanation_lines(item: &Item, width: usize) -> Vec<Line<'static>> {
    let bar = "▎ ".magenta();
    let inner = width.saturating_sub(bar.width()).min(ANSWER_WIDTH);
    let answer: Vec<Line> = match item.explanation.get() {
        None if item.explanation.is_waiting() => {
            vec![Line::from(vec![spinner().magenta(), " checking against your config".dim()])]
        }
        None => return Vec::new(),
        Some(Err(error)) => error.lines().map(|line| line.to_string().red().into()).collect(),
        Some(Ok(explanation)) => markdown::lines(&explanation.text, "", inner),
    };
    let mut lines = vec!["effect on your config".magenta().bold().into(), Line::default()];
    lines.extend(answer.into_iter().flat_map(|line| text::wrap(line, 0, inner)));
    for line in &mut lines {
        line.spans.insert(0, bar.clone());
    }
    let rule = format!("{:─<width$}", "── release notes ");
    lines.extend([Line::default(), rule.dim().into(), Line::default()]);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::history::Store;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn drawn(view: &mut ChangesView, news: &News) -> String {
        let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
        terminal.draw(|frame| view.draw(frame, frame.area(), news)).unwrap();
        terminal.backend().to_string()
    }

    fn install(store: &Store, jq: &str, fd: &str) {
        let brew = &Config::parse("[brew]\nversions = 'true'").unwrap().tools[0];
        let versions = [("jq", jq), ("fd", fd)].map(|(n, v)| (n.to_string(), v.to_string()));
        store.record(brew, &versions.into()).unwrap();
    }

    fn look(store: &'static Store) {
        let mut news = News::load(Box::leak(Box::default()), store);
        news.read();
        news.save_read().unwrap();
    }

    #[test]
    fn a_selected_change_stays_open_while_newer_ones_arrive() {
        let dir = tempfile::tempdir().unwrap();
        let store: &Store = Box::leak(Box::new(Store::open(dir.path().into()).unwrap()));
        install(store, "1.8.0", "10.3.0");
        install(store, "1.8.1", "10.3.0");
        install(store, "1.8.2", "10.3.0");
        look(store);
        let mut news = News::load(Box::leak(Box::default()), store);
        let mut view = ChangesView::default();
        assert!(drawn(&mut view, &news).contains(" jq 1.8.1 → 1.8.2 · brew "));

        view.press(KeyCode::Char('j').into(), &mut news).unwrap();
        install(store, "1.8.2", "10.4.0");
        news.reload();
        let screen = drawn(&mut view, &news);
        assert!(screen.contains(" jq 1.8.0 → 1.8.1 · brew "), "{screen}");
        assert!(screen.contains("10.3.0 → 10.4.0"), "{screen}");
    }

    #[test]
    fn only_the_latest_changes_are_listed_until_older_ones_are_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        let store: &Store = Box::leak(Box::new(Store::open(dir.path().into()).unwrap()));
        let opened = || News::load(Box::leak(Box::default()), store);
        install(store, "1.8.0", "10.3.0");
        install(store, "1.8.1", "10.3.0");
        look(store);
        install(store, "1.8.1", "10.4.0");

        let only_fd = |heading: &str| {
            let screen = drawn(&mut ChangesView::default(), &opened());
            assert!(screen.contains(heading) && screen.contains("10.3.0 → 10.4.0"), "{screen}");
            assert!(screen.contains("▸ 1 older change ") && !screen.contains("1.8.1"), "{screen}");
        };
        only_fd("│ new ");
        look(store);
        only_fd("│ latest ");
        look(store);
        only_fd("│ latest ");

        let mut news = opened();
        let mut view = ChangesView::default();
        view.press(KeyCode::Char('m').into(), &mut news).unwrap();
        let screen = drawn(&mut view, &news);
        assert!(screen.contains("10.4.0") && screen.contains("1.8.0 → 1.8.1"), "{screen}");

        let mut view = ChangesView::new("jq".into());
        let screen = drawn(&mut view, &news);
        assert!(screen.contains("1.8.0 → 1.8.1"), "{screen}");
        view.press(KeyCode::Char('G').into(), &mut news).unwrap();
        view.step_back();
        let screen = drawn(&mut view, &news);
        assert!(screen.contains(" jq 1.8.0 → 1.8.1 · brew "), "{screen}");
        assert!(screen.contains("10.3.0 → 10.4.0"), "{screen}");
    }
}
