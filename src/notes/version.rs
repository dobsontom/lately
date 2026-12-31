//! Comparing versions across the ways projects write them.

/// A version's numbers, from an installed version or from a tag such as v1.2.3,
/// jq-1.8.1, or curl-8_17_0. A single letter at the end counts as one more, as
/// in tmux's 3.8b, and trailing zeros are dropped, since 1.2 and 1.2.0 are one
/// version.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(Vec<u64>);

impl Version {
    pub fn parse(text: &str) -> Version {
        // Debian puts an epoch before a colon.
        let text = text.rsplit(':').next().unwrap_or_default();
        let mut rest = &text[start(text)..];
        // With no dot anywhere, dashes and underscores part the numbers.
        // Otherwise they open a suffix, such as Homebrew's _1 for a rebuild.
        let separators: &[char] = if rest.contains('.') { &['.'] } else { &['-', '_'] };
        let mut parts = Vec::new();
        loop {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            let Ok(number) = rest[..digits].parse() else {
                break;
            };
            parts.push(number);
            rest = &rest[digits..];
            if let [letter @ b'a'..=b'z'] = rest.as_bytes() {
                parts.push(u64::from(letter - b'a') + 1);
                break;
            }
            let Some(next) = rest.strip_prefix(separators) else {
                break;
            };
            rest = next;
        }
        while parts.last() == Some(&0) {
            parts.pop();
        }
        Version(parts)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Where the version starts: at the first number a dot follows, since a name
/// before it can have digits of its own, or else at the first number.
fn start(text: &str) -> usize {
    let bytes = text.as_bytes();
    let numbers = || {
        (0..bytes.len())
            .filter(|&i| bytes[i].is_ascii_digit() && (i == 0 || !bytes[i - 1].is_ascii_digit()))
    };
    let dotted = numbers()
        .find(|&i| text[i..].trim_start_matches(|c: char| c.is_ascii_digit()).starts_with('.'));
    dotted.or_else(|| numbers().next()).unwrap_or(text.len())
}

/// A tag's text before its version, which tells apart the packages of one repo.
pub fn prefix(tag: &str) -> &str {
    &tag[..start(tag)]
}

pub fn is_prerelease(tag: &str) -> bool {
    const WORDS: [&str; 8] = ["alpha", "beta", "canary", "dev", "nightly", "pre", "preview", "rc"];
    let version = tag[start(tag)..].to_lowercase();
    let is_word = |word: &str| WORDS.contains(&word);
    // Python's 1.2.0b1, where a letter with no number after it is a release.
    let python = version
        .as_bytes()
        .windows(3)
        .any(|w| w[0].is_ascii_digit() && matches!(w[1], b'a' | b'b') && w[2].is_ascii_digit());
    python || version.split(|c: char| !c.is_ascii_alphabetic()).any(is_word)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_same(left: &str, right: &str) {
        assert_eq!(Version::parse(left), Version::parse(right), "{left} and {right}");
    }

    #[test]
    fn an_installed_version_matches_its_tag() {
        assert_same("1.8.1_2", "jq-1.8.1");
        assert_same("8.17.0", "curl-8_17_0");
        assert_same("2:9.1.0016-1ubuntu7", "v9.1.0016");
        assert_same("2026-12-14", "2026-12-14");
        assert_same("0.50.16", "k9s-v0.50.16");
        assert_same("0.23.0", "v0.23");
        assert_same("20261106", "v20261106");
    }

    #[test]
    fn versions_sort_by_number_and_then_by_letter() {
        let sorted = ["3.7c", "3.8", "3.8a", "3.8b", "3.9", "3.10"];
        assert!(sorted.is_sorted_by(|a, b| Version::parse(a) < Version::parse(b)));
        assert!(Version::parse("2026-11-30") < Version::parse("2026-12-14"));
    }

    #[test]
    fn prereleases_are_told_from_lettered_releases() {
        for tag in ["3.9-rc", "v1.0.0-beta.2", "1.2.0b1", "v0.13.0-dev", "2.0.0-rc.1"] {
            assert!(is_prerelease(tag), "{tag}");
        }
        for tag in ["3.8b", "v1.2.3", "prettier@3.8.0", "devcontainer-1.0.0"] {
            assert!(!is_prerelease(tag), "{tag}");
        }
    }
}
