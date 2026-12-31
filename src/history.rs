//! What was installed at the last look, and every change seen since the first.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::config::Tool;
use crate::versions::{self, Versions};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub time: Timestamp,
    pub tool: String,
    pub name: String,
    /// None for something newly installed.
    pub old: Option<String>,
    /// None for something removed.
    pub new: Option<String>,
    /// How many commits a git clone moved by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commits: Option<usize>,
}

impl Change {
    pub fn versions(&self) -> String {
        match (&self.old, &self.new) {
            (Some(old), Some(new)) => format!("{} → {}", short(old), short(new)),
            (None, Some(new)) => format!("{} installed", short(new)),
            (Some(old), None) => format!("{} removed", short(old)),
            (None, None) => String::new(),
        }
    }

    /// What the change amounts to, since commit hashes alone say nothing.
    pub fn summary(&self) -> String {
        match self.commits {
            Some(1) => "1 commit".into(),
            Some(count) => format!("{count} commits"),
            None => self.versions(),
        }
    }
}

fn short(version: &str) -> &str {
    let is_commit = version.len() >= 40 && version.chars().all(|c| c.is_ascii_hexdigit());
    if is_commit { &version[..7] } else { version }
}

/// The files kept between runs.
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn open(dir: PathBuf) -> Result<Store> {
        fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
        Ok(Store { dir })
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// Compares a tool's versions with the last ones seen, and saves both them
    /// and the differences. A tool seen for the first time has none.
    pub fn record(&self, tool: &Tool, now: &Versions) -> Result<Vec<Change>> {
        let lock = File::create(self.dir.join("lock"))?;
        lock.lock()?;
        let mut installed = self.installed()?;
        let Some(before) = installed.insert(tool.name.clone(), now.clone()) else {
            self.save_installed(&installed)?;
            return Ok(Vec::new());
        };
        // A pipe hides the failure of all but its last command, so a listing that
        // empties at once is taken for a broken one, not for everything going.
        if now.is_empty() && !before.is_empty() {
            bail!("nothing is listed, where {} were before", before.len());
        }
        let mut changes = differences(&tool.name, &before, now);
        if changes.is_empty() {
            return Ok(changes);
        }
        for change in &mut changes {
            change.commits = versions::count_commits(tool, change);
        }
        self.append(&changes)?;
        self.save_installed(&installed)?;
        Ok(changes)
    }

    pub fn installed(&self) -> Result<BTreeMap<String, Versions>> {
        let path = self.dir.join("installed.json");
        match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text)
                .with_context(|| format!("could not understand {}", path.display())),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(error) => Err(error).with_context(|| format!("could not read {}", path.display())),
        }
    }

    fn save_installed(&self, installed: &BTreeMap<String, Versions>) -> Result<()> {
        // Renamed into place, so an interrupted write never loses the last one.
        let path = self.dir.join("installed.json");
        let unfinished = path.with_extension("json.new");
        fs::write(&unfinished, serde_json::to_string_pretty(installed)?)
            .and_then(|()| fs::rename(&unfinished, &path))
            .with_context(|| format!("could not write {}", path.display()))
    }

    fn append(&self, changes: &[Change]) -> Result<()> {
        let mut lines = String::new();
        for change in changes {
            lines += &serde_json::to_string(change)?;
            lines.push('\n');
        }
        let path = self.dir.join("history.jsonl");
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut file| file.write_all(lines.as_bytes()))
            .with_context(|| format!("could not write {}", path.display()))
    }

    /// The time of the newest change already read.
    pub fn seen(&self) -> Option<Timestamp> {
        fs::read_to_string(self.dir.join("seen")).ok()?.trim().parse().ok()
    }

    pub fn mark_seen(&self, time: Timestamp) -> Result<()> {
        let path = self.dir.join("seen");
        fs::write(&path, format!("{time}\n"))
            .with_context(|| format!("could not write {}", path.display()))
    }

    /// Changes made since the check after an update last passed.
    pub fn since_check(&self) -> Vec<Change> {
        let passed = fs::read_to_string(self.dir.join("checked")).unwrap_or_default();
        let Ok(passed) = passed.trim().parse::<Timestamp>() else {
            return Vec::new();
        };
        self.history().into_iter().filter(|change| change.time > passed).collect()
    }

    pub fn mark_checked(&self) -> Result<()> {
        let path = self.dir.join("checked");
        fs::write(&path, format!("{}\n", Timestamp::now()))
            .with_context(|| format!("could not write {}", path.display()))
    }

    /// Every change, oldest first.
    pub fn history(&self) -> Vec<Change> {
        fs::read_to_string(self.dir.join("history.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }
}

fn differences(tool: &str, before: &Versions, now: &Versions) -> Vec<Change> {
    let time = Timestamp::now();
    let names: BTreeSet<&String> = before.keys().chain(now.keys()).collect();
    names
        .into_iter()
        .filter(|&name| before.get(name) != now.get(name))
        .map(|name| Change {
            time,
            tool: tool.to_string(),
            name: name.clone(),
            old: before.get(name).cloned(),
            new: now.get(name).cloned(),
            commits: None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn tool(name: &str) -> Tool {
        let config = Config::parse(&format!("[{name}]\nversions = 'true'")).unwrap();
        config.tools.into_iter().next().unwrap()
    }

    fn versions(pairs: &[(&str, &str)]) -> Versions {
        pairs.iter().map(|&(name, version)| (name.into(), version.into())).collect()
    }

    #[test]
    fn a_commit_is_cut_short_and_a_date_is_not() {
        assert_eq!(short("f6a3e8d2c1b09f87e6d5c4b3a29180f7e6d5c4b3"), "f6a3e8d");
        assert_eq!(short("20261106"), "20261106");
    }

    #[test]
    fn changes_are_what_differs_from_the_last_look() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().into()).unwrap();
        let look = |pairs| store.record(&tool("brew"), &versions(pairs)).unwrap();

        assert_eq!(look(&[("jq", "1.8.1"), ("fd", "10.3.0"), ("bat", "0.26.0")]), []);
        let changes = look(&[("jq", "1.8.2"), ("fd", "10.3.0"), ("eza", "0.23.4")]);
        let read: Vec<_> = changes.iter().map(|c| (c.name.as_str(), c.versions())).collect();
        assert_eq!(
            read,
            [
                ("bat", "0.26.0 removed".to_string()),
                ("eza", "0.23.4 installed".to_string()),
                ("jq", "1.8.1 → 1.8.2".to_string()),
            ]
        );
        assert_eq!(look(&[("jq", "1.8.2"), ("fd", "10.3.0"), ("eza", "0.23.4")]), []);
        assert_eq!(store.history(), changes);
    }

    #[test]
    fn a_tool_added_later_starts_with_no_changes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().into()).unwrap();
        store.record(&tool("brew"), &versions(&[("jq", "1.8.1")])).unwrap();
        assert_eq!(store.record(&tool("uv"), &versions(&[])).unwrap(), []);
        let installed = store.record(&tool("uv"), &versions(&[("ruff", "0.15.0")])).unwrap();
        assert_eq!(installed.len(), 1);
    }

    #[test]
    fn a_listing_that_empties_at_once_removes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().into()).unwrap();
        let look = |pairs| store.record(&tool("brew"), &versions(pairs));
        look(&[("jq", "1.8.1")]).unwrap();
        assert!(look(&[]).is_err());
        assert_eq!(look(&[("jq", "1.8.2")]).unwrap()[0].versions(), "1.8.1 → 1.8.2");
    }
}
