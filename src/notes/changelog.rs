use std::cmp::Reverse;

use super::version::Version;

pub fn between(text: &str, old: &Version, new: &Version) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let line = |i: usize| lines.get(i).copied().unwrap_or_default();
    let mut is_code = false;
    let mut headings = Vec::new();
    for i in 0..lines.len() {
        is_code ^= is_fence(line(i));
        let before = i.checked_sub(1).map_or("", line);
        if !is_code
            && is_heading(before, line(i), line(i + 1))
            && let Some(version) = version(line(i))
        {
            headings.push((i, level(line(i)), version));
        }
    }
    let at = |i: usize| &headings[i].2;
    let mut passed = (0..headings.len()).filter(|&i| at(i) > old && at(i) <= new);
    let newest = passed.clone().min_by_key(|&i| Reverse(at(i)))?;
    // One level below a version's heading can still be a version, since some
    // projects write a patch release smaller. Any deeper is about something else,
    // as in "#### Python 3.10".
    let deepest = headings[newest].1 + 1;
    let is_old = |&i: &usize| headings[i].1 <= deepest && at(i) <= old;
    // The newest can come last, or after highlights from several versions.
    let before = (0..newest).rev().find(is_old).unwrap_or(0);
    let start = headings[passed.find(|i| *i >= before)?].0;
    let end = (newest..headings.len()).find(is_old).map_or(lines.len(), |i| headings[i].0);
    Some(lines[start..end].join("\n"))
}

pub fn is_titled(text: &str, version: &Version) -> bool {
    let first = text.lines().find(|line| !line.trim().is_empty()).unwrap_or_default();
    level(first) > 0 && self::version(first).as_ref() == Some(version)
}

/// A block of code can start in a bullet.
pub fn is_fence(line: &str) -> bool {
    line.trim_start_matches([' ', '\t', '-', '*']).starts_with("```")
}

/// Its level and words. An issue number can start a line too, but has no space
/// after the `#`.
pub fn heading(line: &str) -> Option<(usize, &str)> {
    let words = line.trim_start_matches('#');
    let level = line.len() - words.len();
    (level > 0).then_some((level, words.strip_prefix(' ')?))
}

fn level(line: &str) -> usize {
    heading(line).map_or(0, |(level, _)| level)
}

/// A heading with no mark has to be on its own, since a line of a wrapped
/// paragraph can name an older version too.
fn is_heading(before: &str, line: &str, after: &str) -> bool {
    const INSIDE: [char; 4] = [' ', '\t', '-', '*'];
    let is_bold = line.starts_with("**") && line.ends_with("**");
    let is_bullet = !is_bold && line.trim_start().starts_with(['-', '*']);
    let is_marked = level(line) > 0 || is_bold || is_underline(after);
    let is_alone = before.trim().is_empty()
        && (after.is_empty() || after.starts_with(INSIDE))
        && !line.starts_with(INSIDE);
    let words = before_link(line);
    (is_marked || is_alone) && !is_bullet && words.len() < 80 && !words.ends_with('.')
}

fn is_underline(line: &str) -> bool {
    let line = line.trim_end();
    line.len() > 2 && line.chars().all(|c| line.starts_with(c))
}

/// A link's address can be long, and name other versions.
fn before_link(line: &str) -> &str {
    line.split("](").next().unwrap_or(line)
}

/// The newest on a line counts, as in "CHANGES FROM 3.8a TO 3.8b".
fn version(line: &str) -> Option<Version> {
    before_link(line)
        .split_whitespace()
        // The dot after a list's number is not a version's.
        .filter(|word| word.trim_end_matches('.').contains('.') && !word.contains("://"))
        .map(Version::parse)
        .max()
        .filter(|version| !version.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(text: &str, old: &str, new: &str) -> String {
        between(text, &Version::parse(old), &Version::parse(new)).unwrap_or_default()
    }

    #[test]
    fn a_changelog_is_cut_to_the_versions_passed_through() {
        let tmux = "CHANGES FROM 3.8a TO 3.8b\n\n* Fix kill-window.\n\nCHANGES FROM 3.8 TO 3.8a\n\n\
                    * Fix a crash\n  from 3.7\n\nCHANGES FROM 3.7c TO 3.8\n\n* Old.\n";
        let newest = "CHANGES FROM 3.8a TO 3.8b\n\n* Fix kill-window.\n";
        assert_eq!(cut(tmux, "3.8a", "3.8b"), newest);
        let older = "CHANGES FROM 3.8 TO 3.8a\n\n* Fix a crash\n  from 3.7\n";
        assert_eq!(cut(tmux, "3.8", "3.8b"), format!("{newest}\n{older}"));
        assert_eq!(cut(tmux, "3.8", "3.8a"), older);
        assert_eq!(cut(tmux, "3.8b", "3.9"), "");
    }

    #[test]
    fn an_older_version_named_inside_a_section_does_not_end_it() {
        for inside in [
            "11.0.1 is a patch release that fixes a regression introduced\nin ripgrep 11.0.0 for\nlong lines",
            "```jsx\n// Input\n\n# Prettier 11.0.0\n\n```",
            "### 1. Raw mode",
            "#### Python 3.10 support",
            "Merged:\n#1234 fixes a crash from 11.0.0",
            "- Restore what 11.0.0 did\n---",
            "**Note:** 11.0.0 users must migrate",
        ] {
            let text = format!("## 11.0.1\n\n{inside}\n\n* fix\n\n## 11.0.0\n\n* old\n");
            let expected = format!("## 11.0.1\n\n{inside}\n\n* fix\n");
            assert_eq!(cut(&text, "11.0.0", "11.0.1"), expected);
        }
    }

    #[test]
    fn headings_are_read_in_other_common_styles() {
        let rst = "=========\nCHANGELOG\n=========\n\n2.44.11\n=======\n\n* api-change: a\n\n\
                   2.44.10\n=======\n\n* api-change: b\n";
        assert_eq!(cut(rst, "2.44.10", "2.44.11"), "2.44.11\n=======\n\n* api-change: a\n");
        let release_please = "# Changelog\n\n\
             ## [2.2.0](https://github.com/a/b/compare/v2.1.1...v2.2.0) (2026-12-30)\n\n* new\n\n\
             ## [2.1.1](https://github.com/a/b/compare/v2.1.0...v2.1.1) (2026-12-30)\n\n* old\n";
        assert!(cut(release_please, "2.1.1", "2.2.0").ends_with("(2026-12-30)\n\n* new\n"));
        let long = format!("https://github.com/AstroNvim/{}", "a".repeat(40));
        let linked = format!("## [7.1.3]({long}) (2026.12.15)\n\n* new\n\n## [7.1.2]({long})\n");
        assert!(cut(&linked, "7.1.2", "7.1.3").ends_with("(2026.12.15)\n\n* new\n"));
        for (new, old) in [
            ("**9.1**", "**9.0**"),
            ("version 9.1:", "version 9.0:"),
            ("What's new in 9.1\n^^^^^^^^^^^^^^^^^", "What's new in 9.0\n^^^^^^^^^^^^^^^^^"),
            (
                "*************\n 9.1 (2026)\n*************",
                "*************\n 9.0 (2025)\n*************",
            ),
        ] {
            let text = format!("{new}\n\n- new\n\n{old}\n\n- old\n");
            let section = cut(&text, "9.0", "9.1");
            assert!(section.contains("- new") && !section.contains("- old"), "{new}: {section}");
        }
        let neovim = "Notable changes in Nvim 0.13    *news*\n\n\
                      For changes in the previous release, see |news-0.12|.\n\nBREAKING CHANGES\n";
        assert!(cut(neovim, "0.12.7", "0.13.0").ends_with("BREAKING CHANGES"));
    }

    #[test]
    fn highlights_before_the_entries_are_passed_over() {
        let kitty = "Docks [0.50]\n~~~~~~~~~~~~\n\nShaders [0.49]\n~~~~~~~~~~~~~~\n\n\
                     0.51.1 [2026-11-23]\n~~~~~~~~~~~~~~~~~~~\n\n- new\n\n\
                     0.49.2 [2026-10-01]\n~~~~~~~~~~~~~~~~~~~\n\n- old\n";
        let expected = "0.51.1 [2026-11-23]\n~~~~~~~~~~~~~~~~~~~\n\n- new\n";
        assert_eq!(cut(kitty, "0.49.2", "0.51.1"), expected);
        let oldest_first = "# 1.1\n\n- a\n\n# 1.2\n\n- b\n\n# 1.3\n\n- c\n";
        assert_eq!(cut(oldest_first, "1.1", "1.3"), "# 1.2\n\n- b\n\n# 1.3\n\n- c");
    }

    #[test]
    fn a_release_that_opens_with_its_own_version_is_titled() {
        for (tag, first) in [
            ("v0.27.0", "# v0.27.0"),
            ("@biomejs/biome@2.6.12", "## 2.6.12"),
            ("v1.12.8", "## dbt-core 1.12.8 - December 02, 2026"),
            ("v1.28.0", "## [1.28.0](https://a.b/compare/v1.27.0...v1.28.0) (2026-12-06)"),
        ] {
            assert!(is_titled(&format!("\n{first}\n\n- a"), &Version::parse(tag)), "{first}");
        }
        for first in ["## What's Changed", "## Since v0.26.0", "v0.27.0 is a small release"] {
            assert!(!is_titled(first, &Version::parse("v0.27.0")), "{first}");
        }
    }
}
