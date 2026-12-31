//! The pieces both views are drawn with.

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Padding, Paragraph, Wrap};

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
}

impl TextPane {
    pub fn reset(&mut self) {
        self.scroll = None;
    }

    pub fn can_scroll(&self) -> bool {
        self.max > 0
    }

    /// Whether the key was one for scrolling.
    pub fn press(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let to = match key.code {
            KeyCode::Char('d') if ctrl => self.at.saturating_add(self.height / 2),
            KeyCode::Char('u') if ctrl => self.at.saturating_sub(self.height / 2),
            KeyCode::PageDown => self.at.saturating_add(self.height),
            KeyCode::PageUp => self.at.saturating_sub(self.height),
            KeyCode::Char('g') | KeyCode::Home => 0,
            KeyCode::Char('G') | KeyCode::End => self.max,
            _ => return false,
        };
        self.scroll = Some(to.min(self.max));
        true
    }

    pub fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        title: &str,
        lines: Vec<Line>,
        from_end: bool,
    ) {
        let block = pane(title);
        let inner = block.inner(area);
        let text = Paragraph::new(lines).wrap(Wrap { trim: false });
        let height = u16::try_from(text.line_count(inner.width)).unwrap_or(u16::MAX);
        self.height = inner.height;
        self.max = height.saturating_sub(inner.height);
        self.at = match self.scroll {
            Some(scroll) => scroll.min(self.max),
            None if from_end => self.max,
            None => 0,
        };
        frame.render_widget(text.block(block).scroll((self.at, 0)), area);
    }
}

pub fn pane(title: &str) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().dim())
        .title(format!(" {title} ").bold())
        .padding(Padding::horizontal(1))
}

/// An icon and a name on the left, and a detail on the right, which is the first
/// to be cut. A selected row's bar leaves out the icon, whose colour it would
/// turn into a block or lose.
pub fn row(
    icon: Span<'static>,
    name: &str,
    detail: &str,
    width: usize,
    is_selected: bool,
) -> Line<'static> {
    let name: String = name.chars().take(width.saturating_sub(2)).collect();
    let taken = name.chars().count() + 2;
    let detail: String = detail.chars().take(width.saturating_sub(taken + 1)).collect();
    let gap = " ".repeat(width.saturating_sub(taken + detail.chars().count()));
    let name = format!(" {name}{gap}");
    if is_selected {
        return Line::from(vec![icon, name.reversed(), detail.reversed()]);
    }
    Line::from(vec![icon, name.into(), detail.dim()])
}
