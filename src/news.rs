//! Every change seen, with its release notes, and what they mean for the user's
//! config, fetched in the background.

use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use jiff::Timestamp;

use crate::config::Config;
use crate::explain::explain;
use crate::history::{Change, Store};
use crate::look::Look;
use crate::notes::{self, Notes};
use crate::versions::Versions;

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
}

impl Item {
    fn new(change: Change) -> Item {
        let nothing = || OnceLock::from(Err("removed, so there is nothing to read".into()));
        let notes = change.new.is_none().then(|| Arc::new(nothing()));
        Item { change, notes, explanation: None }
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
    fn can_break(&self) -> bool {
        self.change.old.is_some() && self.change.new.is_some()
    }

    pub fn is_breaking(&self) -> bool {
        self.can_break()
            && matches!(self.notes(), Some(Loading::Ready(notes)) if notes.is_breaking())
    }
}

pub struct News {
    pub config: &'static Config,
    store: &'static Store,
    pub look: Look,
    /// Oldest first, so a place in it holds while more arrive.
    pub items: Vec<Item>,
    seen: Option<Timestamp>,
}

impl News {
    /// Starts with the changes seen before, and looks for more.
    pub fn load(config: &'static Config, store: &'static Store) -> News {
        let look = Look::start(config, store);
        let mut news = News { config, store, look, items: Vec::new(), seen: store.seen() };
        news.reload();
        news
    }

    /// Takes in the changes recorded since.
    pub fn reload(&mut self) {
        let new = self.store.history().into_iter().skip(self.items.len());
        self.items.extend(new.map(Item::new));
    }

    /// How many packages are followed, and from how many tools.
    pub fn following(&self) -> (usize, usize) {
        let installed = self.store.installed().unwrap_or_default();
        (installed.values().map(Versions::len).sum(), installed.len())
    }

    pub fn position(&self, change: &Change) -> Option<usize> {
        self.items.iter().rposition(|item| item.change == *change)
    }

    pub fn is_unread(&self, i: usize) -> bool {
        self.seen.is_none_or(|seen| self.items[i].change.time > seen)
    }

    pub fn unread(&self) -> usize {
        (0..self.items.len()).filter(|&i| self.is_unread(i)).count()
    }

    /// The unread changes to check for breaking ones, newest first.
    fn ahead(&self) -> impl Iterator<Item = usize> {
        let newest_first = (0..self.items.len()).rev();
        newest_first.filter(|&i| self.is_unread(i) && self.items[i].can_break()).take(AHEAD)
    }

    /// Whether the check of what is unread is still going.
    pub fn is_checking(&self) -> bool {
        self.ahead().any(|i| matches!(self.items[i].notes(), None | Some(Loading::Waiting)))
    }

    /// Takes in what has arrived, and starts on more.
    pub fn tick(&mut self) {
        if self.look.tick() {
            self.reload();
        }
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
            let kept = self.config.tool(&change.tool).and_then(|tool| notes::kept(tool, change));
            *notes = kept.map(|kept| Arc::new(OnceLock::from(Ok(kept))));
        }
        notes.is_some()
    }

    /// Asks for a change's notes, unless they have been asked for already.
    pub fn fetch(&mut self, i: usize) -> Pending<Notes> {
        let Item { change, notes, .. } = &mut self.items[i];
        let (config, change) = (self.config, change.clone());
        Arc::clone(notes.get_or_insert_with(|| start(move || fetch(config, &change))))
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

pub fn fetch(config: &Config, change: &Change) -> Result<Notes> {
    let tool = config.tool(&change.tool);
    let tool = tool.with_context(|| format!("[{}] is no longer in the config", change.tool))?;
    notes::cached(tool, change)
}
