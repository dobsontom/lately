//! What a project says changed between two versions.

mod breaking;
mod changelog;
mod github;
mod version;

use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::thread;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::config::Tool;
use crate::history::Change;
use crate::{paths, shell, versions};
pub use breaking::is_breaking;
use github::{Release, Repo};
use version::{Version, is_prerelease, prefix};

const MAX_LENGTH: usize = 60_000;
/// Fewer letters than this in a release says no more than where to look.
const ENOUGH: usize = 80;
const NEWEST: usize = 10;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Notes {
    pub text: String,
    /// Where to read them in a browser.
    pub url: String,
}

impl Notes {
    pub fn is_breaking(&self) -> bool {
        self.text.lines().any(is_breaking)
    }
}

/// The notes kept from last time.
pub fn kept(tool: &Tool, change: &Change) -> Option<Notes> {
    serde_json::from_str(&fs::read_to_string(cache_file(tool, change)).ok()?).ok()
}

/// The same, or else fetched and kept.
pub fn cached(tool: &Tool, change: &Change) -> Result<Notes> {
    if let Some(notes) = kept(tool, change) {
        return Ok(notes);
    }
    let notes = fetch(tool, change)?;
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

fn fetch(tool: &Tool, change: &Change) -> Result<Notes> {
    let new = change.new.as_deref().context("this was removed")?;
    let mut notes = match versions::clone(tool, &change.name) {
        Some(clone) => from_clone(&clone, change, new)?,
        None => from_project(tool, change, new)?,
    };
    if notes.text.len() > MAX_LENGTH {
        notes.text.truncate(notes.text.floor_char_boundary(MAX_LENGTH));
        notes.text.push_str("\n[cut here]");
    }
    Ok(notes)
}

fn from_clone(clone: &Path, change: &Change, new: &str) -> Result<Notes> {
    let git = |args: &[&str]| shell::git(clone, args);
    let text = match &change.old {
        Some(old) => git(&["log", "--format=%s", &format!("{old}..{new}")])?,
        None => git(&["log", "--format=%s", "-1", new])?,
    };
    let remote = git(&["remote", "get-url", "origin"])?;
    let page = Repo::mentioned_in(&remote, &change.name).map(|repo| repo.url());
    let url = match (page, &change.old) {
        (Some(page), Some(old)) => format!("{page}/compare/{old}...{new}"),
        (Some(page), None) => page,
        (None, _) => remote.trim().to_string(),
    };
    Ok(Notes { text, url })
}

fn from_project(tool: &Tool, change: &Change, installed: &str) -> Result<Notes> {
    let repo = repo(tool, &change.name)?;
    let new = Version::parse(installed);
    let old = change.old.as_deref().map(Version::parse);
    if old.as_ref().is_some_and(|old| old >= &new) {
        bail!("this is not a newer version, so there is nothing new to read");
    }
    let changelog = tool.changelog(&change.name);
    let (tags, newest) = thread::scope(|scope| {
        let newest = scope.spawn(|| match changelog {
            Some(_) => Ok(Vec::new()),
            None => repo.releases(NEWEST),
        });
        (repo.tags(), newest.join().expect("no panic"))
    });
    let tags = tags?;
    let tags = Tags::between(&tags, &change.name, old.as_ref(), &new)
        .with_context(|| format!("{} has no tag for {installed}", repo.url()))?;

    if let Some(path) = changelog {
        let path = path.replace("{version}", &tags.new[prefix(tags.new).len()..]);
        let text = repo.file(tags.new, &path)?;
        let url = format!("{}/blob/{}/{path}", repo.url(), tags.new);
        // One that covers a single version has nothing to cut.
        let text = changelog::between(&text, old.as_ref(), &new).unwrap_or(text);
        return Ok(Notes { text, url });
    }

    let releases = tags.releases(&repo, newest?)?;
    let section =
        |release: &Release| format!("# {}\n\n{}\n\n", release.tag_name, body(release).trim());
    let mut text: String = releases.iter().filter(|r| letters(body(r)) > 0).map(section).collect();
    let mut url = format!("{}/releases", repo.url());
    if !releases.iter().any(|release| letters(body(release)) >= ENOUGH) {
        if let Some(notes) = from_changelog(&repo, &tags, old.as_ref(), &new)? {
            return Ok(notes);
        }
        if let Some(old) = tags.old {
            text += &repo.commits(old, tags.new)?.join("\n");
            url = format!("{}/compare/{old}...{}", repo.url(), tags.new);
        }
    }
    if text.trim().is_empty() {
        bail!("{} says nothing about {}", repo.url(), tags.new);
    }
    Ok(Notes { text: text.replace('\r', ""), url })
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

fn from_changelog(
    repo: &Repo,
    tags: &Tags,
    old: Option<&Version>,
    new: &Version,
) -> Result<Option<Notes>> {
    for file in repo.files(tags.new)?.iter().filter(|file| changelog::is_changelog(file)) {
        if let Some(text) = changelog::between(&repo.file(tags.new, file)?, old, new) {
            let url = format!("{}/blob/{}/{file}", repo.url(), tags.new);
            return Ok(Some(Notes { text, url }));
        }
    }
    Ok(None)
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

/// A package's own tags for the versions a change went through.
#[derive(Debug, PartialEq)]
struct Tags<'a> {
    old: Option<&'a str>,
    new: &'a str,
    /// Every release after `old`, up to and including `new`.
    passed: Vec<&'a str>,
}

impl<'a> Tags<'a> {
    fn between(
        tags: &'a [String],
        package: &str,
        old: Option<&Version>,
        new: &Version,
    ) -> Option<Tags<'a>> {
        let at_new = tags.iter().filter(|tag| &Version::parse(tag) == new);
        // A repo with many packages puts each one's name in its tags.
        let new_tag = at_new.min_by_key(|tag| (!prefix(tag).contains(package), tag.len()))?;
        let mut own: Vec<(Version, &str)> = tags
            .iter()
            .filter(|tag| prefix(tag) == prefix(new_tag) && !is_prerelease(tag))
            .map(|tag| (Version::parse(tag), tag.as_str()))
            .filter(|(version, _)| version < new)
            .collect();
        own.sort();
        let from = old.map_or(own.len(), |old| own.partition_point(|(version, _)| version <= old));
        let mut passed: Vec<&str> = own[from..].iter().map(|&(_, tag)| tag).collect();
        passed.push(new_tag);
        Some(Tags { old: old.and(from.checked_sub(1)).map(|i| own[i].1), new: new_tag, passed })
    }

    fn releases(&self, repo: &Repo, newest: Vec<Release>) -> Result<Vec<Release>> {
        // Ten first, since each lists all its files, and a hundred can be many
        // megabytes.
        let mut releases = newest;
        let has = |tag: &str| releases.iter().any(|release| release.tag_name == tag);
        let reaches_old = self.old.is_some_and(has);
        if releases.len() == NEWEST && !reaches_old && !self.passed.iter().all(|tag| has(tag)) {
            releases = repo.releases(100)?;
        }
        releases.retain(|release| {
            !release.draft
                && (!release.prerelease || release.tag_name == self.new)
                && self.passed.contains(&release.tag_name.as_str())
        });
        Ok(releases)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passed(tags: &[&str], package: &str, old: &str, new: &str) -> (Option<String>, Vec<String>) {
        let tags: Vec<String> = tags.iter().map(ToString::to_string).collect();
        let old = (!old.is_empty()).then(|| Version::parse(old));
        let found = Tags::between(&tags, package, old.as_ref(), &Version::parse(new)).unwrap();
        (found.old.map(Into::into), found.passed.into_iter().map(Into::into).collect())
    }

    #[test]
    fn every_release_passed_through_counts_and_no_other() {
        let atuin = ["v18.29.0", "v18.30.0-beta.1", "v18.30.0", "v18.30.1", "v18.31.0"];
        let (old, between) = passed(&atuin, "atuin", "18.29.0", "18.31.0");
        assert_eq!(old.unwrap(), "v18.29.0");
        assert_eq!(between, ["v18.30.0", "v18.30.1", "v18.31.0"]);
        assert_eq!(passed(&atuin, "atuin", "", "18.30.0"), (None, vec!["v18.30.0".into()]));
        let tmux = ["3.7c", "3.8", "3.8a", "3.8b", "3.9-rc"];
        assert_eq!(passed(&tmux, "tmux", "3.8", "3.8b").1, ["3.8a", "3.8b"]);
    }

    #[test]
    fn a_shared_repo_is_read_by_the_packages_own_tags() {
        let tags = ["cli@2.0.3", "cli@2.1.0", "core@2.0.0", "core@2.0.5", "core@2.1.0"];
        let (old, between) = passed(&tags, "core", "2.0.0", "2.1.0");
        assert_eq!(
            (old.unwrap().as_str(), between),
            ("core@2.0.0", vec!["core@2.0.5".into(), "core@2.1.0".into()])
        );
    }
}
