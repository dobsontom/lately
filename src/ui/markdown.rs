//! Release notes and answers as lines to read. Most are Markdown, but any plain
//! text has to come through whole.

use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};

use crate::notes::{is_breaking, is_fence};
use crate::text::{add, wrap};
use crate::versions::short;

const GITHUB: &str = "https://github.com/";

/// Wraps by itself, since a paragraph cannot indent what it wraps. `home` is any
/// address in the project's own repo.
pub fn lines(text: &str, home: &str, width: usize) -> Vec<Line<'static>> {
    let text = without_html(text);
    let mut is_code = false;
    let is_prose = |line: &&str| {
        is_code ^= is_fence(line);
        !is_code
    };
    let levels = text.lines().filter(is_prose).filter_map(heading).map(|(level, _)| level);
    let top_level = levels.min();
    let mut lines = Vec::new();
    let mut is_code = false;
    let mut has_gap = true;
    for raw in text.lines() {
        if is_fence(raw) {
            is_code = !is_code;
            continue;
        }
        let line = shortened(&without_addresses(raw), home);
        let heading = heading(&line).filter(|_| !is_code);
        let is_blank = raw.trim().is_empty();
        let is_gap = is_blank || heading.is_some();
        if is_gap && !has_gap {
            lines.push(Line::default());
        }
        has_gap = is_gap;
        if is_blank {
            continue;
        }
        if is_code {
            lines.push(raw.to_string().cyan().into());
            continue;
        }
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

/// Leaves out comments and the tags GitHub would draw. Anything else in angle
/// brackets is part of the text, as in `<leader>`, and so is all code.
fn without_html(text: &str) -> String {
    const TAGS: [&str; 32] = [
        "a", "b", "br", "center", "details", "div", "em", "h1", "h2", "h3", "h4", "hr", "i", "img",
        "kbd", "li", "ol", "p", "picture", "source", "strong", "sub", "summary", "sup", "table",
        "tbody", "td", "th", "thead", "tr", "tt", "ul",
    ];
    let through = |text: &str, end: &str| text.find(end).map(|at| at + end.len());
    let mut kept = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(['<', '`']) {
        kept.push_str(&rest[..at]);
        rest = &rest[at..];
        let ticks = rest.len() - rest.trim_start_matches('`').len();
        if ticks > 0 {
            let (mark, code) = rest.split_at(ticks);
            // Only a block goes on past its line.
            let code = if ticks < 3 { code.lines().next().unwrap_or_default() } else { code };
            let end = ticks + through(code, mark).unwrap_or(0);
            kept.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        let name = rest[1..].trim_start_matches('/').split([' ', '\n', '/', '>']).next();
        let end = match name {
            _ if rest.starts_with("<!--") => through(rest, "-->"),
            Some(name) if TAGS.contains(&name) => through(rest, ">"),
            _ => None,
        };
        match end {
            None => kept.push('<'),
            Some(_) if name == Some("br") => kept.push(' '),
            Some(_) => {}
        }
        rest = &rest[end.unwrap_or(1)..];
    }
    kept + rest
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

/// A line with its commits, pull requests, and issues as GitHub shows them.
fn shortened(line: &str, home: &str) -> String {
    let mut out = String::new();
    for word in line.split_inclusive([' ', '(', '[']) {
        let end = word.find(|c: char| !c.is_alphanumeric()).unwrap_or(word.len());
        if end == 40 {
            out += short(&word[..end]);
            out += &word[end..];
        } else if let Some((repo, number, rest)) = issue(word) {
            let is_own = format!("{home}/").starts_with(&format!("{GITHUB}{repo}/"));
            out += &[if is_own { "" } else { repo }, "#", number, rest].concat();
        } else {
            out += word;
        }
    }
    out
}

/// The repo and number in the address of an issue or a pull request, and what
/// follows it. None for one that goes on to a comment or a file.
fn issue(word: &str) -> Option<(&str, &str, &str)> {
    let path = word.strip_prefix(GITHUB)?;
    let (repo, rest) = path.split_once("/pull/").or_else(|| path.split_once("/issues/"))?;
    let after = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    let number = &rest[..rest.len() - after.len()];
    (!number.is_empty() && !after.starts_with(['/', '#', '?'])).then_some((repo, number, after))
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
    let is_bullet = matches!(marker, "-" | "*" | "+" | "•");
    let mut start = " ".repeat(line.len() - text.len());
    let mut words = text;
    if is_bullet || is_number {
        start = format!("{start}{} ", if is_bullet { "•" } else { marker });
        words = text[marker.len()..].trim_start();
    }
    let indent = start.chars().count();
    let mut line = Span::styled(start, style).into();
    add_marked(&mut line, words, style);
    wrap(line, indent, width)
}

/// Adds text to a line without the marks around code and bold text.
fn add_marked(line: &mut Line, mut text: &str, style: Style) {
    while !text.is_empty() {
        // Only the escapes common in notes, as `\*` in plain text can be meant.
        let escaped = text.strip_prefix('\\').filter(|rest| rest.starts_with(['[', ']', '_']));
        text = escaped.unwrap_or(text);
        let between = |mark| {
            let (words, rest) = text.strip_prefix(mark)?.split_once(mark)?;
            (!words.is_empty() && words.trim() == words).then_some((words, rest))
        };
        if let Some((code, rest)) = between("`") {
            add(line, code, style.cyan());
            text = rest;
        } else if let Some((words, rest)) = between("**") {
            add_marked(line, words, style.bold());
            text = rest;
        } else {
            let (letter, rest) = text.split_at(text.ceil_char_boundary(1));
            add(line, letter, style);
            text = rest;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str, width: usize) -> Vec<String> {
        lines(text, "", width).iter().map(|line| line.to_string().trim_end().to_string()).collect()
    }

    #[test]
    fn headings_have_one_gap_above_and_none_below() {
        let text = "# 1.2\n\n## Fixed\n\n- a\n## Added\n- b\n\n\n# 1.1\n\n- c\n";
        assert_eq!(read(text, 80), ["1.2", "Fixed", "• a", "", "Added", "• b", "", "1.1", "• c"]);
    }

    #[test]
    fn html_is_left_out_but_not_code_or_a_name_in_angle_brackets() {
        let text = "<!-- Release notes generated using\n.github/release.yml -->\n\
                    <summary>Map <leader>ff<br/>to `<a>`</summary>\n\
                    <img width=\"891\" alt=\"image\"\nsrc=\"https://a.b/c\" />\n\
                    ```html\n<img src=\"d\">\n```\n<!-- not closed";
        let kept = ["Map <leader>ff to <a>", "", "<img src=\"d\">", "<!-- not closed"];
        assert_eq!(read(text, 80), kept);
    }

    #[test]
    fn links_are_cut_to_their_words() {
        let line =
            "* fix it ([#12](https://a.b/12)) in [`x`](https://a.b), see f[0](a b) and ![](c)";
        assert_eq!(without_addresses(line), "* fix it (#12) in `x`, see f[0](a b) and ");
    }

    #[test]
    fn commits_and_pull_requests_read_as_they_do_on_github() {
        let drawn = |line| lines(line, "https://github.com/sharkdp/fd/releases", 90)[0].to_string();
        for (line, expected) in [
            ("* Fix by @a in https://github.com/sharkdp/fd/pull/12", "• Fix by @a in #12"),
            ("(https://github.com/rust-lang/rust/issues/3).", "(rust-lang/rust#3)."),
            ("see https://github.com/sharkdp/fd-find/pull/4, too", "see sharkdp/fd-find#4, too"),
            ("- 320ddbe98865ead8df01936bdd0b46cb8707b3ea Fix", "• 320ddbe Fix"),
        ] {
            assert_eq!(drawn(line), expected);
        }
        for whole in [
            "https://github.com/sharkdp/fd/pull/12#issuecomment-6614402698",
            "https://github.com/sharkdp/fd/compare/v10.3.0...v10.4.0",
            "https://github.com/sharkdp/fd/issues/new",
            "1c01b578b5bd3f23b7de5a4b41936cde20fb16ff16a03e63266317ac1eb821e0  fd.tar.gz",
        ] {
            assert_eq!(drawn(whole), whole);
        }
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
    fn code_and_bold_text_lose_their_marks_and_keep_their_style_when_wrapped() {
        let lines = lines("use `git push` or **not**", "", 8);
        let spans: Vec<_> = lines.iter().flat_map(|line| &line.spans).collect();
        for styled in ["git ".cyan(), "push".cyan(), "not".bold()] {
            assert!(spans.contains(&&styled), "{styled:?} is not in {spans:?}");
        }
        assert_eq!(read("\\[ruff\\] a\\_b", 80), ["[ruff] a_b"]);
        let odd = "`git' or `hg', a ** b ** c, \\*, and **/x";
        assert_eq!(read(odd, 80), [odd]);
    }
}
