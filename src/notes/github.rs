//! Reading a project's releases, files, and commits from GitHub.

use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use ureq::Agent;
use ureq::config::RedirectAuthHeaders;
use ureq::tls::{RootCerts, TlsConfig};

use crate::shell;

const MAX_BODY: u64 = 64 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Repo(String);

#[derive(Deserialize)]
pub struct Release {
    pub tag_name: String,
    pub body: Option<String>,
    pub draft: bool,
    pub prerelease: bool,
}

#[derive(Deserialize)]
struct Entry {
    name: String,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct Comparison {
    commits: Vec<Commit>,
}

#[derive(Deserialize)]
struct Commit {
    commit: Message,
}

#[derive(Deserialize)]
struct Message {
    message: String,
}

impl Repo {
    /// The repo a text is most likely about: the one with the package's name, or
    /// else the first to be mentioned.
    pub fn mentioned_in(text: &str, package: &str) -> Option<Repo> {
        let plain = |name: &str| name.to_lowercase().replace(['-', '_', '.'], "");
        // A package URL, the standard way to name a package from anywhere.
        let text = text.replace("pkg:github/", "https://github.com/");
        let repos: Vec<Repo> = text.split("github.com").skip(1).filter_map(Repo::parse).collect();
        let named = repos.iter().find(|repo| plain(repo.name()) == plain(package));
        named.or(repos.first()).cloned()
    }

    /// From what follows `github.com` in an address.
    fn parse(path: &str) -> Option<Repo> {
        // Paths of GitHub's own, and the one owner whose repos hold other
        // projects' packages.
        const NOT_OWNERS: [&str; 6] =
            ["apps", "features", "homebrew", "orgs", "sponsors", "user-attachments"];
        let is_part = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
        let (owner, rest) = path.strip_prefix(['/', ':'])?.split_once('/')?;
        let name = rest.split(|c| !is_part(c)).next()?.trim_end_matches('.');
        let name = name.strip_suffix(".git").unwrap_or(name);
        let is_repo = !owner.is_empty() && owner.chars().all(is_part) && !name.is_empty();
        (is_repo && !NOT_OWNERS.contains(&owner.to_lowercase().as_str()))
            .then(|| Repo(format!("{owner}/{name}")))
    }

    fn name(&self) -> &str {
        self.0.split('/').next_back().unwrap_or_default()
    }

    pub fn url(&self) -> String {
        format!("https://github.com/{}", self.0)
    }

    /// Through git, which GitHub does not count against an hourly limit.
    pub fn tags(&self) -> Result<Vec<String>> {
        let refs = shell::capture(
            Command::new("git")
                .args(["ls-remote", "--tags", "--refs", &self.url()])
                .env("GIT_TERMINAL_PROMPT", "0"),
        )?;
        Ok(refs.lines().filter_map(|line| Some(line.split_once("refs/tags/")?.1.into())).collect())
    }

    /// The newest, newest first.
    pub fn releases(&self, count: usize) -> Result<Vec<Release>> {
        api(&format!("repos/{}/releases?per_page={count}", self.0))
    }

    /// The names of the files at the top of the repo.
    pub fn files(&self, tag: &str) -> Result<Vec<String>> {
        let entries: Vec<Entry> = api(&format!("repos/{}/contents?ref={tag}", self.0))?;
        Ok(entries.into_iter().filter(|e| e.kind == "file").map(|e| e.name).collect())
    }

    pub fn file(&self, tag: &str, path: &str) -> Result<String> {
        get(&format!("https://raw.githubusercontent.com/{}/{tag}/{path}", self.0))
    }

    /// The first line of each commit between two tags, newest first.
    pub fn commits(&self, old: &str, new: &str) -> Result<Vec<String>> {
        let comparison: Comparison = api(&format!("repos/{}/compare/{old}...{new}", self.0))?;
        let first_line =
            |c: Commit| c.commit.message.lines().next().unwrap_or_default().to_string();
        Ok(comparison.commits.into_iter().rev().map(first_line).collect())
    }
}

fn api<T: DeserializeOwned>(path: &str) -> Result<T> {
    let mut request = agent()
        .get(format!("https://api.github.com/{path}"))
        .header("Accept", "application/vnd.github+json");
    if let Some(token) = token() {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    let mut response = request.call().context("could not reach GitHub")?;
    let status = response.status();
    if matches!(status.as_u16(), 403 | 429) {
        let left = response.headers().get("x-ratelimit-remaining");
        if left.is_some_and(|left| left == "0") {
            bail!("GitHub's hourly limit is used up, which a token in GITHUB_TOKEN raises");
        }
    }
    if !status.is_success() {
        bail!("GitHub answered {status} for {path}");
    }
    let body = read(&mut response)?;
    serde_json::from_str(&body).with_context(|| format!("GitHub's answer for {path}"))
}

/// Any address, with nothing of the user's sent along.
pub fn get(url: &str) -> Result<String> {
    let mut response = agent().get(url).call().with_context(|| format!("could not reach {url}"))?;
    if !response.status().is_success() {
        return Err(anyhow!("{url} answered {}", response.status()));
    }
    read(&mut response)
}

fn read(response: &mut ureq::http::Response<ureq::Body>) -> Result<String> {
    Ok(response.body_mut().with_config().limit(MAX_BODY).read_to_string()?)
}

fn agent() -> &'static Agent {
    static AGENT: OnceLock<Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        // The system's certificates, since a company network can add its own.
        let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build();
        Agent::config_builder()
            .tls_config(tls)
            .user_agent(concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION")))
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            // GitHub redirects a renamed repo to its new address.
            .redirect_auth_headers(RedirectAuthHeaders::SameHost)
            .build()
            .new_agent()
    })
}

/// From the environment, or from GitHub's own command line tool if it is signed
/// in. Everything here is public, so having none only lowers the hourly limit.
fn token() -> Option<&'static str> {
    static TOKEN: OnceLock<Option<String>> = OnceLock::new();
    let find = || {
        let set = |name| std::env::var(name).ok();
        set("GITHUB_TOKEN")
            .or_else(|| set("GH_TOKEN"))
            .or_else(|| shell::capture(Command::new("gh").args(["auth", "token"])).ok())
            .map(|token| token.trim().to_string())
            .filter(|token| !token.is_empty())
    };
    TOKEN.get_or_init(find).as_deref()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_repo_is_found_in_whatever_a_package_manager_prints() {
        let find = |text, package| Repo::mentioned_in(text, package).map(|repo| repo.0);
        let brew = r#"{"tap":"homebrew/core","ruby_source":"https://github.com/Homebrew/core/x.rb",
            "homepage":"https://jqlang.github.io/jq/","urls":{"stable":{"url":
            "https://github.com/jqlang/jq/releases/download/jq-1.8.2/jq-1.8.2.tar.gz"}}}"#;
        assert_eq!(find(brew, "jq").unwrap(), "jqlang/jq");
        let pypi = r#"{"description":"Uses [mcp](https://github.com/modelcontextprotocol/python-sdk)",
            "project_urls":{"Source":"https://github.com/dbt-labs/dbt_mcp.git"}}"#;
        assert_eq!(find(pypi, "dbt-mcp").unwrap(), "dbt-labs/dbt_mcp");
        assert_eq!(find("git@github.com:sharkdp/fd.git", "fd-find").unwrap(), "sharkdp/fd");
        assert_eq!(find("https://github.com/sponsors/sharkdp https://zsh.org", "zsh"), None);
        assert_eq!(find("pkg:github/mvdan/sh@v3.13.1", "shfmt").unwrap(), "mvdan/sh");
        let gdb = r#"{"homepage":"https://www.gnu.org/software/gdb/","resolves":[{"type":"defect",
            "id":"https://github.com/Homebrew/homebrew-core/issues/224294"}]}"#;
        assert_eq!(find(gdb, "gdb"), None);
    }
}
