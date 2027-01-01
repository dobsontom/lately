use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::config::Config;
use crate::history::Change;
use crate::paths;

/// Named for the version of this program too, since a new one can read or ask for
/// the contents differently.
pub fn file(folder: &str, config: &Config, change: &Change, depends_on: impl Hash) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    let Change { tool, name, old, new, .. } = change;
    let notes = config.tool(tool).map(|tool| (tool.source(name), tool.changelog(name)));
    (tool, old, new, notes, depends_on, env!("CARGO_PKG_VERSION")).hash(&mut hasher);
    let file = format!("{}-{:016x}.json", name.replace('/', "-"), hasher.finish());
    paths::cache_dir().join(folder).join(file)
}

pub fn read<T: DeserializeOwned>(file: &Path) -> Option<T> {
    serde_json::from_str(&fs::read_to_string(file).ok()?).ok()
}

/// Without a cache it is only slower, so a failure is not worth reporting.
pub fn write(file: &Path, contents: &impl Serialize) {
    let _ = fs::create_dir_all(file.parent().unwrap_or(file))
        .and_then(|()| fs::write(file, serde_json::to_string(contents).unwrap_or_default()));
}
