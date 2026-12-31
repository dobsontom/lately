//! Reading what commands print, and putting dates and times into words.

use std::time::Duration;

use anstream::adapter::strip_str;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use ratatui::style::Color;
use ratatui::text::Span;

/// What a terminal would leave on the line: no escape sequences, and only what
/// follows the last carriage return.
pub fn clean_line(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let text = text.trim_end_matches('\r');
    let text = text.rsplit('\r').next().unwrap_or_default();
    strip_str(text).to_string().replace('\t', "    ")
}

pub fn clean(text: &str) -> String {
    text.lines().map(|line| clean_line(line.as_bytes())).collect::<Vec<_>>().join("\n")
}

/// The colour of a line worth showing even when its step passes. Everything else
/// a command prints stays in its log.
pub fn notice(line: &str) -> Option<Color> {
    let (word, _) = line.split_once([':', ' '])?;
    match word {
        "error" | "Error" | "ERROR" | "✗" => Some(Color::Red),
        "note" | "warning" | "Warning" | "WARNING" | "WARN" | "W" => Some(Color::Yellow),
        _ => None,
    }
}

/// The text broken between words, except where a word alone is too long.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_inclusive(' ') {
        let line = lines.last_mut().expect("starts with one");
        let length = Span::raw(&*line).width() + Span::raw(word.trim_end()).width();
        if length <= width || line.trim().is_empty() {
            line.push_str(word);
        } else {
            lines.push(word.to_string());
        }
    }
    lines
}

pub fn duration(time: Duration) -> String {
    let tenths = time.as_millis() / 100;
    match tenths {
        600.. => format!("{}m{:02}s", tenths / 600, tenths / 10 % 60),
        100.. => format!("{}s", tenths / 10),
        _ => format!("{}.{}s", tenths / 10, tenths % 10),
    }
}

pub fn day(time: Timestamp) -> Date {
    time.to_zoned_datetime(TimeZone::system()).date()
}

/// A day in words, counted back from today within the last week.
pub fn day_name(day: Date) -> String {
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
        assert_eq!(wrap("   | one two", 9), ["   | one ", "two"]);
    }

    #[test]
    fn only_lines_that_open_with_a_warning_are_notices() {
        assert_eq!(notice("error: no space left"), Some(Color::Red));
        assert_eq!(notice("Warning: foo 1.2 is deprecated"), Some(Color::Yellow));
        assert_eq!(notice("errors were found"), None);
        assert_eq!(notice("  18.30.0 -> 18.30.1 "), None);
    }
}
