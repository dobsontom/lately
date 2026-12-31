//! A look at everything installed, recording what differs from the last one.

use std::thread::{self, JoinHandle};

use anyhow::Result;

use crate::config::{Config, Tool};
use crate::history::{Change, Store};
use crate::versions;

/// One tool being looked at, and what differs.
pub type Recording = JoinHandle<Result<Vec<Change>>>;

#[derive(Default)]
pub struct Look {
    reading: Vec<(&'static str, Recording)>,
    pub warnings: Vec<String>,
}

impl Look {
    pub fn start(config: &'static Config, store: &'static Store) -> Look {
        let reading = config.tools.iter().map(|tool| (tool.name.as_str(), record(tool, store)));
        Look { reading: reading.collect(), warnings: Vec::new() }
    }

    /// Returns whether any tool's was over since the last time.
    pub fn tick(&mut self) -> bool {
        self.end(Recording::is_finished)
    }

    pub fn wait(&mut self) {
        self.end(|_| true);
    }

    fn end(&mut self, is_ready: impl Fn(&Recording) -> bool) -> bool {
        let before = self.reading.len();
        for (tool, recording) in self.reading.extract_if(.., |(_, recording)| is_ready(recording)) {
            if let Err(error) = recording.join().expect("no panic") {
                self.warnings.push(format!("{tool}: {error:#}"));
            }
        }
        self.reading.len() < before
    }

    pub fn is_over(&self) -> bool {
        self.reading.is_empty()
    }

    pub fn is_reading(&self, tool: &str) -> bool {
        self.reading.iter().any(|(name, _)| *name == tool)
    }
}

pub fn record(tool: &'static Tool, store: &'static Store) -> Recording {
    thread::spawn(move || {
        if !tool.is_followed() || !versions::is_here(tool, tool.versions.as_deref()) {
            return Ok(Vec::new());
        }
        store.record(tool, &versions::read(tool)?)
    })
}
