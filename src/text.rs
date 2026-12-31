//! Reading what commands print, and putting dates and times into words.

use std::time::Duration;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};

/// What a terminal would leave on the line: no escape sequences, and only what
/// follows the last carriage return.
pub fn clean_line(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let text = text.trim_end_matches('\r');
    let text = text.rsplit('\r').next().unwrap_or_default();
    let mut clean = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                Some('[') => while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\t' => clean.push_str("    "),
            c if c.is_control() => {}
            c => clean.push(c),
        }
    }
    clean
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Notice {
    Error,
    Warning,
}

/// Whether a line is worth showing even when its step passes. Everything else a
/// command prints stays in its log.
pub fn notice(line: &str) -> Option<Notice> {
    let opens_with = |words: &[&str]| {
        words
            .iter()
            .any(|word| line.strip_prefix(word).is_some_and(|rest| rest.starts_with([':', ' '])))
    };
    if opens_with(&["error", "Error", "ERROR", "✗"]) {
        Some(Notice::Error)
    } else if opens_with(&["note", "warning", "Warning", "WARNING", "WARN"])
        || line.starts_with("W: ")
    {
        Some(Notice::Warning)
    } else {
        None
    }
}

/// The text broken between words, except where a word alone is too long.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split(' ') {
        let line = lines.last_mut().expect("starts with one");
        if line.is_empty() {
            line.push_str(word);
        } else if line.chars().count() + 1 + word.chars().count() <= width {
            line.push(' ');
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
        assert_eq!(clean_line(b"10%\r50%\r100%"), "100%");
        assert_eq!(clean_line(b"\x1b]8;;https://a.b\x1b\\link\x1b]8;;\x07 end"), "link end");
    }

    #[test]
    fn only_lines_that_open_with_a_warning_are_notices() {
        assert_eq!(notice("error: no space left"), Some(Notice::Error));
        assert_eq!(notice("Warning: foo 1.2 is deprecated"), Some(Notice::Warning));
        assert_eq!(notice("errors were found"), None);
        assert_eq!(notice("  18.30.0 -> 18.30.1 "), None);
    }
}
