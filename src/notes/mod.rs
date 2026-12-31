//! What a project says changed between two versions.

mod breaking;
mod changelog;
mod github;
mod version;

use std::cmp::Reverse;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::thread;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::config::{Config, Tool};
use crate::history::Change;
use crate::text::clean;
use crate::{paths, shell, versions};
pub use breaking::is_breaking;
pub use changelog::is_fence;
use github::{Release, Repo};
use version::{Version, prefix};

const MAX_LENGTH: usize = 60_000;
/// Fewer letters than this in a release says no more than where to look.
const TOO_FEW: usize = 80;
/// With this many in the releases, a changelog is not worth another request.
const ENOUGH: usize = 1000;
const NEWEST: usize = 10;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Notes {
    pub text: String,
    /// Where to read them in a browser.
    pub url: String,
    pub is_breaking: bool,
}

/// The notes kept from last time.
pub fn kept(config: &Config, change: &Change) -> Option<Notes> {
    let file = cache_file(config.tool(&change.tool)?, change);
    serde_json::from_str(&fs::read_to_string(file).ok()?).ok()
}

/// The same, or else found and kept.
pub fn fetch(config: &Config, change: &Change) -> Result<Notes> {
    if let Some(notes) = kept(config, change) {
        return Ok(notes);
    }
    let tool = config.tool(&change.tool);
    let tool = tool.with_context(|| format!("[{}] is no longer in the config", change.tool))?;
    let notes = find(tool, change)?;
    let file = cache_file(tool, change);
    let folder = file.parent().unwrap_or(&file);
    // Without a cache it is only slower.
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&file, serde_json::to_string(&notes).unwrap_or_default()));
    Ok(notes)
}

/// Named for everything the notes depend on, so changing where the config finds
/// them, or this program, fetches them again.
fn cache_file(tool: &Tool, change: &Change) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    let name = &change.name;
    let config = (tool.source(name), tool.changelog(name));
    (&change.tool, &change.old, &change.new, config, env!("CARGO_PKG_VERSION")).hash(&mut hasher);
    let file = format!("{}-{:016x}.json", name.replace('/', "-"), hasher.finish());
    paths::cache_dir().join("notes").join(file)
}

fn find(tool: &Tool, change: &Change) -> Result<Notes> {
    let new = change.new.as_deref().context("removed, so there is nothing to read")?;
    let (text, url) = match versions::clone(tool, &change.name) {
        Some(clone) => from_clone(&clone, change, new)?,
        None => from_project(tool, change, new)?,
    };
    let mut text = clean(&text);
    let is_breaking = text.lines().any(is_breaking);
    if text.trim().is_empty() {
        bail!("{url} says nothing about this");
    }
    if text.len() > MAX_LENGTH {
        text.truncate(text.floor_char_boundary(MAX_LENGTH));
        text.push_str("\n[cut here]");
    }
    Ok(Notes { text, url, is_breaking })
}

fn from_clone(clone: &Path, change: &Change, new: &str) -> Result<(String, String)> {
    // With nothing before it, the newest commit alone.
    let range = change.old.as_ref().map_or(format!("{new}^!"), |old| format!("{old}..{new}"));
    let text = shell::git(clone, &["log", "--format=%s", &range])?;
    // One made here has no remote.
    let remote = shell::git(clone, &["ls-remote", "--get-url"])
        .unwrap_or_else(|_| clone.display().to_string());
    let url = match (Repo::mentioned_in(&remote, &change.name), &change.old) {
        (Some(repo), Some(old)) => repo.compare_url(old, new),
        (Some(repo), None) => repo.url(),
        (None, _) => web_address(remote.trim()),
    };
    Ok((text, url))
}

/// Where a browser finds a remote, without any user or token in its address.
fn web_address(remote: &str) -> String {
    match remote.split_once('@') {
        Some((user, rest)) if user.contains("://") => format!("https://{rest}"),
        Some((user, rest)) if !user.contains('/') => {
            format!("https://{}", rest.replacen(':', "/", 1))
        }
        _ => remote.to_string(),
    }
}

fn from_project(tool: &Tool, change: &Change, installed: &str) -> Result<(String, String)> {
    let new = &Version::parse(installed);
    let old = change.old.as_deref().map(Version::parse);
    if old.as_ref().is_some_and(|old| old >= new) {
        bail!("this is not a newer version, so there is nothing new to read");
    }
    let repo = repo(tool, &change.name)?;
    let changelog = tool.changelog(&change.name);
    let (tags, newest) = thread::scope(|scope| {
        let newest = scope.spawn(|| match changelog {
            Some(_) => Ok(Vec::new()),
            None => repo.releases(NEWEST),
        });
        (repo.tags(), newest.join().expect("no panic"))
    });
    let tags = tags?;
    let (old_tag, new_tag) = ends(&tags, &change.name, old.as_ref(), installed)
        .with_context(|| format!("{} has no tag for {installed}", repo.url()))?;
    let old = &old.or_else(|| old_tag.map(Version::parse)).unwrap_or_default();

    if let Some(path) = changelog {
        let path = path.replace("{version}", &new_tag[prefix(new_tag).len()..]);
        let (text, url) = repo.file(new_tag, &path)?;
        // One that covers a single version has nothing to cut.
        let text = changelog::between(&text, old, new).unwrap_or(text);
        return Ok((text, url));
    }

    // A hundred only where ten fall short, since each lists all its files, and a
    // hundred can be many megabytes.
    let mut releases = newest?;
    let reaches_back = releases.iter().any(|release| Some(&*release.tag_name) == old_tag);
    if releases.len() == NEWEST && !reaches_back {
        releases = repo.releases(100)?;
    }
    releases.retain(|release| is_passed(release, old, new_tag, new));
    let section = |release: &Release| {
        let (tag, body) = (&release.tag_name, body(release).trim());
        let is_titled = changelog::is_titled(body, &Version::parse(tag));
        if is_titled { format!("{body}\n\n") } else { format!("# {tag}\n\n{body}\n\n") }
    };
    let mut text: String = releases.iter().filter(|r| letters(body(r)) > 0).map(section).collect();
    let mut url = format!("{}/releases", repo.url());
    let said = letters(&text);
    if said >= ENOUGH {
        return Ok((text, url));
    }
    match from_changelog(&repo, new_tag, old, new) {
        Ok(Some((text, url))) if letters(&text) > said => return Ok((text, url)),
        Err(error) if said == 0 => return Err(error),
        _ => {}
    }
    if let Some(old_tag) = old_tag
        && releases.iter().all(|release| letters(body(release)) < TOO_FEW)
    {
        text += &repo.commits(old_tag, new_tag)?.join("\n");
        url = repo.compare_url(old_tag, new_tag);
    }
    Ok((text, url))
}

fn from_changelog(
    repo: &Repo,
    tag: &str,
    old: &Version,
    new: &Version,
) -> Result<Option<(String, String)>> {
    for file in repo.files(tag)?.iter().filter(|file| changelog::is_changelog(file)) {
        let (text, url) = repo.file(tag, file)?;
        if let Some(text) = changelog::between(&text, old, new) {
            return Ok(Some((text, url)));
        }
    }
    Ok(None)
}

/// The tags to compare: the last at or before `old`, or before the installed
/// version where there is no `old`, and the installed version's own.
fn ends<'a>(
    tags: &'a [String],
    package: &str,
    old: Option<&Version>,
    installed: &str,
) -> Option<(Option<&'a str>, &'a str)> {
    let new = &Version::parse(installed);
    let at_new = tags.iter().filter(|tag| &Version::parse(tag) == new);
    // A repo with many packages puts each one's name in its tags.
    let new_tag = at_new
        .min_by_key(|tag| (!prefix(tag).contains(package), !tag.ends_with(installed), tag.len()))?;
    let own = tags.iter().filter(|tag| prefix(tag) == prefix(new_tag));
    // The shortest, since 1.2.0-rc.1 reads as 1.2.0 too.
    let old_tag = own
        .map(|tag| (Version::parse(tag), Reverse(tag.len()), tag.as_str()))
        .filter(|(version, ..)| old.map_or(version < new, |old| version <= old))
        .max();
    Some((old_tag.map(|(.., tag)| tag), new_tag))
}

/// Whether a release is one that the change went through.
fn is_passed(release: &Release, old: &Version, new_tag: &str, new: &Version) -> bool {
    let version = Version::parse(&release.tag_name);
    let is_between = !release.prerelease
        && prefix(&release.tag_name) == prefix(new_tag)
        && version > *old
        && version < *new;
    is_between || release.tag_name == new_tag
}

fn repo(tool: &Tool, package: &str) -> Result<Repo> {
    let source = tool.source(package).with_context(|| {
        format!("[{}] has no `source` to say where its release notes are", tool.name)
    })?;
    let source = shell::fill(source, package)?;
    let is_address =
        |text: &str| text.starts_with("https://") && !text.contains(char::is_whitespace);
    let found = if is_address(&source) {
        source.clone()
    } else {
        shell::capture(&mut shell::shell(&source))?.trim().to_string()
    };
    let repo = match Repo::mentioned_in(&found, package) {
        None if is_address(&found) => Repo::mentioned_in(&github::get(&found)?, package),
        repo => repo,
    };
    repo.with_context(|| format!("`{source}` leads to no GitHub repo"))
}

fn body(release: &Release) -> &str {
    release.body.as_deref().unwrap_or_default()
}

/// How many letters a text has, leaving out its links.
fn letters(text: &str) -> usize {
    text.split_whitespace()
        .filter(|word| !word.contains("://"))
        .map(|word| word.chars().filter(|c| c.is_alphabetic()).count())
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ends found among a repo's tags, and the releases between them.
    fn passed<'a>(
        tags: &[&'a str],
        package: &str,
        old: &str,
        new: &str,
    ) -> (Option<String>, Vec<&'a str>) {
        let all: Vec<String> = tags.iter().map(ToString::to_string).collect();
        let old = (!old.is_empty()).then(|| Version::parse(old));
        let (old_tag, new_tag) = ends(&all, package, old.as_ref(), new).unwrap();
        let new = Version::parse(new);
        let old = old.or_else(|| old_tag.map(Version::parse)).unwrap_or_default();
        let release = |tag: &str| Release {
            tag_name: tag.into(),
            body: None,
            prerelease: tag.contains("beta") || tag.contains("rc"),
        };
        let is_passed = |tag: &&str| is_passed(&release(tag), &old, new_tag, &new);
        (old_tag.map(Into::into), tags.iter().copied().filter(is_passed).collect())
    }

    #[test]
    fn every_release_passed_through_counts_and_no_other() {
        let atuin = ["v18.29.0", "v18.30.0-beta.1", "v18.30.0", "v18.30.1", "v18.31.0"];
        let (old, between) = passed(&atuin, "atuin", "18.29.0", "18.31.0");
        assert_eq!(old.unwrap(), "v18.29.0");
        assert_eq!(between, ["v18.30.0", "v18.30.1", "v18.31.0"]);
        let installed = (Some("v18.29.0".to_string()), vec!["v18.30.0"]);
        assert_eq!(passed(&atuin, "atuin", "", "18.30.0"), installed);
        assert_eq!(passed(&atuin, "atuin", "", "18.29.0"), (None, vec!["v18.29.0"]));
        let node = ["v26.0.0", "v27.0.0-alpha.0", "v27.0.0-alpha.1"];
        assert_eq!(passed(&node, "node", "26.0.0", "27.0.0-alpha.1").1, ["v27.0.0-alpha.1"]);
        let tmux = ["3.7c", "3.8", "3.8a", "3.8b", "3.9-rc"];
        assert_eq!(passed(&tmux, "tmux", "3.8", "3.8b").1, ["3.8a", "3.8b"]);
        assert_eq!(passed(&atuin, "atuin", "18.30.0", "18.31.0").0.unwrap(), "v18.30.0");
    }

    #[test]
    fn a_remote_becomes_an_address_for_a_browser() {
        assert_eq!(web_address("git@a.org:owner/repo.git"), "https://a.org/owner/repo.git");
        assert_eq!(web_address("ssh://git@a.org/owner/repo"), "https://a.org/owner/repo");
        assert_eq!(web_address("https://me:secret@a.org/repo"), "https://a.org/repo");
        assert_eq!(web_address("https://a.org/repo"), "https://a.org/repo");
        assert_eq!(web_address("/home/me/a@b/repo"), "/home/me/a@b/repo");
    }

    #[test]
    fn a_shared_repo_is_read_by_the_packages_own_tags() {
        let tags = ["cli@2.0.3", "cli@2.1.0", "core@2.0.0", "core@2.0.5", "core@2.1.0"];
        let (old, between) = passed(&tags, "core", "2.0.0", "2.1.0");
        assert_eq!(
            (old.unwrap().as_str(), between),
            ("core@2.0.0", vec!["core@2.0.5", "core@2.1.0"])
        );
    }
}
