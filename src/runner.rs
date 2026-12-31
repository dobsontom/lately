//! Runs each tool's update once those it waits for are over, and follows it.

use std::fs::{self, File, TryLockError};
use std::io::{self, BufRead, BufReader, Seek, SeekFrom};
use std::mem;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use rustix::process::{Pid, Signal, kill_process_group, setsid};

use crate::config::{Config, Tool};
use crate::history::{Change, Store};
use crate::news::News;
use crate::text::{clean_line, notice};
use crate::{shell, versions};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    /// Not asked to run yet.
    Idle,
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

pub struct Job {
    pub tool: &'static Tool,
    /// Its tool, and those after it with no update of their own.
    looks_at: Vec<&'static Tool>,
    pub command: &'static str,
    pub state: State,
    pub log: Log,
    /// Lines worth reading even though it passed.
    pub notices: Vec<String>,
    /// For a check that failed: what changed since it last passed.
    pub suspects: Vec<Change>,
    /// How many changes there were before it last started.
    since: usize,
    /// The places in the news of what it changed, over every time it ran.
    pub changes: Vec<usize>,
    started: Instant,
    pub elapsed: Duration,
    child: Option<Child>,
    /// Set once the command has ended, while its changes are being recorded.
    ending: Option<State>,
    pub cancelled: Option<Instant>,
    signals_sent: usize,
}

impl Job {
    fn new(tool: &'static Tool, command: &'static str, log: PathBuf) -> Job {
        Job {
            state: State::Idle,
            log: Log::new(log),
            notices: Vec::new(),
            suspects: Vec::new(),
            since: 0,
            changes: Vec::new(),
            looks_at: vec![tool],
            started: Instant::now(),
            elapsed: Duration::ZERO,
            child: None,
            ending: None,
            cancelled: None,
            signals_sent: 0,
            tool,
            command,
        }
    }

    pub fn can_cancel(&self) -> bool {
        self.state == State::Waiting || self.state == State::Running && self.tool.can_cancel
    }

    fn is_looking(&self, news: &News) -> bool {
        self.looks_at.iter().any(|tool| news.is_looking_at(&tool.name))
    }
}

pub struct Runner {
    pub jobs: Vec<Job>,
    /// Finds the jobs, which runs commands from the config and so can take a while.
    finding: Option<JoinHandle<Vec<Job>>>,
    /// Whether steps are cut off from the terminal. Off when there is no
    /// interface, where Ctrl-C has to reach them and they may ask for things.
    is_detached: bool,
    /// Time spent with steps to run, so leaving the interface open adds none.
    pub elapsed: Duration,
    last_tick: Instant,
    store: &'static Store,
    /// Held from the first step this runs until it is closed.
    lock: Option<File>,
}

/// How long after a cancel each signal goes out.
const CANCEL_SIGNALS: [(Duration, Signal); 3] = [
    (Duration::ZERO, Signal::INT),
    (Duration::from_secs(3), Signal::TERM),
    (Duration::from_secs(8), Signal::KILL),
];

impl Runner {
    pub fn new(config: &'static Config, store: &'static Store, is_detached: bool) -> Runner {
        let logs = store.path("logs");
        let job = move |tool: &'static Tool| {
            let command = tool.update.as_deref()?;
            let can_run = tool.is_check || versions::is_here(tool, Some(command));
            let mut job = Job::new(tool, command, logs.join(format!("{}.log", tool.name)));
            let follows =
                |other: &&Tool| other.update.is_none() && other.after.contains(&tool.name);
            job.looks_at.extend(config.tools.iter().filter(follows));
            can_run.then_some(job)
        };
        let finding = thread::spawn(move || {
            thread::scope(|scope| {
                let looks: Vec<_> =
                    config.tools.iter().map(|tool| scope.spawn(|| job(tool))).collect();
                looks.into_iter().filter_map(|look| look.join().expect("no panic")).collect()
            })
        });
        Runner {
            jobs: Vec::new(),
            finding: Some(finding),
            is_detached,
            elapsed: Duration::ZERO,
            last_tick: Instant::now(),
            store,
            lock: None,
        }
    }

    fn wait_for_jobs(&mut self) {
        if let Some(finding) = self.finding.take() {
            self.jobs = finding.join().expect("no panic");
        }
    }

    /// Runs a step that is not running, or all of them, and then the check, whose
    /// answer any of them can change.
    pub fn run(&mut self, step: Option<usize>) -> Result<()> {
        self.wait_for_jobs();
        if self.jobs.is_empty() {
            bail!("nothing in the config has an `update` that can run here");
        }
        if self.lock.is_none() {
            let lock = File::create(self.store.path("update.lock"))?;
            match lock.try_lock() {
                Err(TryLockError::WouldBlock) => bail!("another update is still running"),
                result => result.context("could not lock")?,
            }
            let logs = self.store.path("logs");
            fs::create_dir_all(&logs)
                .with_context(|| format!("could not create {}", logs.display()))?;
            self.lock = Some(lock);
        }
        for i in 0..self.jobs.len() {
            let job = &self.jobs[i];
            let is_asked = step.is_none_or(|step| step == i) || job.tool.is_check;
            if job.state.is_over() && is_asked {
                self.reset(i);
            }
        }
        Ok(())
    }

    /// Starts and ends steps. One whose tool is still being looked at waits, so
    /// what someone else changed since the last look is not put down to it.
    pub fn tick(&mut self, news: &mut News) {
        if self.finding.as_ref().is_some_and(JoinHandle::is_finished) {
            self.wait_for_jobs();
        }
        if !self.is_done() {
            self.elapsed += self.last_tick.elapsed();
        }
        self.last_tick = Instant::now();
        for i in 0..self.jobs.len() {
            let job = &self.jobs[i];
            match job.state {
                State::Running => self.poll(i, news),
                State::Waiting if !job.is_looking(news) && self.waits_for(i).is_empty() => {
                    self.start(i, news.items.len());
                }
                _ => {}
            }
        }
    }

    pub fn is_done(&self) -> bool {
        self.jobs.iter().all(|job| job.state.is_over())
    }

    pub fn has_run(&self) -> bool {
        self.jobs.iter().any(|job| job.state != State::Idle)
    }

    pub fn passed(&self) -> bool {
        self.jobs.iter().all(|job| matches!(job.state, State::Idle | State::Passed))
    }

    /// The steps a waiting one cannot start before.
    pub fn waits_for(&self, i: usize) -> Vec<&str> {
        let after = &self.jobs[i].tool.after;
        let is_awaited = |job: &&Job| !job.state.is_over() && after.contains(&job.tool.name);
        self.jobs.iter().filter(is_awaited).map(|job| job.tool.name.as_str()).collect()
    }

    fn start(&mut self, i: usize, changes_before: usize) {
        let job = &mut self.jobs[i];
        job.since = changes_before;
        job.started = Instant::now();
        match spawn(job.command, &job.log.path, self.is_detached) {
            Ok(child) => {
                job.child = Some(child);
                job.state = State::Running;
            }
            Err(error) => {
                job.log.add(&format!("error: could not start: {error}"));
                job.state = State::Failed;
            }
        }
    }

    fn poll(&mut self, i: usize, news: &mut News) {
        let job = &mut self.jobs[i];
        job.elapsed = job.started.elapsed();
        // Two looks at one tool could record the older versions last.
        let is_looking = job.is_looking(news);
        let child = job.child.as_mut().filter(|_| !is_looking);
        let exit = child.and_then(|child| child.try_wait().transpose());
        let _ = job.log.read_new();
        if let Some(exit) = exit {
            job.child = None;
            job.ending = Some(match exit {
                Ok(status) if status.success() => State::Passed,
                _ if job.signals_sent > 0 => State::Cancelled,
                _ => State::Failed,
            });
            // Even one that failed can have changed something first.
            job.looks_at.iter().for_each(|tool| news.look_at(tool));
        }
        if let (Some(cancelled), Some(child)) = (job.cancelled, &job.child)
            && let Some(&(after, signal)) = CANCEL_SIGNALS.get(job.signals_sent)
            && cancelled.elapsed() >= after
        {
            job.signals_sent += 1;
            let _ = kill_process_group(Pid::from_child(child), signal);
        }
        if !job.is_looking(news)
            && let Some(state) = job.ending.take()
        {
            self.end(i, state, news);
        }
    }

    fn end(&mut self, i: usize, state: State, news: &mut News) {
        // A step run again while the check ran can have changed its answer.
        let is_outdated = self.jobs.iter().any(|other| other.started > self.jobs[i].started);
        let known: Vec<usize> = self.jobs.iter().flat_map(|job| job.changes.clone()).collect();
        let job = &mut self.jobs[i];
        if job.tool.is_check && job.cancelled.is_none() && is_outdated {
            return self.reset(i);
        }
        let new = job.since..news.items.len();
        for tool in &job.looks_at {
            let is_its = |i: &usize| news.items[*i].change.tool == tool.name && !known.contains(i);
            job.changes.extend(new.clone().filter(is_its));
            if let Some(error) = news.failures.remove(tool.name.as_str()) {
                let name = &tool.name;
                job.log.add(&format!("warning: could not tell what changed in {name}: {error}"));
            }
        }
        let hide = &news.config.settings.hide;
        let is_hidden = |line: &str| hide.iter().any(|text| line.contains(text));
        let is_notice = |line: &String| notice(line).is_some() && !is_hidden(line);
        job.notices = job.log.all_lines().filter(is_notice).collect();
        job.state = state;
        if !job.tool.is_check {
            return;
        }
        if state == State::Passed {
            if let Err(error) = news.store.mark_checked() {
                job.notices.push(format!("warning: {error:#}"));
            }
        } else if let Some(checked) = news.store.checked() {
            let changes = news.items.iter().map(|item| &item.change);
            job.suspects = changes.filter(|change| change.time > checked).cloned().collect();
        }
    }

    pub fn cancel(&mut self, i: usize) {
        let job = &mut self.jobs[i];
        if job.state == State::Waiting {
            job.state = State::Cancelled;
        } else if job.can_cancel() {
            job.cancelled.get_or_insert_with(Instant::now);
        }
    }

    pub fn cancel_all(&mut self) {
        for i in 0..self.jobs.len() {
            self.cancel(i);
        }
    }

    fn reset(&mut self, i: usize) {
        let job = &mut self.jobs[i];
        *job = Job {
            state: State::Waiting,
            changes: mem::take(&mut job.changes),
            looks_at: mem::take(&mut job.looks_at),
            ..Job::new(job.tool, job.command, job.log.path.clone())
        };
    }

    pub fn retry_failed(&mut self) -> Result<()> {
        for i in 0..self.jobs.len() {
            if matches!(self.jobs[i].state, State::Failed | State::Cancelled) {
                self.run(Some(i))?;
            }
        }
        Ok(())
    }
}

fn spawn(command: &str, log: &Path, is_detached: bool) -> io::Result<Child> {
    File::create(log)?;
    // Appending, or what a command writes by opening /dev/stderr again is
    // written over by its next line.
    let log = File::options().append(true).open(log)?;
    let mut command = shell::shell(command);
    command.stdout(log.try_clone()?).stderr(log);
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

    /// Adds what the command did not print, below even an unfinished last line.
    fn add(&mut self, text: &str) {
        self.lines = self.all_lines().chain(text.lines().map(Into::into)).collect();
        self.partial.clear();
    }

    fn read_new(&mut self) -> io::Result<()> {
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

        fn idle_runner(&self, config: &str) -> (Runner, News) {
            let config = config.replace("$D", self.dir.path().to_str().unwrap());
            let store = Store::open(self.dir.path().join("state")).unwrap();
            let (config, store) =
                (Box::leak(Box::new(Config::parse(&config).unwrap())), Box::leak(Box::new(store)));
            (Runner::new(config, store, true), News::load(config, store))
        }

        fn try_runner(&self, config: &str) -> Result<(Runner, News)> {
            let (mut runner, news) = self.idle_runner(config);
            runner.run(None)?;
            Ok((runner, news))
        }

        /// A runner for a config in which $D is the sandbox's own folder. Tried
        /// until it starts, since a process another test is starting shares the
        /// last runner's lock until its exec.
        fn runner(&self, config: &str) -> (Runner, News) {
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

    fn tick_until(runner: &mut Runner, news: &mut News, condition: impl Fn(&Runner) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !condition(runner) {
            assert!(Instant::now() < deadline, "timed out");
            news.tick();
            runner.tick(news);
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn changes(job: &Job, news: &News) -> Vec<String> {
        let changes = job.changes.iter().map(|&i| &news.items[i].change);
        changes.map(|change| format!("{} {}", change.name, change.versions())).collect()
    }

    #[test]
    fn a_step_starts_once_what_it_waits_for_is_over_even_if_that_failed() {
        let sandbox = Sandbox::new();
        let (mut runner, mut news) = sandbox.runner(
            "[first]\nupdate = 'sleep 0.2; echo first >>$D/order; exit 1'\n\
             [last]\nafter = 'first'\nupdate = 'echo last >>$D/order'",
        );
        tick_until(&mut runner, &mut news, Runner::is_done);
        assert_eq!(sandbox.read("order"), "first\nlast");
        assert_eq!(runner.jobs[0].state, State::Failed);
        assert_eq!(runner.jobs[1].state, State::Passed);
    }

    #[test]
    fn a_step_is_credited_only_with_what_changed_while_it_ran() {
        let sandbox = Sandbox::new();
        let config = "[tool]\nversions = 'cat $D/list'\nupdate = 'echo jq 3 >$D/list; exit 1'";
        let list = sandbox.dir.path().join("list");
        fs::write(&list, "jq 1\n").unwrap();
        let (mut runner, mut news) = sandbox.runner(config);
        news.wait();
        fs::write(&list, "jq 2\n").unwrap();
        let mut news = News::load(news.config, news.store);
        tick_until(&mut runner, &mut news, Runner::is_done);
        assert_eq!(changes(&runner.jobs[0], &news), ["jq 2 → 3"]);
        let all: Vec<_> = news.store.history().iter().map(Change::versions).collect();
        assert!(all.contains(&"1 → 2".to_string()), "{all:?}");
    }

    #[test]
    fn a_step_keeps_its_changes_when_another_look_records_them_first() {
        let sandbox = Sandbox::new();
        let list = sandbox.dir.path().join("list");
        fs::write(&list, "jq 1\n").unwrap();
        let (mut runner, mut news) = sandbox.runner(
            "[tool]\nversions = 'cat $D/list'\n\
             update = 'echo jq 2 >$D/list; until [ -e $D/go ]; do sleep 0.01; done'",
        );
        tick_until(&mut runner, &mut news, |_| sandbox.read("list") == "jq 2");
        News::load(news.config, news.store).wait();
        assert_eq!(news.store.history().len(), 1);
        fs::write(sandbox.dir.path().join("go"), "").unwrap();
        tick_until(&mut runner, &mut news, Runner::is_done);
        assert_eq!(changes(&runner.jobs[0], &news), ["jq 1 → 2"]);
    }

    #[test]
    fn a_tool_without_an_update_is_looked_at_after_each_step_it_names() {
        let sandbox = Sandbox::new();
        fs::write(sandbox.dir.path().join("list"), "python 1\n").unwrap();
        let (mut runner, mut news) = sandbox.runner(
            "[first]\nupdate = 'echo python 2 >$D/list'\n\
             [second]\nafter = 'first'\nupdate = 'echo python 3 >$D/list'\n\
             [python]\nafter = ['first', 'second']\nversions = 'cat $D/list'",
        );
        tick_until(&mut runner, &mut news, Runner::is_done);
        let credited: Vec<_> = runner.jobs.iter().map(|job| changes(job, &news)).collect();
        assert_eq!(credited, [["python 1 → 2"], ["python 2 → 3"]]);
    }

    #[test]
    fn a_step_run_again_keeps_what_it_changed_the_first_time() {
        let sandbox = Sandbox::new();
        fs::write(sandbox.dir.path().join("list"), "jq 1\nfd 1\n").unwrap();
        let (mut runner, mut news) = sandbox.runner(
            "[tool]\nversions = 'cat $D/list'\n\
             update = 'if grep -q \"jq 2\" $D/list; then echo jq 2; echo fd 2; \
             else echo jq 2; echo fd 1; fi >$D/new; mv $D/new $D/list; grep -q \"fd 2\" $D/list'",
        );
        tick_until(&mut runner, &mut news, Runner::is_done);
        assert_eq!(runner.jobs[0].state, State::Failed);
        runner.run(Some(0)).unwrap();
        assert_eq!(changes(&runner.jobs[0], &news), ["jq 1 → 2"]);
        tick_until(&mut runner, &mut news, Runner::is_done);
        assert_eq!(runner.jobs[0].state, State::Passed);
        assert_eq!(changes(&runner.jobs[0], &news), ["jq 1 → 2", "fd 1 → 2"]);
    }

    #[test]
    fn a_check_runs_again_after_a_step_run_again_while_it_ran() {
        let sandbox = Sandbox::new();
        let (mut runner, mut news) = sandbox.runner(
            "[settings]\ncheck = 'echo check >>$D/order; until [ -e $D/go ]; do sleep 0.01; done'\n\
             [tool]\nupdate = 'echo tool >>$D/order'",
        );
        tick_until(&mut runner, &mut news, |_| sandbox.read("order") == "tool\ncheck");
        runner.run(Some(0)).unwrap();
        tick_until(&mut runner, &mut news, |runner| {
            sandbox.read("order") == "tool\ncheck\ntool" && runner.jobs[0].state.is_over()
        });
        fs::write(sandbox.dir.path().join("go"), "").unwrap();
        tick_until(&mut runner, &mut news, Runner::is_done);
        assert_eq!(sandbox.read("order"), "tool\ncheck\ntool\ncheck");
    }

    #[test]
    fn nothing_runs_until_asked_and_then_only_that_step_and_the_check() {
        let sandbox = Sandbox::new();
        let (mut runner, mut news) = sandbox.idle_runner(
            "[settings]\ncheck = 'echo check >>$D/order'\n\
             [first]\nupdate = 'echo first >>$D/order'\n\
             [second]\nafter = 'first'\nupdate = 'echo second >>$D/order'",
        );
        news.wait();
        runner.tick(&mut news);
        assert!(!runner.has_run());
        runner.run(Some(1)).unwrap();
        tick_until(&mut runner, &mut news, Runner::is_done);
        assert_eq!(sandbox.read("order"), "second\ncheck");
        assert!(runner.passed());
    }

    #[test]
    fn cancelling_a_step_ends_everything_it_started() {
        let sandbox = Sandbox::new();
        let (mut runner, mut news) = sandbox.runner(
            "[slow]\nupdate = '''sh -c 'echo $$ >$D/pid; exec sleep 30'; true'''\n\
             [next]\nafter = 'slow'\nupdate = 'echo ran >$D/next'",
        );
        tick_until(&mut runner, &mut news, |_| !sandbox.read("pid").is_empty());
        runner.cancel(0);
        tick_until(&mut runner, &mut news, Runner::is_done);
        assert_eq!(runner.jobs[0].state, State::Cancelled);
        assert_eq!(sandbox.read("next"), "ran");
        let pid = sandbox.read("pid").parse().ok().and_then(Pid::from_raw).unwrap();
        assert!(rustix::process::test_kill_process(pid).is_err(), "it outlived its step");
    }

    #[test]
    fn no_line_is_lost_when_a_command_opens_its_log_again() {
        let sandbox = Sandbox::new();
        let (mut runner, mut news) = sandbox.runner(
            "[tool]\nupdate = 'echo a long first line; echo second >>/dev/stderr; echo third; \
             until [ -e $D/seen ]; do sleep 0.01; done; echo hi >/dev/stderr; echo last'",
        );
        tick_until(&mut runner, &mut news, |runner| runner.jobs[0].log.lines.len() == 3);
        fs::write(sandbox.dir.path().join("seen"), "").unwrap();
        tick_until(&mut runner, &mut news, Runner::is_done);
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
            let (mut runner, mut news) = sandbox.runner(config);
            tick_until(&mut runner, &mut news, Runner::is_done);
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
        let (mut runner, mut news) = sandbox.runner(
            "[settings]\nhide = 'kernel'\n\
             [tool]\nupdate = 'echo Warning: old kernel; echo Warning: low disk; echo fine'",
        );
        tick_until(&mut runner, &mut news, Runner::is_done);
        assert_eq!(runner.jobs[0].notices, ["Warning: low disk"]);
    }

    #[test]
    fn why_a_listing_failed_is_added_below_the_log() {
        let sandbox = Sandbox::new();
        let (mut runner, mut news) = sandbox.runner(
            "[tool]\nversions = '''printf '\\033[31mno list\\033[0m\\ntry again\\n' >&2; exit 1'''\n\
             update = 'printf unfinished'",
        );
        tick_until(&mut runner, &mut news, Runner::is_done);
        let lines = &runner.jobs[0].log.lines;
        let warning = "warning: could not tell what changed in tool: no list";
        assert_eq!(lines, &["unfinished", warning, "try again"]);
        assert_eq!(runner.jobs[0].notices, [warning]);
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
