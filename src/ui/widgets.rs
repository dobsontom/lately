//! The pieces both views are drawn with.

use std::time::{SystemTime, UNIX_EPOCH};

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, HighlightSpacing, List, Padding, Paragraph};

use crate::text::wrap;

/// The width below which two panes go one above the other.
pub const SIDE_BY_SIDE: u16 = 84;

/// A key and what it does.
pub type Hint = (&'static str, &'static str);

/// A pane of text, and how far down it is scrolled.
#[derive(Default)]
pub struct TextPane {
    /// None for where it starts: the end of a log, and the top of anything else.
    scroll: Option<u16>,
    at: u16,
    max: u16,
    height: u16,
    /// Whether the keys are for this, and not for the list beside it.
    pub is_focused: bool,
}

impl TextPane {
    pub fn reset(&mut self) {
        self.scroll = None;
    }

    /// Whether the key was one for scrolling.
    pub fn press(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let to = match key.code {
            KeyCode::Char('d') if ctrl => self.at.saturating_add(self.height / 2),
            KeyCode::Char('u') if ctrl => self.at.saturating_sub(self.height / 2),
            KeyCode::PageDown => self.at.saturating_add(self.height),
            KeyCode::PageUp => self.at.saturating_sub(self.height),
            KeyCode::Down | KeyCode::Char('j') if self.is_focused => self.at.saturating_add(1),
            KeyCode::Up | KeyCode::Char('k') if self.is_focused => self.at.saturating_sub(1),
            KeyCode::Right | KeyCode::Char('l') => {
                self.is_focused = true;
                return true;
            }
            KeyCode::Left | KeyCode::Char('h') => {
                self.is_focused = false;
                return true;
            }
            KeyCode::Char('g') | KeyCode::Home => 0,
            KeyCode::Char('G') | KeyCode::End => u16::MAX,
            _ => return false,
        };
        self.scroll = Some(to);
        self.at = to.min(self.max);
        true
    }

    pub fn hints(&self) -> Vec<Hint> {
        let mut hints = if self.is_focused {
            vec![("j/k", "scroll"), ("h", "back to the list")]
        } else {
            vec![("j/k", "select"), ("l", "into the text")]
        };
        if self.max > 0 {
            hints.insert(0, ("^d/^u", "scroll"));
        }
        hints
    }

    pub fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        title: &str,
        lines: Vec<Line<'static>>,
        from_end: bool,
    ) {
        let block = focusable(title, self.is_focused);
        let inner = block.inner(area);
        let fit = |line| wrap(line, 0, inner.width.into());
        let lines: Vec<Line> = lines.into_iter().flat_map(fit).collect();
        let height = u16::try_from(lines.len()).unwrap_or(u16::MAX);
        self.height = inner.height;
        self.max = height.saturating_sub(inner.height);
        let start = if from_end { self.max } else { 0 };
        self.at = self.scroll.unwrap_or(start).min(self.max);
        frame.render_widget(Paragraph::new(lines).block(block).scroll((self.at, 0)), area);
    }
}

/// Room for a list, and for what is selected in it.
pub fn split(area: Rect, list_width: u16) -> [Rect; 2] {
    let sides = if area.width < SIDE_BY_SIDE {
        Layout::vertical([Constraint::Percentage(40), Constraint::Min(3)])
    } else {
        Layout::horizontal([Constraint::Length(list_width), Constraint::Min(20)])
    };
    sides.areas(area)
}

pub fn pane(title: &str) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().dim())
        .title(format!(" {title} ").bold())
        .padding(Padding::horizontal(1))
}

fn focusable(title: &str, is_focused: bool) -> Block<'static> {
    let block = pane(title);
    if is_focused { block.border_style(Style::new().cyan()) } else { block }
}

/// Rows to select from. The selected one's bar reaches both borders, so the
/// space inside them is part of each row and not the pane's padding.
pub fn list(
    title: &str,
    rows: Vec<Line<'static>>,
    highlight: Option<Color>,
    is_focused: bool,
) -> List<'static> {
    let selected = match highlight {
        Some(colour) => Style::new().bg(colour),
        // Without the row's own colours, which reversing makes into blocks.
        None => Style::new().fg(Color::Reset).reversed(),
    };
    List::new(rows)
        .block(focusable(title, is_focused).padding(Padding::ZERO))
        .highlight_symbol(" ")
        .highlight_spacing(HighlightSpacing::Always)
        .highlight_style(selected.not_dim())
}

/// An icon and a name on the left, and a detail on the right, which is the first
/// to be cut.
pub fn row(icon: Span<'static>, name: &str, detail: &str, width: usize) -> Line<'static> {
    let name = format!(" {name:.0$}", width.saturating_sub(2));
    let room = width.saturating_sub(1 + name.chars().count());
    let detail = format!("{detail:>room$.0$}", room.saturating_sub(1));
    Line::from(vec![icon, name.into(), detail.dim()])
}

/// Turned by the clock, so all of them turn together.
pub fn spinner() -> &'static str {
    const TURNS: [&str; 8] = ["⣾", "⣽", "⣻", "⢿", "⡿", "⣟", "⣯", "⣷"];
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    TURNS[(now.as_millis() / 80 % 8) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    #[test]
    fn j_and_k_scroll_the_text_only_from_inside_it() {
        let mut terminal = Terminal::new(TestBackend::new(20, 5)).unwrap();
        let mut pane = TextPane::default();
        let mut press = |key: char| {
            let is_taken = pane.press(KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE));
            let lines = (1..=9).map(|n| format!("line {n}").into()).collect();
            terminal.draw(|frame| pane.draw(frame, frame.area(), "text", lines, false)).unwrap();
            let screen = terminal.backend().to_string();
            (is_taken, screen.split_once("line ").unwrap().1[..1].to_string())
        };
        assert_eq!(press('j'), (false, "1".into()));
        press('l');
        assert_eq!(press('j'), (true, "2".into()));
        assert_eq!(press('G'), (true, "7".into()));
        assert_eq!(press('k'), (true, "6".into()));
        press('h');
        assert_eq!(press('k'), (false, "6".into()));
    }
}
