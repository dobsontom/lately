//! A step's log file, read as it grows.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Seek, SeekFrom};
use std::path::PathBuf;

use crate::text::clean_line;

pub struct Log {
    pub path: PathBuf,
    pub lines: Vec<String>,
    offset: u64,
    partial: Vec<u8>,
}

impl Log {
    pub fn new(path: PathBuf) -> Log {
        Log { path, lines: Vec::new(), offset: 0, partial: Vec::new() }
    }

    pub fn read_new(&mut self) -> io::Result<()> {
        let mut file = BufReader::new(File::open(&self.path)?);
        // On Linux, `>/dev/stderr` empties the log.
        if file.get_ref().metadata()?.len() < self.offset {
            self.offset = 0;
        }
        file.seek(SeekFrom::Start(self.offset))?;
        loop {
            self.offset += file.read_until(b'\n', &mut self.partial)? as u64;
            let Some(line) = self.partial.strip_suffix(b"\n") else {
                return Ok(());
            };
            self.lines.push(clean_line(line));
            self.partial.clear();
        }
    }

    /// Adds what the command did not print, below even an unfinished last line.
    pub fn add(&mut self, text: &str) {
        self.lines = self.all_lines().chain(text.lines().map(Into::into)).collect();
        self.partial.clear();
    }

    /// The last line too, while it is still being written.
    pub fn all_lines(&self) -> impl Iterator<Item = String> {
        let partial = (!self.partial.is_empty()).then(|| clean_line(&self.partial));
        self.lines.iter().cloned().chain(partial)
    }
}
