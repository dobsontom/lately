use std::time::Duration;

use anstream::adapter::strip_str;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span, StyledGrapheme};

pub fn clean_line(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let text = text.trim_end_matches('\r');
    let text = text.rsplit('\r').next().unwrap_or_default();
    strip_str(text).to_string().replace('\t', "    ")
}

pub fn clean(text: &str) -> String {
    text.lines().map(|line| clean_line(line.as_bytes())).collect::<Vec<_>>().join("\n")
}

pub fn notice(line: &str) -> Option<Color> {
    let line = line.strip_prefix("npm ").unwrap_or(line);
    let (word, rest) = line.split_once([':', ' '])?;
    match word {
        "error" | "Error" | "ERROR" | "ERR!" | "E" | "fatal" | "Fatal" | "X" | "✗" | "✘" => {
            Some(Color::Red)
        }
        // pnpm 9 and 10 put a thin space first. Their warnings are left out, since each update
        // repeats the ones about deprecated dependencies.
        _ if word.starts_with("\u{2009}ERR") => Some(Color::Red),
        // npm prints these for dependencies too, which a user can't change.
        "warn" | "WARN" if rest.starts_with("deprecated ") => None,
        "note" | "warning" | "Warning" | "WARNING" | "warn" | "WARN" | "W" => Some(Color::Yellow),
        _ => None,
    }
}

pub fn wrap(line: Line<'static>, indent: usize, width: usize) -> Vec<Line<'static>> {
    if line.width() <= width {
        return vec![line];
    }
    let size = |letter: &StyledGrapheme| Span::raw(letter.symbol).width();
    let letters: Vec<_> = line.styled_graphemes(Style::new()).collect();
    let mut lines = vec![Line::default()];
    let mut used = 0;
    let mut start = letters.iter().take_while(|letter| letter.symbol == " ").count().max(indent);
    for word in letters.split_inclusive(|letter| letter.symbol == " ") {
        let whole = word.iter().filter(|letter| letter.symbol != " ").map(size).sum();
        for (i, letter) in word.iter().enumerate() {
            let needed = if i == 0 && used > start { whole } else { size(letter) };
            if used + needed > width && letter.symbol != " " {
                lines.push(" ".repeat(indent).into());
                (used, start) = (indent, indent);
            }
            used += size(letter);
            add(lines.last_mut().expect("starts with one"), letter.symbol, letter.style);
        }
    }
    lines
}

pub fn add(line: &mut Line, text: &str, style: Style) {
    match line.spans.last_mut() {
        Some(span) if span.style == style => span.content.to_mut().push_str(text),
        _ => line.push_span(Span::styled(text.to_string(), style)),
    }
}

pub fn count(number: usize, what: &str) -> String {
    format!("{number} {what}{}", if number == 1 { "" } else { "s" })
}

pub fn duration(time: Duration) -> String {
    let tenths = time.as_millis() / 100;
    match tenths {
        600.. => format!("{}m{:02}s", tenths / 600, tenths / 10 % 60),
        100.. => format!("{}s", tenths / 10),
        _ => format!("{}.{}s", tenths / 10, tenths % 10),
    }
}

pub fn age(time: Timestamp) -> String {
    let day = time.to_zoned_datetime(TimeZone::system()).date();
    let today = ZonedDateTime::now().date();
    match (today - day).get_days() {
        0 => "today".into(),
        1 => "yesterday".into(),
        days @ 2..7 => format!("{days} days ago"),
        _ if day.year() == today.year() => day.strftime("%a %-d %b").to_string(),
        _ => day.strftime("%-d %b %Y").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_reads_as_the_terminal_would_leave_it() {
        assert_eq!(clean_line(b"\x1b[32m\xe2\x9c\x93\x1b[0m linked\r"), "✓ linked");
        assert_eq!(
            clean_line(b"\x1b[1mbold\x1b(B\x1b[m, as tput ends it"),
            "bold, as tput ends it"
        );
        assert_eq!(clean_line(b"10%\r50%\r100%"), "100%");
        assert_eq!(clean_line(b"\x1b]8;;https://a.b\x1b\\link\x1b]8;;\x07 end"), "link end");
    }

    #[test]
    fn a_wrapped_line_keeps_its_indent() {
        let read = |line: &'static str, indent| {
            let lines = wrap(line.into(), indent, 9);
            lines.iter().map(Line::to_string).collect::<Vec<_>>()
        };
        assert_eq!(read("   | one two", 0), ["   | one ", "two"]);
        assert_eq!(read("- one /a/long/path", 2), ["- one ", "  /a/long", "  /path"]);
    }

    #[test]
    fn only_lines_that_open_with_a_warning_are_notices() {
        assert_eq!(notice("error: no space left"), Some(Color::Red));
        assert_eq!(notice("npm error code EACCES"), Some(Color::Red));
        assert_eq!(notice("npm ERR! code E404"), Some(Color::Red));
        assert_eq!(notice("E: Unable to locate package nope"), Some(Color::Red));
        assert_eq!(notice("fatal: unable to access 'https://a.b/'"), Some(Color::Red));
        assert_eq!(notice("Fatal error from uv prevented installation."), Some(Color::Red));
        assert_eq!(notice("X Failed upgrading extension nope"), Some(Color::Red));
        assert_eq!(notice("\u{2009}ERR_PNPM_FETCH_404\u{2009} GET https://a.b"), Some(Color::Red));
        assert_eq!(notice("\u{2009}ERROR\u{2009} Unknown option: 'nope'"), Some(Color::Red));
        assert_eq!(notice("Warning: foo 1.2 is deprecated"), Some(Color::Yellow));
        assert_eq!(notice("npm warn install-scripts opencode-ai@1.19.6"), Some(Color::Yellow));
        assert_eq!(notice("npm warn deprecated glob@10.5.0: Old versions"), None);
        assert_eq!(notice("npm WARN deprecated glob@7.2.3: Glob versions"), None);
        assert_eq!(notice("\u{2009}WARN\u{2009} 4 deprecated subdependencies found: a"), None);
        assert_eq!(notice("errors were found"), None);
        assert_eq!(notice("  18.30.0 -> 18.30.1 "), None);
    }
}
