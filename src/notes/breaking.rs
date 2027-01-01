pub fn is_breaking(line: &str) -> bool {
    let plain = line.to_lowercase().replace(['*', '_', '`'], "");
    let is_announced = |(at, word): (usize, &str)| {
        let (before, after) = (&plain[..at], &plain[at + word.len()..]);
        let opens = after.starts_with([':', ')', ']', ',', '/']) || after.starts_with(" change");
        (opens || line.starts_with('#')) && !is_denied(before)
    };
    let words = ["breaking", "incompatible", "incompatibilities"];
    is_breaking_commit(line) || words.iter().any(|word| plain.match_indices(word).any(is_announced))
}

/// As a conventional commit marks one: "feat(icons)!: new set".
fn is_breaking_commit(line: &str) -> bool {
    let kind = line.split_once("!: ").and_then(|(before, _)| before.split(' ').next_back());
    let kind = kind.and_then(|kind| kind.split('(').next()).unwrap_or_default();
    !kind.is_empty() && kind.chars().all(|c| c.is_ascii_lowercase())
}

fn is_denied(before: &str) -> bool {
    before.ends_with("non-")
        || before
            .split_whitespace()
            .rev()
            .take(3)
            .any(|word| matches!(word, "avoid" | "isn't" | "no" | "not" | "without" | "zero"))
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
            "Backward-incompatible changes:",
            "**API Changes (Backward Incompatible)**",
            "## Backward incompatibilities",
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
            "**API Changes (Backward Compatible)**",
            "Fixed a crash when two extensions are incompatible",
        ] {
            assert!(!is_breaking(line), "{line}");
        }
    }
}
