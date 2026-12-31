//! Finding a version range in a project's changelog file.

use super::version::Version;

/// Whether a file at the top of a repo looks like its changelog.
pub fn is_changelog(file: &str) -> bool {
    let stem = file.split('.').next().unwrap_or_default().to_lowercase().replace(['-', '_'], "");
    matches!(
        stem.as_str(),
        "changes" | "changelog" | "history" | "news" | "relnotes" | "releasenotes" | "releases"
    )
}

/// What a changelog with its newest version first says after `old`, up to and
/// including `new`, or about `new` alone with no `old`. None where no heading
/// names a version in that range.
pub fn between(text: &str, old: Option<&Version>, new: &Version) -> Option<String> {
    let mut taken = Vec::new();
    for line in text.lines() {
        match heading(line) {
            Some(named) if old.map_or(&named < new, |old| &named <= old) => break,
            Some(named) if &named <= new => taken.push(line),
            _ if !taken.is_empty() => taken.push(line),
            _ => {}
        }
    }
    (!taken.is_empty()).then(|| taken.join("\n"))
}

/// The version a heading names: a short line that is no bullet, no continuation
/// of one, and no sentence. The newest on it counts, as in "CHANGES FROM 3.8a TO
/// 3.8b".
fn heading(line: &str) -> Option<Version> {
    if line.len() >= 80 || line.starts_with([' ', '\t', '-', '*']) || line.ends_with('.') {
        return None;
    }
    // A Markdown link's address can hold the previous version too.
    let line = line.split("](").next().unwrap_or(line);
    line.split_whitespace()
        .filter(|word| word.contains('.') && !word.contains("://"))
        .map(Version::parse)
        .max()
        .filter(|version| !version.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(text: &str, old: &str, new: &str) -> String {
        let old = (!old.is_empty()).then(|| Version::parse(old));
        between(text, old.as_ref(), &Version::parse(new)).unwrap_or_default()
    }

    #[test]
    fn a_changelog_is_cut_to_the_versions_passed_through() {
        let tmux = "CHANGES FROM 3.8a TO 3.8b\n\n* Fix kill-window.\n\nCHANGES FROM 3.8 TO 3.8a\n\n\
                    * Fix a crash\n  from 3.7\n\nCHANGES FROM 3.7c TO 3.8\n\n* Old.\n";
        let newest = "CHANGES FROM 3.8a TO 3.8b\n\n* Fix kill-window.\n";
        assert_eq!(cut(tmux, "3.8a", "3.8b"), newest);
        assert_eq!(cut(tmux, "", "3.8b"), newest);
        let older = "CHANGES FROM 3.8 TO 3.8a\n\n* Fix a crash\n  from 3.7\n";
        assert_eq!(cut(tmux, "3.8", "3.8b"), format!("{newest}\n{older}"));
        assert_eq!(cut(tmux, "3.8", "3.8a"), older);
        assert_eq!(cut(tmux, "3.8b", "3.9"), "");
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
}
