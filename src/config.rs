//! config.toml: a table for each tool to follow, and one for settings. Nothing
//! else in the program knows any tool by name.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use anyhow::{Context, Result, bail};
use ratatui::style::Color;
use serde::Deserialize;
use serde::de::{Deserializer, Error, MapAccess, Visitor};

#[derive(Debug, Default)]
pub struct Config {
    /// In the order the file has them.
    pub tools: Vec<Tool>,
    pub settings: Settings,
}

/// The one table that is not a tool.
const SETTINGS: &str = "settings";

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// The most columns and rows the interface takes up.
    pub width: Option<u16>,
    pub height: Option<u16>,
    /// The background of the selected row. None swaps the text and background,
    /// which can be read in any theme.
    #[serde(deserialize_with = "colour")]
    pub highlight: Option<Color>,
    /// A command that fails where something installed no longer works, run after
    /// every update.
    pub check: Option<String>,
    /// Warnings with any of these in them are left in the log.
    #[serde(deserialize_with = "one_or_many")]
    pub hide: Vec<String>,
    /// A command that answers a prompt, such as a language model's own.
    pub explain: Option<String>,
    /// Folders of the user's config, in git repos, for `explain` to read.
    #[serde(deserialize_with = "one_or_many")]
    pub config: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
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
    /// The file in a package's repo to read for release notes, with `{version}`
    /// for the new version.
    pub changelog: Option<String>,
    /// A command that updates everything the tool has.
    pub update: Option<String>,
    /// What the update does, in a few words.
    pub about: Option<String>,
    /// The tools whose updates have to be over before this one's starts.
    #[serde(default, deserialize_with = "one_or_many")]
    pub after: Vec<String>,
    /// Whether the update is safe to stop half way.
    #[serde(default = "yes")]
    pub can_cancel: bool,
    /// Exceptions for single packages.
    #[serde(default)]
    pub package: BTreeMap<String, Package>,
    /// Whether this is the `check` from the settings, which runs after the rest.
    #[serde(skip)]
    pub is_check: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    /// These two in place of the tool's.
    pub source: Option<String>,
    pub changelog: Option<String>,
    /// What the user's config calls it, where that is not its name.
    pub config_name: Option<String>,
}

impl Tool {
    /// Whether there is anything to compare between looks.
    pub fn is_followed(&self) -> bool {
        self.versions.is_some() || !self.clones.is_empty()
    }

    pub fn source(&self, package: &str) -> Option<&str> {
        let own = self.package.get(package).and_then(|package| package.source.as_deref());
        own.or(self.source.as_deref())
    }

    pub fn changelog(&self, package: &str) -> Option<&str> {
        let own = self.package.get(package).and_then(|package| package.changelog.as_deref());
        own.or(self.changelog.as_deref())
    }

    pub fn config_name(&self, package: &str) -> Option<&str> {
        self.package.get(package)?.config_name.as_deref()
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
        let mut config: Config = toml::from_str(text)?;
        for tool in &config.tools {
            let is_plain = |c: char| c.is_alphanumeric() || "-_.".contains(c);
            if !tool.name.chars().all(is_plain) {
                bail!("[{}] has to be letters, numbers, dashes, or dots", tool.name);
            }
            if !tool.is_followed() && tool.update.is_none() {
                bail!("[{}] needs `versions`, `clones`, or `update`", tool.name);
            }
            if let Some(unknown) = tool.after.iter().find(|name| config.tool(name).is_none()) {
                bail!("[{}] runs after `{unknown}`, which is not in the config", tool.name);
            }
        }
        config.check_order()?;
        if let Some(command) = &config.settings.check {
            config.tools.push(Tool {
                name: "health check".into(),
                about: Some("whether things still work".into()),
                update: Some(command.clone()),
                after: config.tools.iter().map(|tool| tool.name.clone()).collect(),
                can_cancel: true,
                is_check: true,
                ..Tool::default()
            });
        }
        Ok(config)
    }

    /// Fails where tools wait for each other, since none would ever start.
    fn check_order(&self) -> Result<()> {
        let mut waiting: Vec<&Tool> = self.tools.iter().collect();
        while !waiting.is_empty() {
            let names: Vec<&str> = waiting.iter().map(|tool| tool.name.as_str()).collect();
            let waits = |tool: &&Tool| tool.after.iter().any(|name| names.contains(&name.as_str()));
            waiting.retain(waits);
            if waiting.len() == names.len() {
                bail!("these run after each other: {}", names.join(", "));
            }
        }
        Ok(())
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
                    if name == SETTINGS {
                        config.settings = map.next_value()?;
                    } else {
                        config.tools.push(Tool { name, ..map.next_value()? });
                    }
                }
                Ok(config)
            }
        }

        deserializer.deserialize_map(Tables)
    }
}

fn colour<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Color>, D::Error> {
    let text = String::deserialize(deserializer)?;
    let unknown = |_| D::Error::custom(format!("`{text}` is not a colour such as `#223249`"));
    text.parse().map(Some).map_err(unknown)
}

fn yes() -> bool {
    true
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
        assert_eq!(error, "[brew] needs `versions`, `clones`, or `update`");
    }

    #[test]
    fn an_update_that_could_never_start_is_refused() {
        let error = |text| Config::parse(text).unwrap_err().to_string();
        let circle = "[a]\nupdate = 'true'\n[b]\nafter = 'c'\nupdate = 'true'\n\
                      [c]\nafter = ['a', 'b']\nupdate = 'true'";
        assert_eq!(error(circle), "these run after each other: b, c");
        let typo = "[brew]\nupdate = 'true'\n[uv]\nafter = 'brwe'\nupdate = 'true'";
        assert_eq!(error(typo), "[uv] runs after `brwe`, which is not in the config");
    }

    #[test]
    fn the_example_config_is_valid() {
        let example = include_str!("../config.example.toml");
        assert!(Config::parse(example).unwrap().tool("brew").is_some());
        let commented = example.split_once("# [settings]").unwrap().1.replace("# ", "");
        let settings = Config::parse(&format!("[settings]{commented}")).unwrap().settings;
        assert!(settings.explain.is_some());
    }
}
