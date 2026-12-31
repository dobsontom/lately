//! Finding a version range in a project's changelog file.

use super::version::Version;

/// Whether a file at the top of a repo looks like its changelog.
pub fn is_changelog(file: &str) -> bool {
    let stem = file.split('.').next().unwrap_or_default().to_lowercase().replace(['-', '_'], "");
    matches!(
        stem.as_str(),
        "changelog" | "changes" | "history" | "news" | "relnotes" | "releasenotes" | "releases"
    )
}

/// What a changelog says after `old`, up to and including `new`. None where no
/// heading names a version in that range.
pub fn between(text: &str, old: &Version, new: &Version) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let line = |i: usize| lines.get(i).copied().unwrap_or_default();
    let mut is_code = false;
    let mut start = None;
    for i in 0..lines.len() {
        is_code ^= is_fence(line(i));
        let before = i.checked_sub(1).map_or("", line);
        // One level below a version's heading can still be a version, since some
        // projects write a patch release smaller. Any deeper is about something
        // else, as in "#### Python 3.10".
        let is_part = start.is_some_and(|start| level(line(i)) > level(line(start)) + 1);
        if is_code || is_part || !is_heading(before, line(i), line(i + 1)) {
            continue;
        }
        match (version(line(i)), start) {
            (Some(named), Some(start)) if named <= *old => return Some(lines[start..i].join("\n")),
            (Some(named), None) if named > *old && named <= *new => start = Some(i),
            _ => {}
        }
    }
    Some(lines[start?..].join("\n"))
}

/// Whether a release's notes open with a heading of their own for its version.
pub fn is_titled(text: &str, version: &Version) -> bool {
    let first = text.lines().find(|line| !line.trim().is_empty()).unwrap_or_default();
    level(first) > 0 && self::version(first).as_ref() == Some(version)
}

/// Whether a line starts or ends a block of code, which can be in a bullet.
pub fn is_fence(line: &str) -> bool {
    line.trim_start_matches([' ', '\t', '-', '*']).starts_with("```")
}

fn level(line: &str) -> usize {
    line.bytes().take_while(|&byte| byte == b'#').count()
}

/// Marked as one, or a short line on its own that is no bullet and no sentence. A
/// line of a wrapped paragraph can name an older version too.
fn is_heading(before: &str, line: &str, after: &str) -> bool {
    const MARKS: [char; 6] = [' ', '\t', '-', '*', '=', '~'];
    let is_alone = before.trim().is_empty() && (after.is_empty() || after.starts_with(MARKS));
    (is_alone || level(line) > 0)
        && line.len() < 80
        && !line.starts_with(MARKS)
        && !line.ends_with('.')
}

/// The newest on a line counts, as in "CHANGES FROM 3.8a TO 3.8b".
fn version(line: &str) -> Option<Version> {
    // A Markdown link's address can hold the previous version too.
    let line = line.split("](").next().unwrap_or(line);
    line.split_whitespace()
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
        let neovim = "Notable changes in Nvim 0.13    *news*\n\n\
                      For changes in the previous release, see |news-0.12|.\n\nBREAKING CHANGES\n";
        assert!(cut(neovim, "0.12.7", "0.13.0").ends_with("BREAKING CHANGES"));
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
