//! Runs each tool's update once those it waits for are over, and follows it.

use std::collections::HashMap;
use std::fs::{self, File, TryLockError};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use rustix::process::{Pid, Signal, kill_process_group, setsid};

use crate::config::{Config, Tool};
use crate::history::{Change, State as Saved};
use crate::text::{clean_line, notice};
use crate::{look, shell};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Waiting,
    Running,
    Passed,
    Failed,
    Cancelled,
}

impl State {
    pub fn is_over(self) -> bool {
        !matches!(self, State::Waiting | State::Running)
    }
}

#[derive(Clone)]
pub struct Step {
    pub name: String,
    pub command: String,
    pub about: String,
    after: Vec<String>,
    pub can_cancel: bool,
    /// The check runs after everything else.
    is_check: bool,
}

pub struct Job {
    pub step: Step,
    pub state: State,
    pub log: Log,
    pub changes: Vec<Change>,
    /// Lines worth reading even though it passed.
    pub notices: Vec<String>,
    /// For a check that failed: what changed since it last passed.
    pub suspects: Vec<Change>,
    started: Option<Instant>,
    took: Duration,
    child: Option<Child>,
    /// Set once the command has ended, while its changes are being recorded.
    ending: Option<(State, JoinHandle<Result<Vec<Change>>>)>,
    cancelled: Option<Instant>,
    signals_sent: usize,
}

impl Job {
    fn new(step: Step, logs: &Path) -> Job {
        Job {
            state: State::Waiting,
            log: Log::new(logs.join(format!("{}.log", step.name))),
            changes: Vec::new(),
            notices: Vec::new(),
            suspects: Vec::new(),
            started: None,
            took: Duration::ZERO,
            child: None,
            ending: None,
            cancelled: None,
            signals_sent: 0,
            step,
        }
    }

    pub fn elapsed(&self) -> Duration {
        match self.started {
            Some(started) if self.state == State::Running => started.elapsed(),
            _ => self.took,
        }
    }

    pub fn is_cancelling(&self) -> bool {
        self.state == State::Running && self.cancelled.is_some()
    }
}

pub struct Runner {
    pub jobs: Vec<Job>,
    config: Arc<Config>,
    saved: Arc<Saved>,
    logs: PathBuf,
    /// Whether steps are cut off from the terminal. Off when there is no
    /// interface, where Ctrl-C has to reach them and they may ask for things.
    is_detached: bool,
    /// Tools still being read before anything updates, so what someone else
    /// changed since the last look is not put down to this run.
    looking: HashMap<String, JoinHandle<()>>,
    active: Duration,
    last_tick: Instant,
    /// Held for as long as this runs.
    _lock: File,
}

/// How long after a cancel each signal goes out.
const CANCEL_SIGNALS: [(Duration, Signal); 3] = [
    (Duration::ZERO, Signal::INT),
    (Duration::from_secs(3), Signal::TERM),
    (Duration::from_secs(8), Signal::KILL),
];

impl Runner {
    pub fn new(config: Arc<Config>, saved: Arc<Saved>, is_detached: bool) -> Result<Runner> {
        let lock = File::create(saved.path("update.lock"))?;
        match lock.try_lock() {
            Err(TryLockError::WouldBlock) => bail!("another update is still running"),
            Err(TryLockError::Error(error)) => return Err(error).context("could not lock"),
            Ok(()) => {}
        }
        let logs = saved.path("logs");
        fs::create_dir_all(&logs)
            .with_context(|| format!("could not create {}", logs.display()))?;
        let steps = config.tools.iter().filter_map(step).chain(check(&config));
        let jobs: Vec<Job> = steps.map(|step| Job::new(step, &logs)).collect();
        if jobs.is_empty() {
            bail!("nothing in the config has an `update` that can run here");
        }
        let looking = config.tools.iter().map(|tool| {
            let name = tool.name.clone();
            let (config, saved) = (Arc::clone(&config), Arc::clone(&saved));
            let handle = thread::spawn({
                let name = name.clone();
                move || {
                    // A failure is reported by the look after the update.
                    let _ = config.tool(&name).map(|tool| look::record(tool, &saved));
                }
            });
            (name, handle)
        });
        let looking = looking.collect();
        Ok(Runner {
            jobs,
            config,
            saved,
            logs,
            is_detached,
            looking,
            active: Duration::ZERO,
            last_tick: Instant::now(),
            _lock: lock,
        })
    }

    /// Starts and ends steps. Returns those that just ended.
    pub fn tick(&mut self) -> Vec<usize> {
        if !self.is_done() {
            self.active += self.last_tick.elapsed();
        }
        self.last_tick = Instant::now();
        self.looking.retain(|_, look| !look.is_finished());
        let ended = (0..self.jobs.len()).filter(|&i| self.poll(i)).collect();
        for i in 0..self.jobs.len() {
            let job = &self.jobs[i];
            if job.state == State::Waiting
                && !self.looking.contains_key(&job.step.name)
                && self.waits_for(i).is_empty()
            {
                self.start(i);
            }
        }
        ended
    }

    pub fn is_done(&self) -> bool {
        self.jobs.iter().all(|job| job.state.is_over())
    }

    pub fn passed(&self) -> bool {
        self.jobs.iter().all(|job| job.state == State::Passed)
    }

    pub fn changes(&self) -> impl Iterator<Item = &Change> {
        self.jobs.iter().flat_map(|job| &job.changes)
    }

    /// Time spent with steps to run, so leaving the interface open adds none.
    pub fn elapsed(&self) -> Duration {
        self.active
    }

    /// The steps a waiting one cannot start before.
    pub fn waits_for(&self, i: usize) -> Vec<&str> {
        let step = &self.jobs[i].step;
        self.jobs
            .iter()
            .map(|other| (other.state, &other.step))
            .filter(|(state, other)| {
                !state.is_over()
                    && !other.is_check
                    && (step.is_check || step.after.contains(&other.name))
            })
            .map(|(_, other)| other.name.as_str())
            .collect()
    }

    fn start(&mut self, i: usize) {
        let job = &mut self.jobs[i];
        job.log.restart();
        job.started = Some(Instant::now());
        match spawn(&job.step.command, &job.log.path, self.is_detached) {
            Ok(child) => {
                job.child = Some(child);
                job.state = State::Running;
            }
            Err(error) => {
                job.log.lines.push(format!("error: could not start: {error}"));
                job.state = State::Failed;
            }
        }
    }

    fn poll(&mut self, i: usize) -> bool {
        let job = &mut self.jobs[i];
        if job.state != State::Running {
            return false;
        }
        job.log.read_new();
        if let Some((state, recording)) = job.ending.take_if(|(_, handle)| handle.is_finished()) {
            match recording.join().expect("no panic") {
                Ok(changes) => job.changes.extend(changes),
                Err(error) => {
                    job.log.lines.push(format!("warning: could not tell what changed: {error:#}"));
                }
            }
            let hide = &self.config.settings.hide;
            let is_hidden = |line: &String| hide.iter().any(|text| line.contains(text));
            job.notices = job.log.all_lines().filter(|line| notice(line).is_some()).collect();
            job.notices.retain(|line| !is_hidden(line));
            job.took = job.elapsed();
            job.state = state;
            if job.step.is_check {
                if state == State::Passed {
                    if let Err(error) = self.saved.mark_checked() {
                        job.notices.push(format!("warning: {error:#}"));
                    }
                } else {
                    job.suspects = self.saved.since_check();
                }
            }
            return true;
        }
        let exit = job.child.as_mut().and_then(|child| child.try_wait().transpose());
        let Some(exit) = exit else {
            self.signal_cancelled(i);
            return false;
        };
        job.log.read_new();
        job.child = None;
        let state = match exit {
            Ok(status) if status.success() => State::Passed,
            _ if job.signals_sent > 0 => State::Cancelled,
            _ => State::Failed,
        };
        // Even one that failed can have changed something first.
        let (config, saved) = (Arc::clone(&self.config), Arc::clone(&self.saved));
        let name = job.step.name.clone();
        let recording = thread::spawn(move || {
            config.tool(&name).map_or(Ok(vec![]), |t| look::record(t, &saved))
        });
        job.ending = Some((state, recording));
        false
    }

    pub fn cancel(&mut self, i: usize) {
        let job = &mut self.jobs[i];
        match job.state {
            State::Waiting => job.state = State::Cancelled,
            State::Running if job.step.can_cancel && job.cancelled.is_none() => {
                job.cancelled = Some(Instant::now());
            }
            _ => {}
        }
    }

    pub fn cancel_all(&mut self) {
        for i in 0..self.jobs.len() {
            self.cancel(i);
        }
    }

    fn signal_cancelled(&mut self, i: usize) {
        let job = &mut self.jobs[i];
        let (Some(cancelled), Some(child)) = (job.cancelled, &job.child) else {
            return;
        };
        let due = CANCEL_SIGNALS.get(job.signals_sent).filter(|(at, _)| cancelled.elapsed() >= *at);
        if let Some(&(_, signal)) = due {
            job.signals_sent += 1;
            let _ = kill_process_group(Pid::from_child(child), signal);
        }
    }

    /// Runs a step that is over again, and then the check, whose answer it can
    /// change.
    pub fn retry(&mut self, i: usize) {
        for j in 0..self.jobs.len() {
            let job = &mut self.jobs[j];
            if job.state.is_over() && (i == j || job.step.is_check) {
                let changes = std::mem::take(&mut job.changes);
                *job = Job { changes, ..Job::new(job.step.clone(), &self.logs) };
            }
        }
    }

    pub fn retry_failed(&mut self) {
        for i in 0..self.jobs.len() {
            if matches!(self.jobs[i].state, State::Failed | State::Cancelled) {
                self.retry(i);
            }
        }
    }
}

fn step(tool: &Tool) -> Option<Step> {
    let command = tool.update.clone()?;
    let is_here = shell::is_installed(&command) && tool.when.as_deref().is_none_or(shell::passes);
    is_here.then(|| Step {
        name: tool.name.clone(),
        about: tool.about.clone().unwrap_or_else(|| command.clone()),
        command,
        after: tool.after.clone(),
        can_cancel: tool.can_cancel,
        is_check: false,
    })
}

fn check(config: &Config) -> Option<Step> {
    Some(Step {
        name: "health check".into(),
        about: "whether things still work".into(),
        command: config.settings.check.clone()?,
        after: Vec::new(),
        can_cancel: true,
        is_check: true,
    })
}

fn spawn(command: &str, log: &Path, is_detached: bool) -> std::io::Result<Child> {
    File::create(log)?;
    // Appending, or what a command writes by opening /dev/stderr again is
    // written over by its next line.
    let log = File::options().append(true).open(log)?;
    let mut command = shell::shell(command);
    command.stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log);
    if is_detached {
        // In a session of its own there is no terminal to find. sudo then fails
        // where it would ask for a password over the interface, and an
        // interactive shell cannot take the terminal over. It also leads a
        // process group, so a cancel reaches everything it started.
        #[expect(unsafe_code, reason = "setsid is safe to call between fork and exec")]
        unsafe {
            command.pre_exec(|| Ok(setsid().map(drop)?));
        }
    }
    command.spawn()
}

/// A step's log file, read as it grows.
pub struct Log {
    pub path: PathBuf,
    pub lines: Vec<String>,
    offset: u64,
    partial: Vec<u8>,
}

impl Log {
    fn new(path: PathBuf) -> Log {
        Log { path, lines: Vec::new(), offset: 0, partial: Vec::new() }
    }

    fn restart(&mut self) {
        *self = Log::new(std::mem::take(&mut self.path));
    }

    fn read_new(&mut self) {
        let mut new = Vec::new();
        let read = File::open(&self.path).and_then(|mut file| {
            // On Linux, `>/dev/stderr` empties the log.
            if file.metadata()?.len() < self.offset {
                self.offset = 0;
            }
            file.seek(SeekFrom::Start(self.offset))?;
            file.read_to_end(&mut new)
        });
        self.offset += read.unwrap_or(0) as u64;
        self.partial.append(&mut new);
        while let Some(end) = self.partial.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = self.partial.drain(..=end).collect();
            self.lines.push(clean_line(&line[..end]));
        }
    }

    /// The last line too, while it is still being written.
    pub fn all_lines(&self) -> impl Iterator<Item = String> {
        let partial = (!self.partial.is_empty()).then(|| clean_line(&self.partial));
        self.lines.iter().cloned().chain(partial)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    struct Sandbox {
        dir: TempDir,
    }

    impl Sandbox {
        fn new() -> Sandbox {
            Sandbox { dir: tempfile::tempdir().unwrap() }
        }

        fn try_runner(&self, config: &str) -> Result<Runner> {
            let config = config.replace("$D", self.dir.path().to_str().unwrap());
            let saved = Saved::open(self.dir.path().join("state")).unwrap();
            Runner::new(Arc::new(Config::parse(&config).unwrap()), Arc::new(saved), true)
        }

        /// A runner for a config in which $D is the sandbox's own folder. Tried
        /// until it starts, since a process another test is starting shares the
        /// last runner's lock until its exec.
        fn runner(&self, config: &str) -> Runner {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match self.try_runner(config) {
                    Ok(runner) => return runner,
                    Err(error) => assert!(Instant::now() < deadline, "{error}"),
                }
                thread::sleep(Duration::from_millis(5));
            }
        }

        fn read(&self, file: &str) -> String {
            fs::read_to_string(self.dir.path().join(file)).unwrap_or_default().trim().to_string()
        }
    }

    fn tick_until(runner: &mut Runner, condition: impl Fn(&Runner) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !condition(runner) {
            assert!(Instant::now() < deadline, "timed out");
            runner.tick();
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_step_starts_once_what_it_waits_for_is_over_even_if_that_failed() {
        let sandbox = Sandbox::new();
        let mut runner = sandbox.runner(
            "[last]\nafter = 'first'\nupdate = 'echo last >>$D/order'\n\
             [first]\nupdate = 'sleep 0.2; echo first >>$D/order; exit 1'",
        );
        tick_until(&mut runner, Runner::is_done);
        assert_eq!(sandbox.read("order"), "first\nlast");
        assert_eq!(runner.jobs[1].state, State::Failed);
        assert_eq!(runner.jobs[0].state, State::Passed);
    }

    #[test]
    fn a_step_is_credited_only_with_what_changed_while_it_ran() {
        let sandbox = Sandbox::new();
        let config = "[tool]\nversions = 'cat $D/list'\nupdate = 'echo jq 3 >$D/list; exit 1'";
        let list = sandbox.dir.path().join("list");
        fs::write(&list, "jq 1\n").unwrap();
        tick_until(&mut sandbox.runner(config), |runner| runner.looking.is_empty());
        fs::write(&list, "jq 2\n").unwrap();
        let mut runner = sandbox.runner(config);
        tick_until(&mut runner, Runner::is_done);
        let changes: Vec<_> = runner.jobs[0].changes.iter().map(Change::versions).collect();
        assert_eq!(changes, ["2 → 3"]);
        let all: Vec<_> = runner.saved.history().iter().map(Change::versions).collect();
        assert!(all.contains(&"1 → 2".to_string()), "{all:?}");
    }

    #[test]
    fn a_step_run_again_keeps_what_it_changed_the_first_time() {
        let sandbox = Sandbox::new();
        fs::write(sandbox.dir.path().join("list"), "jq 1\nfd 1\n").unwrap();
        let mut runner = sandbox.runner(
            "[tool]\nversions = 'cat $D/list'\n\
             update = 'if grep -q \"jq 2\" $D/list; then echo jq 2; echo fd 2; \
             else echo jq 2; echo fd 1; fi >$D/new; mv $D/new $D/list; grep -q \"fd 2\" $D/list'",
        );
        tick_until(&mut runner, Runner::is_done);
        assert_eq!(runner.jobs[0].state, State::Failed);
        runner.retry(0);
        tick_until(&mut runner, Runner::is_done);
        assert_eq!(runner.jobs[0].state, State::Passed);
        let changes: Vec<_> = runner.changes().map(|c| c.name.as_str()).collect();
        assert_eq!(changes, ["jq", "fd"]);
    }

    #[test]
    fn cancelling_a_step_ends_everything_it_started() {
        let sandbox = Sandbox::new();
        let mut runner = sandbox.runner(
            "[slow]\nupdate = '''sh -c 'echo $$ >$D/pid; exec sleep 30'; true'''\n\
             [next]\nafter = 'slow'\nupdate = 'echo ran >$D/next'",
        );
        tick_until(&mut runner, |_| !sandbox.read("pid").is_empty());
        runner.cancel(0);
        tick_until(&mut runner, Runner::is_done);
        assert_eq!(runner.jobs[0].state, State::Cancelled);
        assert_eq!(sandbox.read("next"), "ran");
        let pid = sandbox.read("pid").parse().ok().and_then(Pid::from_raw).unwrap();
        assert!(rustix::process::test_kill_process(pid).is_err(), "it outlived its step");
    }

    #[test]
    fn no_line_is_lost_when_a_command_opens_its_log_again() {
        let sandbox = Sandbox::new();
        let mut runner = sandbox.runner(
            "[tool]\nupdate = 'echo a long first line; echo second >>/dev/stderr; echo third; \
             until [ -e $D/seen ]; do sleep 0.01; done; echo hi >/dev/stderr; echo last'",
        );
        tick_until(&mut runner, |runner| runner.jobs[0].log.lines.len() == 3);
        fs::write(sandbox.dir.path().join("seen"), "").unwrap();
        tick_until(&mut runner, Runner::is_done);
        let lines = &runner.jobs[0].log.lines;
        assert_eq!(lines, &["a long first line", "second", "third", "hi", "last"]);
    }

    #[test]
    fn a_failed_check_names_what_changed_since_it_last_passed() {
        let sandbox = Sandbox::new();
        let list = sandbox.dir.path().join("list");
        let config = "[settings]\ncheck = '! grep -q broken $D/list'\n\
                      [tool]\nversions = 'cat $D/list'\nupdate = 'cp $D/next $D/list'";
        let suspects_after = |next: &str| {
            fs::write(sandbox.dir.path().join("next"), next).unwrap();
            let mut runner = sandbox.runner(config);
            tick_until(&mut runner, Runner::is_done);
            let check = runner.jobs.pop().unwrap();
            check
                .suspects
                .iter()
                .map(|c| format!("{} {}", c.name, c.versions()))
                .collect::<Vec<_>>()
        };
        fs::write(&list, "jq 1\nfd 1\n").unwrap();
        assert_eq!(suspects_after("jq 2\nfd 1\n"), [] as [&str; 0]);
        assert_eq!(suspects_after("jq 2\nfd 2-broken\n"), ["fd 1 → 2-broken"]);
        assert_eq!(suspects_after("jq 3\nfd 2-broken\n"), ["fd 1 → 2-broken", "jq 2 → 3"]);
    }

    #[test]
    fn a_warning_shows_from_a_step_that_passed_unless_it_is_hidden() {
        let sandbox = Sandbox::new();
        let mut runner = sandbox.runner(
            "[settings]\nhide = 'kernel'\n\
             [tool]\nupdate = 'echo Warning: old kernel; echo Warning: low disk; echo fine'",
        );
        tick_until(&mut runner, Runner::is_done);
        assert_eq!(runner.jobs[0].notices, ["Warning: low disk"]);
    }

    #[test]
    fn only_one_update_runs_at_a_time() {
        let sandbox = Sandbox::new();
        let config = "[tool]\nupdate = 'true'";
        let first = sandbox.runner(config);
        let second = sandbox.try_runner(config).err().unwrap();
        assert_eq!(second.to_string(), "another update is still running");
        drop(first);
        sandbox.runner(config);
    }
}
