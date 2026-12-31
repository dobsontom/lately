//! Telling the lines that announce a breaking change from those that only use
//! the words.

pub fn is_breaking(line: &str) -> bool {
    let plain = line.to_lowercase().replace(['*', '_', '`'], "");
    let opening = plain.trim_start_matches([' ', '-', '•']);
    let is_heading = line.starts_with('#');
    is_breaking_commit(line)
        || opening.starts_with("breaking:")
        || (is_heading && plain.split_whitespace().any(|word| word == "breaking"))
        || plain.contains("(breaking")
        || plain.contains("[breaking")
        || plain.split("breaking change").collect::<Vec<_>>().windows(2).any(|w| !is_denied(w[0]))
}

/// A conventional commit's exclamation mark, as in "feat(icons)!: new set".
fn is_breaking_commit(line: &str) -> bool {
    let kind = line.split_once("!: ").and_then(|(before, _)| before.split(' ').next_back());
    let kind = kind.and_then(|kind| kind.split('(').next()).unwrap_or_default();
    !kind.is_empty() && kind.chars().all(|c| c.is_ascii_lowercase())
}

/// Whether what comes before "breaking change" says there is none.
fn is_denied(before: &str) -> bool {
    before.ends_with("non-")
        || before
            .split_whitespace()
            .rev()
            .take(3)
            .any(|word| matches!(word, "no" | "not" | "without" | "zero" | "avoid" | "isn't"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announcements_are_told_from_mentions() {
        for line in [
            "feat(icons)!: change default icons",
            "* refactor!: drop the old config by @someone",
            "1a2b3c4 fix(api)!: return an error",
            "## Breaking changes",
            "### Breaking API Changes",
            "BREAKING CHANGE: the `x` flag is gone",
            "- **Breaking:** plugins load later",
            "### Changed (breaking)",
            "* [**breaking**] rename `sync`",
            "There are not many breaking changes, but one breaking change is this:",
        ] {
            assert!(is_breaking(line), "{line}");
        }
        for line in [
            "fix: stop shouting! at people",
            "Thanks to everyone who helped! Read on: https://a.b",
            "Say hello to v2.0!: a look at what is new",
            "### Line breaks",
            "There are no known breaking changes in this release",
            "This is not a breaking change",
            "a non-breaking change to the API",
            "fix(css): break-inside is no longer breaking",
        ] {
            assert!(!is_breaking(line), "{line}");
        }
    }
}
