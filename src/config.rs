//! config.toml: a table for each tool to follow. Nothing else in the program
//! knows any tool by name.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor};

#[derive(Debug, Default)]
pub struct Config {
    /// In the order the file has them.
    pub tools: Vec<Tool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    #[serde(skip)]
    pub name: String,
    /// A command listing what is installed.
    pub versions: Option<String>,
    /// Globs matching git clones, each followed by its commit.
    #[serde(default, deserialize_with = "one_or_many")]
    pub clones: Vec<String>,
    /// A shell test that has to pass for the tool to be followed.
    pub when: Option<String>,
    /// An address, or a command printing one, that leads to a package's GitHub
    /// repo, with `{name}` for the package.
    pub source: Option<String>,
    /// Exceptions for single packages.
    #[serde(default)]
    pub package: BTreeMap<String, Package>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    /// In place of the tool's.
    pub source: Option<String>,
    /// The file in its repo to read for release notes, with `{version}` for the
    /// new version.
    pub changelog: Option<String>,
}

impl Tool {
    pub fn source(&self, package: &str) -> Option<&str> {
        let own = self.package.get(package).and_then(|package| package.source.as_deref());
        own.or(self.source.as_deref())
    }

    pub fn changelog(&self, package: &str) -> Option<&str> {
        self.package.get(package)?.changelog.as_deref()
    }
}

impl Config {
    pub fn tool(&self, name: &str) -> Option<&Tool> {
        self.tools.iter().find(|tool| tool.name == name)
    }

    pub fn load(path: &Path) -> Result<Config> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("could not read {}", path.display()))?;
        Config::parse(&text).with_context(|| format!("in {}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Config> {
        let config: Config = toml::from_str(text)?;
        for tool in &config.tools {
            if tool.versions.is_none() && tool.clones.is_empty() {
                bail!("[{}] needs `versions` or `clones`", tool.name);
            }
        }
        Ok(config)
    }
}

/// By hand, since a flattened map loses the line an error is on.
impl<'de> Deserialize<'de> for Config {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Config, D::Error> {
        struct Tables;

        impl<'de> Visitor<'de> for Tables {
            type Value = Config;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a table for each tool")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Config, A::Error> {
                let mut config = Config::default();
                while let Some(name) = map.next_key::<String>()? {
                    config.tools.push(Tool { name, ..map.next_value()? });
                }
                Ok(config)
            }
        }

        deserializer.deserialize_map(Tables)
    }
}

fn one_or_many<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged, expecting = "expected a string or a list of strings")]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }

    Ok(match OneOrMany::deserialize(deserializer)? {
        OneOrMany::One(text) => vec![text],
        OneOrMany::Many(texts) => texts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_keep_the_order_of_the_file() {
        let config = Config::parse(
            "[zsh]\nclones = '~/.zsh/*'\n[brew]\nversions = 'brew list --versions'\n\
             [apt]\nclones = ['a', 'b']",
        )
        .unwrap();
        let names: Vec<_> = config.tools.iter().map(|tool| tool.name.as_str()).collect();
        assert_eq!(names, ["zsh", "brew", "apt"]);
        assert_eq!(config.tools[2].clones, ["a", "b"]);
    }

    #[test]
    fn a_mistake_is_reported_with_its_line() {
        let error = Config::parse("[brew]\nversion = 'brew list'").unwrap_err().to_string();
        assert!(error.contains("line 2") && error.contains("unknown field `version`"), "{error}");
        let error = Config::parse("[brew]").unwrap_err().to_string();
        assert_eq!(error, "[brew] needs `versions` or `clones`");
    }
}
