//! Running the config's commands.

use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::paths;

/// A command line for `sh`, with nothing to read. git would otherwise ask for a
/// password on the terminal itself, over whatever is drawn there.
pub fn shell(command: &str) -> Command {
    let mut shell = Command::new("sh");
    shell.args(["-c", command]).stdin(Stdio::null()).env("GIT_TERMINAL_PROMPT", "0");
    shell
}

/// What a command prints, or what it complained of where it fails.
pub fn capture(command: &mut Command) -> Result<String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let output = command
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("could not run {program}"))?;
    if !output.status.success() {
        let complaint = String::from_utf8_lossy(&output.stderr);
        match complaint.trim() {
            "" => bail!("{program}: {}", output.status),
            complaint => bail!("{complaint}"),
        }
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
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
    let Some(program) = command.split_whitespace().next() else {
        return false;
    };
    if program.contains(['=', '$', '(', '\'', '"', '`', ';', '|', '&', '{']) {
        return true;
    }
    Command::new("sh")
        .args(["-c", "command -v -- \"$1\"", "sh", &paths::expand(program)])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

pub fn passes(test: &str) -> bool {
    shell(test)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}
