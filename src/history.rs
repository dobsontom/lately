use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::PathBuf;

use anyhow::{Context, Result};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::config::Tool;
use crate::text::count;
use crate::versions::{self, Versions, short};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub time: Timestamp,
    pub tool: String,
    pub name: String,
    pub old: Option<String>,
    pub new: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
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

    pub fn summary(&self) -> String {
        match self.commits {
            Some(commits) => count(commits, "commit"),
            None => self.versions(),
        }
    }
}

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

    pub fn record(&self, tool: &Tool, now: &Versions) -> Result<()> {
        let lock = File::create(self.dir.join("state.lock"))?;
        lock.lock()?;
        let mut installed = self.installed()?;
        let before = installed.insert(tool.name.clone(), now.clone());
        if before.as_ref() == Some(now) {
            return Ok(());
        }
        let changes = before.map(|before| differences(tool, &before, now)).unwrap_or_default();
        // Written before the changes, since if they fitted on a full disk and this
        // did not, every later look would record them again.
        let path = self.dir.join("installed.json");
        let unfinished = path.with_extension("json.new");
        fs::write(&unfinished, serde_json::to_string_pretty(&installed)?)
            .with_context(|| format!("could not write {}", unfinished.display()))?;
        self.append(&changes)?;
        fs::rename(&unfinished, &path)
            .with_context(|| format!("could not write {}", path.display()))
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

    fn append(&self, changes: &[Change]) -> Result<()> {
        let line = |change| serde_json::to_string(change).map(|line| line + "\n");
        let lines = changes.iter().map(line).collect::<Result<String, _>>()?;
        let path = self.dir.join("history.jsonl");
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut file| file.write_all(lines.as_bytes()))
            .with_context(|| format!("could not write {}", path.display()))
    }

    pub fn history(&self) -> Vec<Change> {
        fs::read_to_string(self.dir.join("history.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    /// The time of the first change in the last batch to be seen.
    pub fn latest(&self) -> Option<Timestamp> {
        self.time("latest")
    }

    pub fn seen(&self) -> Option<Timestamp> {
        self.time("seen")
    }

    pub fn mark_seen(&self, from: Timestamp, to: Timestamp) -> Result<()> {
        self.mark("latest", from)?;
        self.mark("seen", to)
    }

    pub fn checked(&self) -> Option<Timestamp> {
        self.time("checked")
    }

    pub fn mark_checked(&self) -> Result<()> {
        self.mark("checked", Timestamp::now())
    }

    fn time(&self, name: &str) -> Option<Timestamp> {
        fs::read_to_string(self.dir.join(name)).ok()?.trim().parse().ok()
    }

    fn mark(&self, name: &str, time: Timestamp) -> Result<()> {
        let path = self.dir.join(name);
        fs::write(&path, format!("{time}\n"))
            .with_context(|| format!("could not write {}", path.display()))
    }
}

fn differences(tool: &Tool, before: &Versions, now: &Versions) -> Vec<Change> {
    let time = Timestamp::now();
    let names: BTreeSet<&String> = before.keys().chain(now.keys()).collect();
    names
        .into_iter()
        .filter(|&name| before.get(name) != now.get(name))
        .map(|name| {
            let (old, new) = (before.get(name).cloned(), now.get(name).cloned());
            let commits = versions::count_commits(tool, name, old.as_deref(), new.as_deref());
            Change { time, tool: tool.name.clone(), name: name.clone(), old, new, commits }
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
    fn changes_are_what_differs_from_the_last_look() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().into()).unwrap();
        let look = |pairs| {
            store.record(&tool("brew"), &versions(pairs)).unwrap();
            store.history()
        };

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
        assert_eq!(look(&[("jq", "1.8.2"), ("fd", "10.3.0"), ("eza", "0.23.4")]), changes);
    }

    #[test]
    fn a_change_that_cannot_be_saved_is_recorded_once_it_can() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().into()).unwrap();
        store.record(&tool("brew"), &versions(&[("jq", "1.8.1")])).unwrap();
        let in_the_way = dir.path().join("installed.json.new");
        fs::create_dir(&in_the_way).unwrap();
        for _ in 0..2 {
            store.record(&tool("brew"), &versions(&[("jq", "1.8.2")])).unwrap_err();
        }
        fs::remove_dir(&in_the_way).unwrap();
        store.record(&tool("brew"), &versions(&[("jq", "1.8.2")])).unwrap();
        let read: Vec<_> = store.history().iter().map(Change::versions).collect();
        assert_eq!(read, ["1.8.1 → 1.8.2"]);
    }

    #[test]
    fn a_tool_added_later_starts_with_no_changes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().into()).unwrap();
        store.record(&tool("brew"), &versions(&[("jq", "1.8.1")])).unwrap();
        store.record(&tool("uv"), &versions(&[])).unwrap();
        assert_eq!(store.history(), []);
        store.record(&tool("uv"), &versions(&[("ruff", "0.15.0")])).unwrap();
        assert_eq!(store.history().len(), 1);
    }
}
