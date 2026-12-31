//! Every change seen, with its release notes, and what they mean for the user's
//! config, fetched in the background.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use jiff::Timestamp;

use crate::config::Config;
use crate::explain::explain;
use crate::history::{Change, State};
use crate::notes::{self, Notes};

const AT_ONCE: usize = 4;
/// How many unread changes are checked for breaking ones before being opened.
const AHEAD: usize = 20;

#[derive(Default)]
pub enum Loading<T> {
    #[default]
    Waiting,
    Ready(T),
    Failed(String),
}

/// How long a finished update waits to hear whether anything it brought breaks.
pub const NOTES_WAIT: Duration = Duration::from_secs(5);

enum Message {
    Notes(usize, Result<Notes>),
    Explanation(usize, Result<String>),
}

impl<T> From<Result<T>> for Loading<T> {
    fn from(result: Result<T>) -> Loading<T> {
        match result {
            Ok(value) => Loading::Ready(value),
            Err(error) => Loading::Failed(format!("{error:#}")),
        }
    }
}

pub struct News {
    config: Arc<Config>,
    state: Arc<State>,
    /// Oldest first, so a place in it holds while more arrive.
    pub changes: Vec<Change>,
    seen: Option<Timestamp>,
    /// By place in `changes`, from the moment they are asked for.
    notes: BTreeMap<usize, Loading<Notes>>,
    queue: VecDeque<usize>,
    fetching: usize,
    explanations: BTreeMap<usize, Loading<String>>,
    /// Asked for, but still without the notes to explain.
    unexplained: Vec<usize>,
    sender: Sender<Message>,
    receiver: Receiver<Message>,
}

impl News {
    pub fn load(config: Arc<Config>, state: Arc<State>) -> News {
        let (sender, receiver) = channel();
        let mut news = News {
            seen: state.seen(),
            config,
            state,
            changes: Vec::new(),
            notes: BTreeMap::new(),
            queue: VecDeque::new(),
            fetching: 0,
            explanations: BTreeMap::new(),
            unexplained: Vec::new(),
            sender,
            receiver,
        };
        news.reload();
        news
    }

    /// Takes in the changes recorded since.
    pub fn reload(&mut self) {
        let known = self.changes.len();
        self.changes = self.state.history();
        let unread: Vec<usize> = (known..self.changes.len())
            .filter(|&i| self.is_unread(i) && self.can_break(i))
            .rev()
            .take(AHEAD)
            .collect();
        // Ahead of older ones still waiting.
        unread.into_iter().rev().for_each(|i| self.queue.push_front(i));
    }

    pub fn position(&self, change: &Change) -> Option<usize> {
        self.changes.iter().rposition(|known| known == change)
    }

    /// Whether it is still to be known if any of the changes breaks something.
    pub fn is_awaiting<'a>(&self, mut changes: impl Iterator<Item = &'a Change>) -> bool {
        let is_unknown = |i| matches!(self.notes.get(&i), None | Some(Loading::Waiting));
        changes.any(|c| self.position(c).is_some_and(|i| self.can_break(i) && is_unknown(i)))
    }

    pub fn is_unread(&self, i: usize) -> bool {
        self.seen.is_none_or(|seen| self.changes[i].time > seen)
    }

    pub fn unread(&self) -> usize {
        (0..self.changes.len()).filter(|&i| self.is_unread(i)).count()
    }

    /// Something new here has nothing of the user's to break.
    fn can_break(&self, i: usize) -> bool {
        self.changes[i].old.is_some() && self.changes[i].new.is_some()
    }

    pub fn is_breaking(&self, i: usize) -> bool {
        self.can_break(i)
            && matches!(self.notes.get(&i), Some(Loading::Ready(notes)) if notes.is_breaking())
    }

    /// None until they are asked for.
    pub fn notes(&self, i: usize) -> Option<&Loading<Notes>> {
        self.notes.get(&i)
    }

    /// Whether the check of what is unread is still going.
    pub fn is_checking(&self) -> bool {
        self.fetching > 0 || !self.queue.is_empty()
    }

    /// Takes in what has arrived and starts on more, the open change's first.
    pub fn tick(&mut self, open: Option<usize>) {
        while let Ok(message) = self.receiver.try_recv() {
            match message {
                Message::Notes(i, result) => {
                    self.fetching -= 1;
                    self.notes.insert(i, result.into());
                }
                Message::Explanation(i, result) => {
                    self.explanations.insert(i, result.into());
                }
            }
        }
        for i in std::mem::take(&mut self.unexplained) {
            self.explain(i);
        }
        if let Some(i) = open.filter(|i| !self.notes.contains_key(i)) {
            self.fetch(i);
        }
        while self.fetching < AT_ONCE {
            let Some(i) = self.queue.pop_front() else {
                break;
            };
            if !self.notes.contains_key(&i) {
                self.fetch(i);
            }
        }
    }

    fn fetch(&mut self, i: usize) {
        self.fetching += 1;
        self.notes.insert(i, Loading::Waiting);
        let (config, change) = (Arc::clone(&self.config), self.changes[i].clone());
        let sender = self.sender.clone();
        thread::spawn(move || {
            let notes = config
                .tool(&change.tool)
                .with_context(|| format!("[{}] is no longer in the config", change.tool))
                .and_then(|tool| notes::cached(tool, &change));
            let _ = sender.send(Message::Notes(i, notes));
        });
    }

    pub fn can_explain(&self) -> bool {
        self.config.settings.explain.is_some()
    }

    /// None until it is asked for.
    pub fn explanation(&self, i: usize) -> Option<&Loading<String>> {
        self.explanations.get(&i)
    }

    /// Asks what a change means for the user's config, once its notes are here.
    pub fn explain(&mut self, i: usize) {
        let notes = match self.notes.get(&i) {
            Some(Loading::Ready(notes)) => notes.clone(),
            Some(Loading::Failed(_)) => return drop(self.explanations.remove(&i)),
            Some(Loading::Waiting) | None => {
                self.explanations.insert(i, Loading::Waiting);
                return self.unexplained.push(i);
            }
        };
        self.explanations.insert(i, Loading::Waiting);
        let (config, change) = (Arc::clone(&self.config), self.changes[i].clone());
        let sender = self.sender.clone();
        thread::spawn(move || {
            let _ = sender.send(Message::Explanation(i, explain(&config, &change, &notes)));
        });
    }

    /// Marks everything up to now as read, for the next time.
    pub fn mark_read(&self) -> Result<()> {
        self.changes.last().map_or(Ok(()), |last| self.state.mark_seen(last.time))
    }
}
