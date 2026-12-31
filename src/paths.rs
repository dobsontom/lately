//! Where files live, by the XDG base directories on every platform.

use std::env;
use std::path::PathBuf;

pub fn home() -> PathBuf {
    env::home_dir().unwrap_or_default()
}

pub fn config_file() -> PathBuf {
    base("XDG_CONFIG_HOME", ".config").join("config.toml")
}

pub fn cache_dir() -> PathBuf {
    base("XDG_CACHE_HOME", ".cache")
}

pub fn state_dir() -> PathBuf {
    base("XDG_STATE_HOME", ".local/state")
}

fn base(variable: &str, fallback: &str) -> PathBuf {
    // The specification has a relative path ignored.
    env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home().join(fallback))
        .join(env!("CARGO_PKG_NAME"))
}

/// A path with its leading `~` replaced.
pub fn expand(path: &str) -> String {
    match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            format!("{}{rest}", home().display())
        }
        _ => path.to_string(),
    }
}
