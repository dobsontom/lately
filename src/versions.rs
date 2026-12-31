//! What a tool has installed, from its own listing or its git clones.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context, Result};

use crate::config::Tool;
use crate::{paths, shell};

/// Each package's version, by name.
pub type Versions = BTreeMap<String, String>;

/// Whether this machine has a tool, and what one of its commands runs.
pub fn is_here(tool: &Tool, command: Option<&str>) -> bool {
    command.is_none_or(shell::is_installed) && tool.when.as_deref().is_none_or(shell::passes)
}

pub fn read(tool: &Tool) -> Result<Versions> {
    let mut versions = Versions::new();
    if let Some(command) = &tool.versions {
        versions = parse(&tool.name, &shell::capture(&mut shell::shell(command))?);
    }
    for (name, clone) in clones(tool)? {
        let head = shell::git(&clone, &["rev-parse", "HEAD"])
            .with_context(|| format!("in {}", clone.display()))?;
        versions.insert(name, head.trim().to_string());
    }
    Ok(versions)
}

/// How many commits a clone moved forward by.
pub fn count_commits(
    tool: &Tool,
    name: &str,
    old: Option<&str>,
    new: Option<&str>,
) -> Option<usize> {
    let range = format!("{}..{}", old?, new?);
    let count = shell::git(&clone(tool, name)?, &["rev-list", "--count", &range]);
    count.ok()?.trim().parse().ok().filter(|&count| count > 0)
}

/// The clone a package runs from, if it does.
pub fn clone(tool: &Tool, name: &str) -> Option<PathBuf> {
    clones(tool).ok()?.remove(name)
}

fn clones(tool: &Tool) -> Result<BTreeMap<String, PathBuf>> {
    let mut clones = BTreeMap::new();
    for pattern in &tool.clones {
        let matches = glob::glob(&paths::expand(pattern))
            .with_context(|| format!("the glob `{pattern}` in [{}]", tool.name))?;
        let matches = matches.flatten().filter(|dir| dir.join(".git").exists());
        clones.extend(matches.filter_map(|dir| Some((dir.file_name()?.to_str()?.into(), dir))));
    }
    Ok(clones)
}

fn parse(tool: &str, listing: &str) -> Versions {
    listing.lines().filter_map(|line| parse_line(tool, line)).collect()
}

/// Reads `name version` with anything around it, `name@version`, or the version
/// alone that `tool --version` can print. A line with no version is a heading.
fn parse_line(tool: &str, line: &str) -> Option<(String, String)> {
    let mut words = line
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| "()[],:;\"'".contains(c)))
        .skip_while(|word| !word.contains(char::is_alphanumeric));
    let name = words.next()?;
    if is_version(name) {
        return Some((tool.into(), name.into()));
    }
    let rest: Vec<&str> = words.collect();
    let version = match rest[..] {
        [only] if only.contains(|c: char| c.is_ascii_digit()) || is_commit(only) => Some(only),
        _ => rest.iter().copied().find(|word| is_version(word)),
    };
    if let Some(version) = version {
        return Some((name.into(), version.into()));
    }
    let (name, version) = name.rsplit_once('@')?;
    (!name.is_empty() && is_version(version)).then(|| (name.into(), version.into()))
}

/// Numbers up to the first dot, so a name such as `7zip` is not one.
fn is_version(word: &str) -> bool {
    let major = word.trim_start_matches(['v', 'V']).split('.').next().unwrap_or_default();
    !major.is_empty() && major.chars().all(|c| c.is_ascii_digit())
}

pub fn short(version: &str) -> &str {
    if version.len() >= 40 && is_commit(version) { &version[..7] } else { version }
}

fn is_commit(version: &str) -> bool {
    version.len() >= 7 && version.chars().all(|c| c.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(listing: &str) -> Vec<(String, String)> {
        parse("tool", listing).into_iter().collect()
    }

    fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
        expected.iter().map(|&(name, version)| (name.into(), version.into())).collect()
    }

    #[test]
    fn a_listing_that_fails_inside_a_pipe_is_not_an_empty_one() {
        let look = |command: &str| {
            let versions = Some(command.to_string());
            read(&Tool { versions, ..Tool::default() })
        };
        let error = look("{ echo no network >&2; false; } | cat").unwrap_err();
        assert_eq!(error.to_string(), "no network");
        assert_eq!(look("true | cat").unwrap(), Versions::new());
    }

    #[test]
    fn package_managers_are_read_as_they_print() {
        let brew = "jq 1.8.2\npython@3.14 3.14.2_1\n";
        assert_eq!(parsed(brew), pairs(&[("jq", "1.8.2"), ("python@3.14", "3.14.2_1")]));
        let uv = "dbt-mcp v2.10.4\n- dbt-mcp\n";
        assert_eq!(parsed(uv), pairs(&[("dbt-mcp", "v2.10.4")]));
        let npm = "/usr/lib\n├── @scope/kit@2.0.1\n└── npm@11.21.3\n";
        assert_eq!(parsed(npm), pairs(&[("@scope/kit", "2.0.1"), ("npm", "11.21.3")]));
        let cargo = "ripgrep v14.1.0:\n    rg\n";
        assert_eq!(parsed(cargo), pairs(&[("ripgrep", "v14.1.0")]));
        let gem = "\n*** LOCAL GEMS ***\n\nbundler (default: 2.5.1)\ndebug (1.7.1)\n";
        assert_eq!(parsed(gem), pairs(&[("bundler", "2.5.1"), ("debug", "1.7.1")]));
        let snap = "Name    Version   Rev   Tracking\ncore22  20261106  2133  latest/stable\n";
        assert_eq!(parsed(snap), pairs(&[("core22", "20261106")]));
        let apt = "7zip 24.09\nlibc6:amd64 2.39-0ubuntu8\nvim 2:9.1.0016-1\n";
        let expected =
            [("7zip", "24.09"), ("libc6:amd64", "2.39-0ubuntu8"), ("vim", "2:9.1.0016-1")];
        assert_eq!(parsed(apt), pairs(&expected));
    }

    #[test]
    fn a_tool_can_print_only_its_own_version() {
        assert_eq!(parsed("2.1.358 (Claude Code)\n"), pairs(&[("tool", "2.1.358")]));
        assert_eq!(parsed("v26.15.1\n"), pairs(&[("tool", "v26.15.1")]));
        assert_eq!(parsed("tmux 3.8b\n"), pairs(&[("tmux", "3.8b")]));
    }

    #[test]
    fn a_commit_is_cut_short_and_a_date_is_not() {
        assert_eq!(short("f6a3e8d2c1b09f87e6d5c4b3a29180f7e6d5c4b3"), "f6a3e8d");
        assert_eq!(short("20261106"), "20261106");
    }
}
