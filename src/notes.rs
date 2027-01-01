mod breaking;
mod changelog;
mod files;
mod github;
mod version;

use std::cmp::Reverse;
use std::path::{Path, PathBuf};
use std::thread;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::config::{Config, Tool};
use crate::history::Change;
use crate::text::clean;
use crate::{cache, shell, versions};
pub use breaking::is_breaking;
pub use changelog::{heading, is_fence};
use files::plain;
use github::{Release, Repo};
use version::{Version, prefix};

const MAX_LENGTH: usize = 60_000;
/// Notes with fewer letters than this only say where to look.
const TOO_FEW: usize = 80;
/// With this many in the releases, a changelog is not worth another request.
const ENOUGH: usize = 1000;
const NEWEST: usize = 10;
/// Each file read is another request.
const MOST_FILES: usize = 10;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Notes {
    pub text: String,
    pub url: String,
    pub is_breaking: bool,
}

pub fn file(config: &Config, change: &Change) -> PathBuf {
    cache::file("notes", config, change, ())
}

pub fn fetch(config: &Config, change: &Change) -> Result<Notes> {
    let file = file(config, change);
    if let Some(notes) = cache::read(&file) {
        return Ok(notes);
    }
    let tool = config.tool(&change.tool);
    let tool = tool.with_context(|| format!("[{}] is no longer in the config", change.tool))?;
    let notes = find(tool, change)?;
    cache::write(&file, &notes);
    Ok(notes)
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
        text.push_str("\n[the rest was too long to show]");
    }
    Ok(Notes { text, url, is_breaking })
}

fn from_clone(clone: &Path, change: &Change, new: &str) -> Result<(String, String)> {
    let range = change.old.as_ref().map_or(format!("{new}^!"), |old| format!("{old}..{new}"));
    let text = shell::git(clone, &["log", "--format=%s", &range])?;
    // This fails for a repo made on this machine, which has no remote.
    let remote = shell::git(clone, &["ls-remote", "--get-url"])
        .unwrap_or_else(|_| clone.display().to_string());
    let url = match (Repo::mentioned_in(&remote, &change.name), &change.old) {
        (Some(repo), Some(old)) => repo.compare_url(old, new),
        (Some(repo), None) => repo.url(),
        (None, _) => web_address(remote.trim()),
    };
    Ok((commit_list(&text), url))
}

fn commit_list(titles: &str) -> String {
    let titles = titles.trim();
    if titles.is_empty() {
        return String::new();
    }
    // Smaller than a release's own title, which can be a `##`.
    format!("### Commits\n\n- {}", titles.replace('\n', "\n- "))
}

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
    let ends = ends(&tags, &change.name, old.as_ref(), installed);
    let no_tag = || format!("{} has no tag for {installed}", repo.url());
    // Not every version that is published gets a tag.
    let untagged = old.is_some().then_some((None, "HEAD"));
    let (old_tag, new_tag) = ends.or(untagged).with_context(no_tag)?;
    let old = &old.or_else(|| old_tag.map(Version::parse)).unwrap_or_default();

    if let Some(path) = changelog {
        let version = ends.map_or(installed, |(_, tag)| &tag[prefix(tag).len()..]);
        let file = path.replace("{version}", version);
        let (text, url) = repo.file(new_tag, &file)?;
        let section = changelog::between(&text, old, new);
        // One that covers a single version has nothing to cut. At `HEAD`, only its
        // name can say that the version is this one.
        let is_single = ends.is_some() || file != path;
        let text = section.or_else(|| is_single.then_some(text)).with_context(no_tag)?;
        return Ok((text, url));
    }
    if ends.is_none() {
        return from_changelog(&repo, &change.name, new_tag, old, new)?.with_context(no_tag);
    }

    // A hundred only where ten fall short: each release lists all its files, so a
    // hundred can be several megabytes.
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
    match from_changelog(&repo, &change.name, new_tag, old, new) {
        Ok(Some((text, url))) if letters(&text) > said.max(TOO_FEW) => return Ok((text, url)),
        Err(error) if said == 0 => return Err(error),
        _ => {}
    }
    if let Some(old_tag) = old_tag
        && releases.iter().all(|release| letters(body(release)) < TOO_FEW)
    {
        text += &commit_list(&repo.commits(old_tag, new_tag)?.join("\n"));
        url = repo.compare_url(old_tag, new_tag);
    }
    Ok((text, url))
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
        shell::run(&source, "")?.trim().to_string()
    };
    let repo = match Repo::mentioned_in(&found, package) {
        None if is_address(&found) => Repo::mentioned_in(&github::get(&found)?, package),
        repo => repo,
    };
    repo.with_context(|| format!("`{source}` leads to no GitHub repo"))
}

fn ends<'a>(
    tags: &'a [String],
    package: &str,
    old: Option<&Version>,
    installed: &str,
) -> Option<(Option<&'a str>, &'a str)> {
    let new = &Version::parse(installed);
    let at_new = tags.iter().filter(|tag| &Version::parse(tag) == new);
    // A repo with many packages puts each one's name in its tags, often without
    // the scope that npm's have.
    let is_own = |tag: &str| {
        let before = prefix(tag).trim_end_matches('v');
        let before = before.trim_end_matches(|c: char| !c.is_alphanumeric());
        plain(before).ends_with(&plain(package))
    };
    let new_tag = at_new.min_by_key(|tag| (!is_own(tag), !tag.ends_with(installed), tag.len()))?;
    let own = tags.iter().filter(|tag| prefix(tag) == prefix(new_tag));
    // The shortest, since 1.2.0-rc.1 reads as 1.2.0 too.
    let old_tag = own
        .map(|tag| (Version::parse(tag), Reverse(tag.len()), tag.as_str()))
        .filter(|(version, ..)| old.map_or(version < new, |old| version <= old))
        .max();
    Some((old_tag.map(|(.., tag)| tag), new_tag))
}

fn is_passed(release: &Release, old: &Version, new_tag: &str, new: &Version) -> bool {
    let version = Version::parse(&release.tag_name);
    let is_between = !release.prerelease
        && prefix(&release.tag_name) == prefix(new_tag)
        && version > *old
        && version < *new;
    is_between || release.tag_name == new_tag
}

fn from_changelog(
    repo: &Repo,
    package: &str,
    tag: &str,
    old: &Version,
    new: &Version,
) -> Result<Option<(String, String)>> {
    let all = repo.files(tag)?;
    for file in files::changelogs(&all, package).into_iter().take(MOST_FILES) {
        let (text, url) = repo.file(tag, file)?;
        if let Some(text) = changelog::between(&text, old, new) {
            return Ok(Some((text, url)));
        }
    }
    let mut sections = Vec::new();
    let mut newest = None;
    for (version, file) in files::for_each_version(&all, old, new).into_iter().take(MOST_FILES) {
        let (text, url) = repo.file(tag, file)?;
        let section = changelog::between(&text, old, new);
        if let Some(section) = section.or_else(|| (version > *old).then_some(text)) {
            sections.push(section);
            newest.get_or_insert(url);
        }
    }
    Ok(newest.map(|url| (sections.join("\n\n"), url)))
}

fn body(release: &Release) -> &str {
    release.body.as_deref().unwrap_or_default()
}

fn letters(text: &str) -> usize {
    text.split_whitespace()
        .filter(|word| !word.contains("://"))
        .map(|word| word.chars().filter(|c| c.is_alphabetic()).count())
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_remote_becomes_an_address_for_a_browser() {
        assert_eq!(web_address("git@a.org:owner/repo.git"), "https://a.org/owner/repo.git");
        assert_eq!(web_address("ssh://git@a.org/owner/repo"), "https://a.org/owner/repo");
        assert_eq!(web_address("https://me:secret@a.org/repo"), "https://a.org/repo");
        assert_eq!(web_address("https://a.org/repo"), "https://a.org/repo");
        assert_eq!(web_address("/home/me/a@b/repo"), "/home/me/a@b/repo");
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
    fn a_shared_repo_is_read_by_the_packages_own_tags() {
        let tags = ["cli@2.0.3", "cli@2.1.0", "core@2.0.0", "core@2.0.5", "core@2.1.0"];
        let (old, between) = passed(&tags, "core", "2.0.0", "2.1.0");
        assert_eq!(
            (old.unwrap().as_str(), between),
            ("core@2.0.0", vec!["core@2.0.5", "core@2.1.0"])
        );
        let mise = ["mise-ui-v2026.12.22", "mise-ui-v2026.12.23", "v2026.12.22", "v2026.12.23"];
        assert_eq!(passed(&mise, "mise", "2026.12.22", "2026.12.23").1, ["v2026.12.23"]);
        let netlify = ["build-v16.9.1", "build-v16.9.2", "zip-it-v16.9.1", "zip-it-v16.9.2"];
        let (_, between) = passed(&netlify, "@netlify/zip-it", "16.9.1", "16.9.2");
        assert_eq!(between, ["zip-it-v16.9.2"]);
    }
}
