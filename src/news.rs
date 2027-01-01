use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};

use anyhow::{Result, anyhow};

use crate::config::{Config, Tool};
use crate::explain::explain;
use crate::history::{Change, Store};
use crate::notes::{self, Notes};
use crate::versions::{self, Versions};

const AT_ONCE: usize = 8;
/// How many unread changes have their notes fetched before they are opened, to
/// mark the breaking ones.
const AHEAD: usize = 20;
/// How many of the latest changes have their saved notes read with them, so the
/// breaking ones stay marked once they are no longer new.
const MARKED: usize = 200;

type Answer<T> = Arc<OnceLock<Result<T, String>>>;

pub struct Pending<T>(Option<Answer<T>>);

impl<T> Pending<T> {
    pub fn get(&self) -> Option<&Result<T, String>> {
        self.0.as_ref()?.get()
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
    pub explanation: Pending<String>,
}

impl Item {
    fn new(change: Change) -> Item {
        Item { change, notes: Pending(None), explanation: Pending(None) }
    }

    /// Something newly installed has nothing of the user's to break.
    pub fn can_break(&self) -> bool {
        self.change.old.is_some() && self.change.new.is_some()
    }

    pub fn is_breaking(&self) -> bool {
        self.can_break() && matches!(self.notes.get(), Some(Ok(Notes { is_breaking: true, .. })))
    }
}

pub struct News {
    pub config: &'static Config,
    pub store: &'static Store,
    looking: Vec<(&'static str, JoinHandle<Result<()>>)>,
    pub failures: BTreeMap<&'static str, String>,
    /// Oldest first, so a place in it holds while more arrive.
    pub items: Vec<Item>,
    first_unread: usize,
    read: usize,
}

impl News {
    pub fn load(config: &'static Config, store: &'static Store) -> News {
        let mut news = News {
            config,
            store,
            looking: Vec::new(),
            failures: BTreeMap::new(),
            items: Vec::new(),
            first_unread: 0,
            read: 0,
        };
        news.reload();
        let seen = store.seen();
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
        let known = self.items.len();
        let new = self.store.history().into_iter().skip(known);
        self.items.extend(new.map(Item::new));
        for item in self.items[known..].iter_mut().rev().take(MARKED) {
            let kept = notes::kept(self.config, &item.change);
            item.notes.0 = kept.map(|kept| Arc::new(OnceLock::from(Ok(kept))));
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

    /// Only for while they are on screen, since more can arrive at other times.
    pub fn read(&mut self) {
        self.read = self.items.len();
    }

    pub fn save_read(&self) -> Result<()> {
        let read = self.items.get(self.first_unread..self.read).unwrap_or_default();
        read.last().map_or(Ok(()), |last| self.store.mark_seen(last.change.time))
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
    }

    pub fn fetch(&mut self, i: usize) -> Answer<Notes> {
        let Item { change, notes, .. } = &mut self.items[i];
        let (config, change) = (self.config, change.clone());
        Arc::clone(notes.0.get_or_insert_with(|| start(move || notes::fetch(config, &change))))
    }

    pub fn explain(&mut self, i: usize) {
        let notes = self.fetch(i);
        let (config, change) = (self.config, self.items[i].change.clone());
        self.items[i].explanation.0 = Some(start(move || {
            let notes = notes.wait().as_ref().map_err(|error| anyhow!("{error}"))?;
            explain(config, &change, notes)
        }));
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
