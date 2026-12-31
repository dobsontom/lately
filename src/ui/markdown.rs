//! Release notes and answers as lines to read. Most are Markdown, but any plain
//! text has to come through whole.

use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};

use crate::notes::is_breaking;
use crate::text::wrap;

/// Wraps by itself, since a paragraph cannot indent what it wraps.
pub fn lines(text: &str, width: usize) -> Vec<Line<'static>> {
    let top_level = text.lines().filter_map(heading).map(|(level, _)| level).min();
    let mut lines = Vec::new();
    let mut is_code = false;
    let mut has_gap = true;
    for raw in text.lines() {
        if raw.trim_start().starts_with("```") {
            is_code = !is_code;
            continue;
        }
        if raw.trim().is_empty() {
            if !has_gap {
                lines.push(Line::default());
            }
            has_gap = true;
            continue;
        }
        if is_code {
            lines.push(raw.to_string().cyan().into());
            has_gap = false;
            continue;
        }
        let line = without_addresses(raw);
        let heading = heading(&line);
        if heading.is_some() && !has_gap {
            lines.push(Line::default());
        }
        has_gap = heading.is_some();
        let style = match heading {
            _ if is_breaking(raw) => Style::new().yellow().bold(),
            Some((level, _)) if Some(level) == top_level => Style::new().cyan().bold(),
            Some(_) => Style::new().bold(),
            None => Style::new(),
        };
        lines.extend(wrapped(heading.map_or(&line, |(_, words)| words), style, width));
    }
    lines
}

/// Its level and its words.
fn heading(line: &str) -> Option<(usize, &str)> {
    let words = line.trim_start_matches('#');
    let level = line.len() - words.len();
    (level > 0).then_some((level, words.strip_prefix(' ')?))
}

/// A line's text broken to fit beside its indent and its bullet or number.
fn wrapped(line: &str, style: Style, width: usize) -> Vec<Line<'static>> {
    let text = line.trim_start();
    let marker = text.split(' ').next().unwrap_or_default();
    let number = marker.trim_end_matches(['.', ')']);
    let is_number = number.len() < marker.len() && number.parse::<u8>().is_ok();
    let is_bullet = matches!(marker, "-" | "*" | "+");
    let mut start = " ".repeat(line.len() - text.len());
    let mut words = text;
    if is_bullet || is_number || marker == "•" {
        start = format!("{start}{} ", if is_bullet { "•" } else { marker });
        words = text[marker.len()..].trim_start();
    }
    let indent = start.chars().count();
    let mut letters = marked(words, style).into_iter();
    let plain: String = letters.as_slice().iter().map(|(letter, _)| letter).collect();
    let mut lines = Vec::new();
    for part in wrap(&plain, width.saturating_sub(indent)) {
        let mut spans = vec![Span::styled(start, style)];
        for (letter, style) in letters.by_ref().take(part.chars().count()) {
            match spans.last_mut() {
                Some(span) if span.style == style => span.content.to_mut().push(letter),
                _ => spans.push(Span::styled(letter.to_string(), style)),
            }
        }
        lines.push(spans.into());
        start = " ".repeat(indent);
    }
    lines
}

/// Each letter with its style, leaving out the marks around code and bold text.
fn marked(mut text: &str, style: Style) -> Vec<(char, Style)> {
    let mut letters = Vec::new();
    while let Some(letter) = text.chars().next() {
        let between = |mark| {
            let (words, rest) = text.strip_prefix(mark)?.split_once(mark)?;
            (!words.is_empty() && words.trim() == words).then_some((words, rest))
        };
        if let Some((code, rest)) = between("`") {
            letters.extend(code.chars().map(|letter| (letter, style.cyan())));
            text = rest;
        } else if let Some((words, rest)) = between("**") {
            letters.extend(marked(words, style.bold()));
            text = rest;
        } else {
            letters.push((letter, style));
            text = &text[letter.len_utf8()..];
        }
    }
    letters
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
    use super::*;

    fn read(text: &str, width: usize) -> Vec<String> {
        lines(text, width).iter().map(|line| line.to_string().trim_end().to_string()).collect()
    }

    #[test]
    fn what_is_wrapped_lines_up_with_the_words_of_its_bullet() {
        let text = "- one two three\n  * four five six\n10. seven eight\n  nine ten eleven";
        let wrapped = [
            "• one two",
            "  three",
            "  • four",
            "    five",
            "    six",
            "10. seven",
            "    eight",
            "  nine ten",
            "  eleven",
        ];
        assert_eq!(read(text, 10), wrapped);
    }

    #[test]
    fn headings_have_one_gap_above_and_none_below() {
        let text = "# 1.2\n\n## Fixed\n\n- a\n## Added\n- b\n\n\n# 1.1\n\n- c\n";
        assert_eq!(
            read(text, 80),
            ["1.2", "Fixed", "• a", "", "Added", "• b", "", "1.1", "• c", ""][..9]
        );
    }

    #[test]
    fn code_and_bold_text_lose_their_marks_and_keep_their_style_when_wrapped() {
        let lines = lines("use `git push` or **not**", 8);
        let spans: Vec<_> = lines.iter().flat_map(|line| &line.spans).collect();
        for styled in ["git ".cyan(), "push".cyan(), "not".bold()] {
            assert!(spans.contains(&&styled), "{styled:?} is not in {spans:?}");
        }
        let odd = "`git' or `hg', a ** b ** c, and **/x";
        assert_eq!(read(odd, 80), [odd]);
    }

    #[test]
    fn links_are_cut_to_their_words() {
        let line =
            "* fix it ([#12](https://a.b/12)) in [`x`](https://a.b), see f[0](a b) and ![](c)";
        assert_eq!(without_addresses(line), "* fix it (#12) in `x`, see f[0](a b) and ");
    }
}
