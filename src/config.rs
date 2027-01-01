//! A tool's own needs go in its table of config.toml, not in code. The README
//! describes each option.

use std::collections::BTreeMap;
use std::fmt;

use anyhow::{Result, bail};
use ratatui::style::Color;
use serde::Deserialize;
use serde::de::{Deserializer, Error, MapAccess, Visitor};

const SETTINGS: &str = "settings";

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub width: Option<u16>,
    pub height: Option<u16>,
    /// None swaps the text and background, which can be read in any theme.
    #[serde(deserialize_with = "colour")]
    pub highlight: Option<Color>,
    pub check: Option<String>,
    #[serde(deserialize_with = "one_or_many")]
    pub hide: Vec<String>,
    pub explain: Option<String>,
    #[serde(deserialize_with = "one_or_many")]
    pub config: Vec<String>,
}

impl Settings {
    pub fn hides(&self, line: &str) -> bool {
        self.hide.iter().any(|text| line.contains(text))
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub source: Option<String>,
    pub changelog: Option<String>,
    pub config_name: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tool {
    #[serde(skip)]
    pub name: String,
    pub versions: Option<String>,
    #[serde(deserialize_with = "one_or_many")]
    pub clones: Vec<String>,
    pub source: Option<String>,
    pub changelog: Option<String>,
    pub update: Option<String>,
    pub about: Option<String>,
    #[serde(deserialize_with = "one_or_many")]
    pub after: Vec<String>,
    #[serde(default = "yes")]
    pub can_cancel: bool,
    pub when: Option<String>,
    pub package: BTreeMap<String, Package>,
    #[serde(skip)]
    pub is_check: bool,
}

impl Tool {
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

#[derive(Debug, Default)]
pub struct Config {
    pub tools: Vec<Tool>,
    pub settings: Settings,
}

impl Config {
    pub fn parse(text: &str) -> Result<Config> {
        let mut config: Config = toml::from_str(text)?;
        for (i, tool) in config.tools.iter().enumerate() {
            let is_plain = |c: char| c.is_alphanumeric() || "-_.".contains(c);
            if !tool.name.chars().all(is_plain) {
                bail!("[{}] has to be letters, numbers, dashes, underscores, or dots", tool.name);
            }
            if !tool.is_followed() && tool.update.is_none() {
                bail!("[{}] needs `versions`, `clones`, or `update`", tool.name);
            }
            // Only those above it, so that no two can wait for each other.
            let is_above = |name: &str| config.tools[..i].iter().any(|tool| tool.name == name);
            if let Some(other) = tool.after.iter().find(|name| !is_above(name)) {
                bail!("[{}] runs after `{other}`, which has to be above it", tool.name);
            }
        }
        if let Some(command) = &config.settings.check {
            config.tools.push(Tool {
                name: "health check".into(),
                update: Some(command.clone()),
                about: Some("whether things still work".into()),
                after: config.tools.iter().map(|tool| tool.name.clone()).collect(),
                can_cancel: true,
                is_check: true,
                ..Tool::default()
            });
        }
        Ok(config)
    }

    pub fn tool(&self, name: &str) -> Option<&Tool> {
        self.tools.iter().find(|tool| tool.name == name)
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

fn yes() -> bool {
    true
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
        let circle = "[b]\nafter = 'c'\nupdate = 'true'\n[c]\nafter = 'b'\nupdate = 'true'";
        assert_eq!(error(circle), "[b] runs after `c`, which has to be above it");
        let typo = "[brew]\nupdate = 'true'\n[uv]\nafter = 'brwe'\nupdate = 'true'";
        assert_eq!(error(typo), "[uv] runs after `brwe`, which has to be above it");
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
