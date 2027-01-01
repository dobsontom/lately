<div align="center">

# Lately

_“I have of late, but wherefore I know not …”_

Update all your developer tools with one command, and know what each release means for your config.

[![crates.io](https://img.shields.io/crates/v/lately)](https://crates.io/crates/lately)
[![CI](https://img.shields.io/github/actions/workflow/status/dobsontom/lately/ci.yml?branch=main&label=CI)](https://github.com/dobsontom/lately/actions/workflows/ci.yml)

</div>

Lately runs any update you can script, from Homebrew to Neovim plugins to DBeaver, then shows you
what changed beside the release notes.

Press <kbd>Shift</kbd>+<kbd>C</kbd>, and a language model of your choice checks them against your
own config, and tells you what to change:

![Sixteen tools updating side by side, then the release notes for what changed, and what they mean for the user's config](assets/demo.svg)

[Installation](#installation) • [Usage](#usage) • [Configuration](#configuration)

## Features

- Treats a tool you add like any other. Give it a command that lists versions and a link to a GitHub
  repo, and it gets release notes and config checks too.
- Finds the release notes for every version since the one you had, from the project's GitHub
  releases, its changelog, or its commits, and marks likely breaking changes.
- [Checks your config](#checking-your-config) with any language model that has a command. Lately
  finds the parts about the tool, and the model says which settings to change and which new features
  are worth adopting. Press <kbd>Shift</kbd>+<kbd>C</kbd> to check everything new at once. Nothing
  is sent until you ask.
- Runs a check of yours after every update, such as whether Neovim still opens. If it fails, you see
  what has changed since it last passed.
- Sees changes made outside it too, whether by you, another program, or a tool updating itself.
- Runs updates side by side, in the order you need. You can cancel one or run it again while the
  others carry on.
- Picks out the warnings, and keeps the log of each tool's last update.

## Installation

Lately runs on Linux and macOS, and needs Git.

```sh
brew install dobsontom/tap/lately
```

You can also build it with `cargo install lately`, which needs Rust 1.91 or later, or download it
with `cargo binstall lately`. Each [release](https://github.com/dobsontom/lately/releases/latest)
has the binaries too, and a script that installs the right one.

Start with `lately`. It writes [a config](config.example.toml) that covers common tools, from
Homebrew and npm to VS Code extensions and Claude Code, for you to read through and edit. It also
records the versions you have, so that it can show what changes from then on.

## Usage

| Command         | Does                                                        |
| --------------- | ----------------------------------------------------------- |
| `lately`        | shows the latest changes, beside their release notes        |
| `lately NAME`   | shows only that tool, or packages with `NAME` in their name |
| `lately update` | runs your updates, and shows what they changed              |

Press <kbd>u</kbd> to run your updates, <kbd>m</kbd> to show older changes, and <kbd>?</kbd> to see
the other keys and what the symbols mean. To copy from a log or some release notes, press
<kbd>e</kbd> to open them in your `$EDITOR`. `lately up` and `lately upgrade` do the same as
`lately update`.

An update leaves a summary behind when you close it:

```console
$ lately update
! neovim  0.12.7 → 0.13.0  breaking change
  jq      1.8.1 → 1.8.2
  ruff    0.15.0 → 0.15.1
✓ 3 updated · 2.0s · lately for details
```

Without a terminal, `lately` prints what is new since you last looked, and `lately NAME` prints the
release notes for the last change to that package. `lately update` exits with 1 if anything failed.

## Configuration

`~/.config/lately/config.toml` has a table for each tool. Name them as you like, and give each at
least one of `versions`, `clones`, and `update`:

```toml
[brew]
versions = "brew list --versions"
source = "brew info --json=v2 {name}"
update = "brew upgrade"

[tmux-plugins]
clones = "~/.tmux/plugins/*"

[dbeaver]
versions = "dpkg-query --show dbeaver-ce"
source = "https://github.com/dbeaver/dbeaver"
update = "./update-dbeaver.sh"
```

Commands run with `sh`, from the config's own folder. A tool that isn't installed is skipped.

| Option       | Set it to                                                                        |
| ------------ | -------------------------------------------------------------------------------- |
| `versions`   | a command that lists what is installed                                           |
| `clones`     | a glob, or a list of them, matching Git clones to follow by commit               |
| `source`     | an address, or a command that prints one, leading to a package's GitHub repo     |
| `changelog`  | the file in that repo with the release notes, if they aren't found without it    |
| `update`     | a command that updates everything the tool has                                   |
| `about`      | a few words on what the update does, to show in place of the command             |
| `after`      | the tools above this one whose updates have to finish before its own starts      |
| `can_cancel` | `false` if the update isn't safe to cancel half way                              |
| `when`       | a shell test that has to pass for the tool to be used, such as `test -d ~/.tmux` |
| `package`    | [exceptions for single packages](#exceptions-for-a-package)                      |

`versions` can print `name version` or `name@version` on each line, with anything around them, or
only a version, as many tools do for `--version`.

`source` has `{name}` replaced by the package's name. What it leads to doesn't have to be a GitHub
page. A registry's JSON works, for instance, since Lately looks for GitHub addresses in it.

Lately looks for a changelog itself where a project's releases say too little. Set `changelog` for
one it can't find, with `{version}` for the new version if each has a file of its own.

If one tool's update changes another tool too, the second needs no `update` of its own. Name the
first in its `after`, and Lately looks for changes once that update has finished.

### Exceptions for a package

```toml
[brew]
package.neovim = { changelog = "runtime/doc/news.txt", config_name = "nvim" }
```

| Option                | Set it to                                           |
| --------------------- | --------------------------------------------------- |
| `source`, `changelog` | what to use for this package in place of the tool's |
| `config_name`         | the word to search your config for, if not its name |

### Settings

The `[settings]` table is for everything that isn't about one tool:

| Option            | Set it to                                                                                   |
| ----------------- | ------------------------------------------------------------------------------------------- |
| `width`, `height` | the most columns and rows to take up (160 and 50 by default)                                |
| `highlight`       | the selected row's background, such as `#223249` (by default, its text and background swap) |
| `check`           | a command to run after every update, which fails if something no longer works               |
| `hide`            | text, or a list of it, that marks a warning as one not to show again                        |
| `explain`         | a command that reads a prompt and prints an answer, such as `claude --print`                |
| `config`          | the folders, each in a Git repo, with the config `explain` is about                         |

### Checking your config

![A list of new changes, with jj's open: a setting in the user's config has been removed, so it says to delete it](assets/changes.svg)

Set the command for your language model, and the folder your config is in, which has to be in a Git
repo:

```toml
[settings]
explain = "claude --print"
config = "~/dotfiles"
```

Then press <kbd>c</kbd> to check whether the open release notes affect you, or
<kbd>Shift</kbd>+<kbd>C</kbd> to check all those in the list that you haven't checked yet, newest
first. Press <kbd>m</kbd> first to include older ones, or quit to stop.

Each check searches `config` for the package's name, or its `config_name`, as a whole word and
without an ending such as `-nightly`. It sends the `explain` command:

- the release notes
- every file with that name, or in a folder with it
- the lines around each mention in your other files

Nothing is sent until you press one of those keys, or for a package that your config doesn't
mention. Markdown is skipped, and files Git doesn't track are never sent, as that is where secrets
tend to be. At most 300 kB of your config is sent, and the answer says so if there was more.

Lately keeps the answers, and doesn't notice if your config changes. Press <kbd>c</kbd> to check one
again.

## Files

Lately keeps what it has seen in `~/.local/state/lately`, along with the log of each tool's last
update, and the release notes and answers it has fetched in `~/.cache/lately`. It follows
`XDG_CONFIG_HOME`, `XDG_STATE_HOME`, and `XDG_CACHE_HOME`.

## Troubleshooting

### Updates that need a password

Updates have no terminal to ask for one on, so `sudo` fails straight away if it needs a password.
Either allow that one command without a password in `sudoers`, or leave out that tool's `update` and
run it yourself. Lately still sees what changed.

### GitHub's hourly limit

GitHub allows 60 requests an hour without a token. Lately uses the one in `GITHUB_TOKEN` or
`GH_TOKEN`, or the [GitHub CLI](https://cli.github.com)'s if you're signed in to it, and sends it
only to GitHub's API.

## Development

`cargo test` runs the tests, which need Git but no network. [prek](https://github.com/j178/prek)
runs them as Git hooks, along with Clippy, rustfmt, and [oxfmt](https://oxc.rs).

## Licence

[MIT](LICENSE)
