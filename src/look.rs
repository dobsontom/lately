//! A look at everything installed, recording what differs from the last one.

use crate::config::Config;
use crate::history::State;
use crate::versions;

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
            let recorded = read.and_then(|now| {
                look.packages += now.len();
                state.record(&tool.name, &now, |change| versions::count_commits(tool, change))
            });
            match recorded {
                Ok(_) => look.tools += 1,
                Err(error) => look.warnings.push(format!("{}: {error:#}", tool.name)),
            }
        }
        look
    }
}
