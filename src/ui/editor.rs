use std::env;
use std::io::{self, Write};
use std::process::Command;
use std::sync::Arc;
use std::thread;

use anyhow::{Context, Result, bail};
use ratatui::DefaultTerminal;
use signal_hook::consts::SIGINT;
use signal_hook::flag;

use super::RUN_TICK;

pub fn open(
    terminal: &mut DefaultTerminal,
    ending: &str,
    text: &str,
    tick: impl FnMut(),
) -> Result<()> {
    let mut file = tempfile::Builder::new().prefix("lately-").suffix(ending).tempfile()?;
    file.write_all(text.as_bytes())?;
    let set = |name| env::var(name).ok().filter(|editor| !editor.trim().is_empty());
    let editor = set("VISUAL").or_else(|| set("EDITOR")).unwrap_or_else(|| "vi".into());
    // The shell splits up an editor that is set with options, such as `code --wait`.
    let mut command = Command::new("sh");
    command.args(["-c", &format!("{editor} \"$0\"")]).arg(file.path());

    // Ctrl-C in the editor would otherwise end this too. Handled and not ignored,
    // since the editor would inherit that.
    flag::register(SIGINT, Arc::default())?;
    terminal.show_cursor()?;
    ratatui::try_restore()?;
    let closed = run(&mut command, tick);
    *terminal = ratatui::try_init()?;
    if !closed.with_context(|| format!("could not run `{editor}`"))? {
        bail!("`{editor}` failed");
    }
    Ok(())
}

fn run(command: &mut Command, mut tick: impl FnMut()) -> io::Result<bool> {
    let mut child = command.spawn()?;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        tick();
        thread::sleep(RUN_TICK);
    }
}
