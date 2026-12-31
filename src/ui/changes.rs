//! The changes, newest first, beside what the selected one brought.

use std::process::{Command, Stdio};

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{List, ListItem, ListState};

use super::widgets::{Hint, SIDE_BY_SIDE, TextPane, pane, row};
use crate::history::Change;
use crate::news::{Loading, News};
use crate::notes::is_breaking;
use crate::text;

const LIST_WIDTH: u16 = 44;
/// How many frames a selection rests before its notes are fetched, so moving
/// down the list does not fetch everything on the way.
const REST: usize = 3;

pub struct ChangesView {
    /// The change's place in the news, which holds while newer ones arrive. None
    /// for the newest.
    selected: Option<usize>,
    rested: usize,
    list: ListState,
    notes: TextPane,
    pub filter: String,
    pub is_typing: bool,
}

impl ChangesView {
    pub fn new(filter: String) -> ChangesView {
        ChangesView {
            selected: None,
            rested: 0,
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
        (0..news.changes.len()).rev().filter(|&i| matches(&news.changes[i])).collect()
    }

    fn selected(&self, shown: &[usize]) -> Option<usize> {
        self.selected.filter(|i| shown.contains(i)).or(shown.first().copied())
    }

    pub fn select(&mut self, change: usize) {
        self.selected = Some(change);
        self.rested = 0;
        self.notes.reset();
    }

    /// The change whose notes are wanted now.
    pub fn tick(&mut self, news: &News) -> Option<usize> {
        self.rested += 1;
        let open = self.selected(&self.shown(news))?;
        (self.rested >= REST && news.changes[open].new.is_some()).then_some(open)
    }

    /// Returns something to tell the user, if there is anything to.
    pub fn press(&mut self, key: KeyEvent, news: &mut News) -> Option<String> {
        if self.is_typing {
            self.notes.reset();
            match key.code {
                KeyCode::Enter => self.is_typing = false,
                KeyCode::Esc => self.clear_filter(),
                KeyCode::Backspace => {
                    self.filter.pop();
                }
                KeyCode::Char(c) => self.filter.push(c),
                _ => {}
            }
            return None;
        }
        if self.notes.press(key) {
            return None;
        }
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => self.select_by(1, news),
            KeyCode::Up | KeyCode::Char('k') => self.select_by(-1, news),
            KeyCode::Char('/') => self.is_typing = true,
            KeyCode::Char('o') => return self.open_in_browser(news).err(),
            KeyCode::Char('e') => return self.explain(news).err(),
            _ => {}
        }
        None
    }

    pub fn clear_filter(&mut self) {
        self.is_typing = false;
        self.filter.clear();
        self.notes.reset();
    }

    fn select_by(&mut self, by: isize, news: &News) {
        let shown = self.shown(news);
        let selected = self.selected(&shown);
        let at = shown.iter().position(|&i| Some(i) == selected).unwrap_or(0);
        if let Some(&change) = shown.get(at.saturating_add_signed(by)) {
            self.select(change);
        }
    }

    fn explain(&mut self, news: &mut News) -> Result<(), String> {
        if news.settings().explain.is_none() {
            return Err("set `explain` in the config to ask what affects yours".into());
        }
        let selected = self.selected(&self.shown(news));
        let has_notes = |i: &usize| {
            news.changes[*i].new.is_some() && !matches!(news.notes(*i), Some(Loading::Failed(_)))
        };
        let i = selected.filter(has_notes).ok_or("there are no release notes to explain")?;
        if !matches!(news.explanation(i), Some(Loading::Waiting)) {
            news.explain(i);
        }
        self.notes.reset();
        Ok(())
    }

    fn open_in_browser(&self, news: &News) -> Result<(), String> {
        let selected = self.selected(&self.shown(news)).and_then(|i| news.notes(i));
        let Some(Loading::Ready(notes)) = selected else {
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
        if news.changes.is_empty() {
            return hints;
        }
        let selected = self.selected(&self.shown(news));
        if let Some(i) = selected.filter(|&i| matches!(news.notes(i), Some(Loading::Ready(_)))) {
            if news.settings().explain.is_some() && news.explanation(i).is_none() {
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

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, news: &News, spinner: &'static str) {
        let sides = if area.width < SIDE_BY_SIDE {
            Layout::vertical([Constraint::Percentage(40), Constraint::Min(3)])
        } else {
            Layout::horizontal([Constraint::Length(LIST_WIDTH), Constraint::Min(20)])
        };
        let [left, right] = sides.areas(area);
        let shown = self.shown(news);
        let selected = self.selected(&shown);
        self.draw_list(frame, left, news, &shown, selected, spinner);

        let Some(i) = selected else {
            let nothing = "nothing here has changed since it was first looked at".dim();
            return self.notes.draw(frame, right, "notes", vec![nothing.into()], false);
        };
        let change = &news.changes[i];
        let mut lines = explanation_lines(news.explanation(i), spinner);
        lines.extend(match news.notes(i) {
            _ if change.new.is_none() => vec!["removed, so there is nothing to read".dim().into()],
            Some(Loading::Ready(notes)) => notes_lines(&notes.text),
            Some(Loading::Failed(error)) => vec![error.clone().dim().into()],
            Some(Loading::Waiting) | None => vec!["fetching…".dim().into()],
        });
        let title = format!("{} {} · {}", change.name, change.versions(), change.tool);
        self.notes.draw(frame, right, &title, lines, false);
    }

    fn draw_list(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        news: &News,
        shown: &[usize],
        selected: Option<usize>,
        spinner: &'static str,
    ) {
        let width = usize::from(area.width).saturating_sub(4);
        let mut rows: Vec<ListItem> = Vec::new();
        let mut last_day = None;
        for &i in shown {
            let change = &news.changes[i];
            let day = text::day(change.time);
            if last_day.replace(day) != Some(day) {
                rows.push(ListItem::new(text::day_name(day).bold()));
            }
            if Some(i) == selected {
                self.list.select(Some(rows.len()));
            }
            let icon = match news.notes(i) {
                _ if matches!(news.explanation(i), Some(Loading::Waiting)) => spinner.magenta(),
                _ if matches!(news.explanation(i), Some(Loading::Ready(_))) => "✦".magenta(),
                Some(Loading::Waiting) => spinner.cyan(),
                _ if news.is_breaking(i) => "!".yellow().bold(),
                _ if news.is_unread(i) => "•".cyan(),
                _ => " ".into(),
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
        let list = List::new(rows)
            .block(pane(&title))
            .highlight_style(Style::new().reversed())
            .scroll_padding(1);
        frame.render_stateful_widget(list, area, &mut self.list);
    }
}

fn explanation_lines(
    explanation: Option<&Loading<String>>,
    spinner: &'static str,
) -> Vec<Line<'static>> {
    let mut lines: Vec<Line> = match explanation {
        None => return Vec::new(),
        Some(Loading::Waiting) => {
            vec![format!("{spinner} reading these beside your config").magenta().into()]
        }
        Some(Loading::Failed(error)) => vec![error.clone().red().into()],
        Some(Loading::Ready(text)) => std::iter::once("For your config".magenta().bold().into())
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
            let line = without_addresses(&line.replace('\t', "    "));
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
    let mut out = String::new();
    let mut rest = line;
    while let Some((before, after)) = rest.split_once("](") {
        let Some((address, next)) = after.split_once(')') else {
            break;
        };
        let Some((text, words)) = before.rsplit_once('[').filter(|_| !address.contains(' ')) else {
            out += before;
            out += "](";
            rest = after;
            continue;
        };
        out += text.strip_suffix('!').unwrap_or(text);
        out += words;
        rest = next;
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::KeyModifiers;

    use super::*;
    use crate::config::Config;
    use crate::history::State;

    fn drawn(view: &mut ChangesView, news: &News) -> String {
        let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
        terminal.draw(|frame| view.draw(frame, frame.area(), news, "~")).unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn a_selected_change_stays_open_while_newer_ones_arrive() {
        let dir = tempfile::tempdir().unwrap();
        let state = Arc::new(State::open(dir.path().into()).unwrap());
        let install = |jq: &str, fd: &str| {
            let versions = [("jq", jq), ("fd", fd)].map(|(n, v)| (n.to_string(), v.to_string()));
            state.record("brew", &versions.into(), |_| None).unwrap();
        };
        install("1.8.0", "10.3.0");
        install("1.8.1", "10.3.0");
        install("1.8.2", "10.3.0");
        let mut news = News::load(Arc::new(Config::default()), Arc::clone(&state));
        let mut view = ChangesView::new(String::new());
        assert!(drawn(&mut view, &news).contains(" jq 1.8.1 → 1.8.2 · brew "));

        view.press(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE), &mut news);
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
