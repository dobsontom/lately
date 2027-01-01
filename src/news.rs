use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};

use anyhow::Result;
use serde::de::DeserializeOwned;

use crate::cache;
use crate::config::{Config, Tool};
use crate::explain::{self, Explanation};
use crate::history::{Change, Store};
use crate::notes::{self, Notes};
use crate::versions::{self, Versions};

const AT_ONCE: usize = 8;
/// Fewer, since each can start a program as large as a language model's client.
const EXPLAINED_AT_ONCE: usize = 4;
/// How many unread changes have their notes fetched before they are opened, to
/// mark the breaking ones.
const AHEAD: usize = 20;
/// How many of the newest changes are loaded with their saved notes, so the
/// breaking ones stay marked once they are no longer new.
const MARKED: usize = 200;

type Answer<T> = Arc<OnceLock<Result<T, String>>>;

pub struct Pending<T>(Option<Answer<T>>);

impl<T: DeserializeOwned> Pending<T> {
    fn kept(file: &Path) -> Pending<T> {
        Pending(cache::read(file).map(|answer| Arc::new(OnceLock::from(Ok(answer)))))
    }

    pub fn get(&self) -> Option<&Result<T, String>> {
        self.0.as_ref()?.get()
    }

    pub fn value(&self) -> Option<&T> {
        self.get()?.as_ref().ok()
    }

    pub fn has_failed(&self) -> bool {
        matches!(self.get(), Some(Err(_)))
    }

    pub fn is_asked(&self) -> bool {
        self.0.is_some()
    }

    pub fn is_waiting(&self) -> bool {
        self.is_asked() && self.get().is_none()
    }
}

pub struct Item {
    pub change: Change,
    pub notes: Pending<Notes>,
    pub explanation: Pending<Explanation>,
}

impl Item {
    /// Something newly installed has nothing of the user's to break.
    pub fn can_break(&self) -> bool {
        self.change.old.is_some() && self.change.new.is_some()
    }

    pub fn is_breaking(&self) -> bool {
        self.can_break() && self.notes.value().is_some_and(|notes| notes.is_breaking)
    }

    pub fn affects_config(&self) -> bool {
        self.explanation.value().is_some_and(|explanation| explanation.affects_config)
    }
}

pub struct News {
    pub config: &'static Config,
    pub store: &'static Store,
    looking: Vec<(&'static str, JoinHandle<Result<()>>)>,
    pub failures: BTreeMap<&'static str, String>,
    /// Oldest first, so a place in it holds while more arrive.
    pub items: Vec<Item>,
    first_latest: usize,
    first_unread: usize,
    read: usize,
    /// All that have been asked about since the last time none were waiting.
    explained: Vec<usize>,
    /// The next to start is last.
    to_explain: Vec<usize>,
}

impl News {
    pub fn load(config: &'static Config, store: &'static Store) -> News {
        let mut news = News {
            config,
            store,
            looking: Vec::new(),
            failures: BTreeMap::new(),
            items: Vec::new(),
            first_latest: 0,
            first_unread: 0,
            read: 0,
            explained: Vec::new(),
            to_explain: Vec::new(),
        };
        news.reload();
        let (latest, seen) = (store.latest(), store.seen());
        news.first_latest = news.items.partition_point(|item| Some(item.change.time) < latest);
        news.first_unread = news.items.partition_point(|item| Some(item.change.time) <= seen);
        config.tools.iter().for_each(|tool| news.look_at(tool));
        news
    }

    pub fn look_at(&mut self, tool: &'static Tool) {
        self.failures.remove(tool.name.as_str());
        if !tool.is_followed() {
            return;
        }
        let store = self.store;
        let look = thread::spawn(move || {
            if !versions::is_here(tool, tool.versions.as_deref()) {
                return Ok(());
            }
            store.record(tool, &versions::read(tool)?)
        });
        self.looking.push((&tool.name, look));
    }

    pub fn is_looking(&self) -> bool {
        !self.looking.is_empty()
    }

    pub fn is_looking_at(&self, tool: &str) -> bool {
        self.looking.iter().any(|(name, _)| *name == tool)
    }

    pub fn wait(&mut self) {
        self.end_looks(|_| true);
    }

    fn end_looks(&mut self, is_ready: impl Fn(&JoinHandle<Result<()>>) -> bool) {
        let ready: Vec<_> = self.looking.extract_if(.., |(_, look)| is_ready(look)).collect();
        if ready.is_empty() {
            return;
        }
        for (tool, look) in ready {
            if let Err(error) = look.join().expect("no panic") {
                self.failures.insert(tool, format!("{error:#}"));
            }
        }
        self.reload();
    }

    pub fn reload(&mut self) {
        let history = self.store.history();
        let first_marked = history.len().saturating_sub(MARKED);
        for (i, change) in history.into_iter().enumerate().skip(self.items.len()) {
            let notes = if i < first_marked {
                Pending(None)
            } else {
                Pending::kept(&notes::file(self.config, &change))
            };
            let explanation = Pending::kept(&explain::file(self.config, &change));
            self.items.push(Item { change, notes, explanation });
        }
    }

    pub fn following(&self) -> (usize, usize) {
        let mut installed = self.store.installed().unwrap_or_default();
        installed.retain(|tool, _| self.config.tool(tool).is_some());
        (installed.values().map(Versions::len).sum(), installed.len())
    }

    pub fn unread(&self) -> Range<usize> {
        self.first_unread..self.items.len()
    }

    /// The unread ones or, if there are none, the last batch to be read.
    pub fn latest(&self) -> Range<usize> {
        let unread = self.unread();
        if unread.is_empty() { self.first_latest..self.first_unread } else { unread }
    }

    /// Only for while they are on screen, since more can arrive at other times.
    pub fn read(&mut self) {
        self.read = self.items.len();
    }

    pub fn save_read(&self) -> Result<()> {
        let read = self.items.get(self.first_unread..self.read).unwrap_or_default();
        let (Some(first), Some(last)) = (read.first(), read.last()) else { return Ok(()) };
        self.store.mark_seen(first.change.time, last.change.time)
    }

    fn ahead(&self) -> impl Iterator<Item = usize> {
        self.unread().rev().filter(|&i| self.items[i].can_break()).take(AHEAD)
    }

    pub fn checking(&self) -> impl Iterator<Item = usize> {
        self.ahead().filter(|&i| self.items[i].notes.get().is_none())
    }

    pub fn tick(&mut self) {
        self.end_looks(JoinHandle::is_finished);
        let fetching = self.items.iter().filter(|item| item.notes.is_waiting()).count();
        let unasked = self.ahead().filter(|&i| !self.items[i].notes.is_asked());
        let next: Vec<usize> = unasked.take(AT_ONCE.saturating_sub(fetching)).collect();
        for i in next {
            self.fetch(i);
        }
        let (over, asked) = self.explain_progress();
        let running = asked - over - self.to_explain.len();
        for _ in running..EXPLAINED_AT_ONCE {
            let Some(i) = self.to_explain.pop() else { break };
            self.start_explaining(i);
        }
    }

    pub fn fetch(&mut self, i: usize) -> Answer<Notes> {
        let Item { change, notes, .. } = &mut self.items[i];
        let (config, change) = (self.config, change.clone());
        Arc::clone(notes.0.get_or_insert_with(|| start(move || notes::fetch(config, &change))))
    }

    /// Ahead of any still to start, since these were asked about last. None can be
    /// waiting already, or `tick` would miscount those running.
    pub fn explain(&mut self, items: &[usize]) {
        if self.explained().is_some() {
            self.explained.clear();
        }
        for &i in items.iter().rev() {
            self.items[i].explanation = Pending(Some(Answer::default()));
            if !self.explained.contains(&i) {
                self.explained.push(i);
            }
            self.to_explain.push(i);
        }
    }

    fn start_explaining(&mut self, i: usize) {
        let notes = self.fetch(i);
        let (config, change) = (self.config, self.items[i].change.clone());
        self.items[i].explanation.0 = Some(start(move || {
            let explanation = explain::explain(config, &change, &notes)?;
            cache::write(&explain::file(config, &change), &explanation);
            Ok(explanation)
        }));
    }

    /// How many were answered, and how many were asked about.
    pub fn explain_progress(&self) -> (usize, usize) {
        let is_over = |i: &&usize| !self.items[**i].explanation.is_waiting();
        (self.explained.iter().filter(is_over).count(), self.explained.len())
    }

    /// Those last asked about, once every one has been answered.
    pub fn explained(&self) -> Option<impl Iterator<Item = &Item>> {
        let (over, asked) = self.explain_progress();
        (over == asked).then(|| self.explained.iter().map(|&i| &self.items[i]))
    }
}

fn start<T: Send + Sync + 'static>(
    fetch: impl FnOnce() -> Result<T> + Send + 'static,
) -> Answer<T> {
    let answer = Answer::default();
    let result = Arc::clone(&answer);
    thread::spawn(move || result.set(fetch().map_err(|error| format!("{error:#}"))));
    answer
}
