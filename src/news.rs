//! Every change seen, with its release notes, and what they mean for the user's
//! config, all looked for in the background.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{Result, anyhow};

use crate::config::{Config, Tool};
use crate::explain::explain;
use crate::history::{Change, Store};
use crate::notes::{self, Notes};
use crate::versions::{self, Versions};

const AT_ONCE: usize = 4;
/// How many unread changes are checked for breaking ones before being opened.
const AHEAD: usize = 20;
/// How long a finished update waits to hear whether anything it brought breaks.
pub const NOTES_WAIT: Duration = Duration::from_secs(5);

/// Something being fetched, empty until its thread is done.
type Pending<T> = Arc<OnceLock<Result<T, String>>>;

fn start<T: Send + Sync + 'static>(
    fetch: impl FnOnce() -> Result<T> + Send + 'static,
) -> Pending<T> {
    let pending = Pending::default();
    let result = Arc::clone(&pending);
    thread::spawn(move || result.set(fetch().map_err(|error| format!("{error:#}"))));
    pending
}

pub enum Loading<'a, T> {
    Waiting,
    Ready(&'a T),
    Failed(&'a str),
}

impl<'a, T> From<&'a Pending<T>> for Loading<'a, T> {
    fn from(pending: &'a Pending<T>) -> Loading<'a, T> {
        match pending.get() {
            None => Loading::Waiting,
            Some(Ok(value)) => Loading::Ready(value),
            Some(Err(error)) => Loading::Failed(error),
        }
    }
}

pub struct Item {
    pub change: Change,
    notes: Option<Pending<Notes>>,
    explanation: Option<Pending<String>>,
    breaking: OnceLock<bool>,
}

impl Item {
    fn new(change: Change) -> Item {
        Item { change, notes: None, explanation: None, breaking: OnceLock::new() }
    }

    /// None until they are asked for.
    pub fn notes(&self) -> Option<Loading<'_, Notes>> {
        self.notes.as_ref().map(Loading::from)
    }

    /// None until it is asked for.
    pub fn explanation(&self) -> Option<Loading<'_, String>> {
        self.explanation.as_ref().map(Loading::from)
    }

    /// Something new here has nothing of the user's to break.
    pub fn can_break(&self) -> bool {
        self.change.old.is_some() && self.change.new.is_some()
    }

    pub fn is_breaking(&self) -> bool {
        self.can_break()
            && matches!(self.notes(), Some(Loading::Ready(notes))
                if *self.breaking.get_or_init(|| notes.is_breaking()))
    }
}

pub struct News {
    pub config: &'static Config,
    store: &'static Store,
    looking: Vec<(&'static str, JoinHandle<Result<()>>)>,
    /// Why the last look at a tool failed, by its name.
    pub failures: BTreeMap<&'static str, String>,
    /// Oldest first, so a place in it holds while more arrive.
    pub items: Vec<Item>,
    first_unread: usize,
}

impl News {
    /// Starts with the changes seen before, and looks for more.
    pub fn load(config: &'static Config, store: &'static Store) -> News {
        let mut news = News {
            config,
            store,
            looking: Vec::new(),
            failures: BTreeMap::new(),
            items: Vec::new(),
            first_unread: 0,
        };
        news.reload();
        let seen = store.seen();
        news.first_unread = news.items.partition_point(|item| Some(item.change.time) <= seen);
        config.tools.iter().for_each(|tool| news.look_at(tool));
        news
    }

    /// Records what differs in a tool from the last look at it.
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

    /// Waits for every look to be over.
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

    /// Takes in the changes recorded since.
    pub fn reload(&mut self) {
        let new = self.store.history().into_iter().skip(self.items.len());
        self.items.extend(new.map(Item::new));
    }

    /// How many packages are followed, and from how many tools.
    pub fn following(&self) -> (usize, usize) {
        let mut installed = self.store.installed().unwrap_or_default();
        installed.retain(|tool, _| self.config.tool(tool).is_some());
        (installed.values().map(Versions::len).sum(), installed.len())
    }

    pub fn unread(&self) -> Range<usize> {
        self.first_unread..self.items.len()
    }

    /// The unread changes to check for breaking ones, newest first.
    fn ahead(&self) -> impl Iterator<Item = usize> {
        self.unread().rev().filter(|&i| self.items[i].can_break()).take(AHEAD)
    }

    /// Whether the check of what is unread, from one place on, is still going.
    pub fn is_checking(&self, from: usize) -> bool {
        let mut ahead = self.ahead().filter(|&i| i >= from);
        ahead.any(|i| matches!(self.items[i].notes(), None | Some(Loading::Waiting)))
    }

    /// Takes in what has arrived, and starts on more.
    pub fn tick(&mut self) {
        self.end_looks(JoinHandle::is_finished);
        let is_waiting = |item: &&Item| matches!(item.notes(), Some(Loading::Waiting));
        let room = AT_ONCE.saturating_sub(self.items.iter().filter(is_waiting).count());
        let unasked = self.ahead().filter(|&i| self.items[i].notes.is_none());
        for i in unasked.take(room).collect::<Vec<_>>() {
            self.fetch(i);
        }
    }

    /// Whether a change's notes are here already, or were kept from last time.
    pub fn has_kept(&mut self, i: usize) -> bool {
        let Item { change, notes, .. } = &mut self.items[i];
        if notes.is_none() {
            let kept = notes::kept(self.config, change);
            *notes = kept.map(|kept| Arc::new(OnceLock::from(Ok(kept))));
        }
        notes.is_some()
    }

    /// Asks for a change's notes, unless they have been asked for already.
    pub fn fetch(&mut self, i: usize) -> Pending<Notes> {
        let Item { change, notes, .. } = &mut self.items[i];
        let (config, change) = (self.config, change.clone());
        Arc::clone(notes.get_or_insert_with(|| start(move || notes::fetch(config, &change))))
    }

    /// Asks what a change means for the user's config, once its notes are here.
    pub fn explain(&mut self, i: usize) {
        let notes = self.fetch(i);
        let (config, change) = (self.config, self.items[i].change.clone());
        self.items[i].explanation = Some(start(move || {
            let notes = notes.wait().as_ref().map_err(|error| anyhow!("{error}"))?;
            explain(config, &change, notes)
        }));
    }

    /// Marks everything up to now as read, for the next time.
    pub fn mark_read(&self) -> Result<()> {
        self.items.last().map_or(Ok(()), |last| self.store.mark_seen(last.change.time))
    }
}
