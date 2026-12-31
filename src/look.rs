//! A look at everything installed, recording what differs from the last one.

use anyhow::Result;

use crate::config::{Config, Tool};
use crate::history::{Change, State};
use crate::versions::{self, Versions};

#[derive(Default)]
pub struct Look {
    /// How many packages are followed, and from how many tools.
    pub packages: usize,
    pub tools: usize,
    pub warnings: Vec<String>,
}

impl Look {
    pub fn take(config: &Config, state: &State) -> Look {
        let mut look = Look::default();
        for (tool, read) in versions::read_all(&config.tools) {
            match read.and_then(|now| Ok((now.len(), save(tool, &now, state)?))) {
                Ok((packages, _)) => {
                    look.packages += packages;
                    look.tools += 1;
                }
                Err(error) => look.warnings.push(format!("{}: {error:#}", tool.name)),
            }
        }
        look
    }
}

/// The same for one tool, returning what differs.
pub fn record(tool: &Tool, state: &State) -> Result<Vec<Change>> {
    versions::read_if_here(tool).map_or(Ok(Vec::new()), |now| save(tool, &now?, state))
}

fn save(tool: &Tool, now: &Versions, state: &State) -> Result<Vec<Change>> {
    state.record(&tool.name, now, |change| versions::count_commits(tool, change))
}
