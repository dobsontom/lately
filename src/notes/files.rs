use super::version::Version;

/// The likeliest first.
pub fn changelogs<'a>(files: &'a [String], package: &str) -> Vec<&'a str> {
    let place = |file: &'a String| {
        let (folders, name) = file.rsplit_once('/').unwrap_or(("", file));
        let is_own = plain(folders) == plain(package);
        let is_near = is_own || folders.is_empty() || folders.starts_with("doc");
        (is_near && is_named_for_changes(stem(name)?.split('.').next()?))
            .then(|| (!is_own, file.matches('/').count(), file.as_str()))
    };
    let mut found: Vec<_> = files.iter().filter_map(place).collect();
    found.sort_unstable();
    found.into_iter().map(|(.., file)| file).collect()
}

/// Newest first, for a project that writes one file for each version, such as
/// "Documentation/RelNotes/2.55.0.adoc", or for each series of them.
pub fn for_each_version<'a>(
    files: &'a [String],
    old: &Version,
    new: &Version,
) -> Vec<(Version, &'a str)> {
    let version = |file: &'a String| {
        let (folders, name) = file.rsplit_once('/')?;
        let is_one = is_named_for_changes(folders) || plain(folders) == "release";
        Some((Version::parse(stem(name).filter(|_| is_one)?), file.as_str()))
    };
    let mut found: Vec<_> = files
        .iter()
        .filter_map(version)
        .filter(|(version, _)| version > old && version <= new || new.is_part_of(version))
        .collect();
    found.sort_by(|a, b| b.cmp(a));
    found
}

fn is_named_for_changes(path: &str) -> bool {
    matches!(
        plain(path).as_str(),
        "changelog"
            | "changes"
            | "history"
            | "news"
            | "releasenotes"
            | "releases"
            | "relnotes"
            | "versionhistory"
            | "whatsnew"
    )
}

/// Only for text, since code can be named for its history, and data for a version.
/// NASM keeps its changelog in a "src" file.
fn stem(name: &str) -> Option<&str> {
    const TEXT: [&str; 7] = ["adoc", "markdown", "md", "mdx", "rst", "src", "txt"];
    let Some((stem, kind)) = name.rsplit_once('.') else { return Some(name) };
    TEXT.contains(&&*kind.to_lowercase()).then_some(stem)
}

/// A package's folder, repo, and tags can each spell its name differently.
pub fn plain(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or_default();
    name.to_lowercase().replace(['-', '_', '.'], "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(files: &[&str]) -> Vec<String> {
        files.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_packages_own_changelog_comes_before_the_repos_and_its_docs() {
        let files = paths(&[
            "CHANGELOG.md",
            "docs/api/history.md",
            "docs/whats-new.rst",
            "packages/confirm/CHANGELOG.md",
            "packages/confirm/history.ts",
            "packages/select/CHANGELOG.md",
            "src/history.md",
        ]);
        let expected = [
            "packages/confirm/CHANGELOG.md",
            "CHANGELOG.md",
            "docs/whats-new.rst",
            "docs/api/history.md",
        ];
        assert_eq!(changelogs(&files, "@inquirer/confirm"), expected);
    }

    #[test]
    fn a_file_for_each_version_is_read_for_those_passed_through() {
        let found = |files: &[&str], old: &str, new: &str| -> Vec<String> {
            let files = paths(files);
            let found = for_each_version(&files, &Version::parse(old), &Version::parse(new));
            found.into_iter().map(|(_, file)| file.to_string()).collect()
        };
        let git = [
            "Documentation/RelNotes/2.54.0.adoc",
            "Documentation/RelNotes/2.55.0.adoc",
            "Documentation/RelNotes/2.55.1.adoc",
            "Documentation/RelNotes/2.55.1.json",
            "Documentation/RelNotes/2.56.0.adoc",
            "t/2.55.1.txt",
        ];
        assert_eq!(found(&git, "2.54.0", "2.55.1"), [git[2], git[1]]);
        let kubernetes = ["CHANGELOG/CHANGELOG-1.37.md", "CHANGELOG/CHANGELOG-1.38.md"];
        assert_eq!(found(&kubernetes, "1.38.0", "1.38.2"), [kubernetes[1]]);
    }
}
