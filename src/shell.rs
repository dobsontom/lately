//! Running the config's commands.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;

use anyhow::{Context, Result, bail};

use crate::text::clean;

/// A command line for `sh`, with nothing to read. git would otherwise ask for a
/// password on the terminal itself, over whatever is drawn there.
pub fn shell(command: &str) -> Command {
    let mut shell = Command::new("sh");
    shell.args(["-c", command]).stdin(Stdio::null()).env("GIT_TERMINAL_PROMPT", "0");
    shell
}

/// What a command prints, or what it complained of where it fails.
pub fn capture(command: &mut Command) -> Result<String> {
    answer(command, "")
}

/// The same for a command that is sent something to read.
pub fn answer(command: &mut Command, input: &str) -> Result<String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("could not run {program}"))?;
    let mut stdin = child.stdin.take().expect("piped");
    // Sent while its output is read, since a command can stop reading until what
    // it has printed is taken.
    let output = thread::scope(|scope| {
        scope.spawn(move || stdin.write_all(input.as_bytes()));
        child.wait_with_output()
    })?;
    let printed = String::from_utf8_lossy(&output.stdout);
    let complaint = String::from_utf8_lossy(&output.stderr);
    // A pipe hides the failure of all but its last command, but not a complaint.
    let only_complains = printed.trim().is_empty() && !complaint.trim().is_empty();
    if !output.status.success() || only_complains {
        match [complaint.trim(), printed.trim()].into_iter().find(|text| !text.is_empty()) {
            Some(complaint) => bail!("{}", clean(complaint)),
            None => bail!("{program}: {}", output.status),
        }
    }
    Ok(printed.into_owned())
}

pub fn git(dir: &Path, args: &[&str]) -> Result<String> {
    capture(Command::new("git").arg("-C").arg(dir).args(args).env("GIT_TERMINAL_PROMPT", "0"))
}

/// Puts a package's name in a command or an address. The name comes from what a
/// command printed, so one that could mean something to a shell is refused.
pub fn fill(template: &str, name: &str) -> Result<String> {
    let is_plain = |c: char| c.is_alphanumeric() || "@/._+:~-".contains(c);
    if template.contains("{name}") && !name.chars().all(is_plain) {
        bail!("`{name}` is not a package name");
    }
    Ok(template.replace("{name}", name))
}

/// Whether the program a command line starts with is installed. A line that
/// starts with anything but a plain name is given the benefit of the doubt.
pub fn is_installed(command: &str) -> bool {
    let program = command.split_whitespace().next().unwrap_or_default();
    program.contains(['=', '$', '(', '\'', '"', '`', ';', '|', '&', '{'])
        || passes(&format!("command -v -- {program}"))
}

pub fn passes(test: &str) -> bool {
    let status = shell(test).stdout(Stdio::null()).stderr(Stdio::null()).status();
    status.is_ok_and(|status| status.success())
}
