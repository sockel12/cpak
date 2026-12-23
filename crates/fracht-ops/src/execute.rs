//! Runs the out-of-date actions of a build plan, several at a time.

use std::collections::VecDeque;
use std::fs;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::SystemTime;

use fracht_core::compiler::HeaderReport;
use fracht_core::environment::{self, ToolEnvironment};
use fracht_core::plan::{Action, BuildPlan, CommandSpec, Step};
use fracht_core::{depfile, layout};

use crate::fingerprint::{self, Fingerprint, Snapshot, Verdict};
use crate::fsx::{self, FileLock, IoError};
use crate::tools;

pub struct Options<'a> {
    pub jobs: usize,
    /// One for each action of the plan, by its place.
    pub salts: Vec<Salt<'a>>,
}

/// What invalidates the output of an action besides its command.
#[derive(Clone, Copy, Debug)]
pub struct Salt<'a> {
    /// For a build step: such as the compiler's version.
    pub build: &'a str,
    /// What the tools of `[[generate]]` steps get besides a build step's
    /// environment; its fingerprint invalidates their outputs.
    pub tools: &'a ToolEnvironment,
}

/// Receives events from worker threads.
pub trait Progress: Sync {
    fn started(&self, action: &Action);
    /// What a successful action printed, typically warnings.
    fn diagnostics(&self, action: &Action, output: &str);
    /// What an action that was up to date printed when it last ran. Called
    /// after the build, from one thread, in the order of the plan.
    fn repeated(&self, action: &Action, output: &str);
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub executed: usize,
    pub fresh: usize,
}

#[derive(Debug)]
pub struct Failure {
    /// The action's index in the plan.
    pub action: usize,
    pub title: String,
    pub command: CommandSpec,
    pub output: String,
    pub reason: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ExecuteError {
    #[error("{}", summarize(.0))]
    Failed(Vec<Failure>),
    /// With the actions that failed while others still ran.
    #[error("{}", with_failures(.error, .failures))]
    Io { error: IoError, failures: Vec<Failure> },
    #[error(
        "fracht failed internally: the plan has {actions} steps, but {salts} salts were given\n  \
         this is a bug of fracht; please report it"
    )]
    Unsalted { actions: usize, salts: usize },
}

impl ExecuteError {
    pub fn failures(&self) -> &[Failure] {
        match self {
            Self::Failed(failures) | Self::Io { failures, .. } => failures,
            Self::Unsalted { .. } => &[],
        }
    }
}

fn summarize(failures: &[Failure]) -> String {
    let lines: Vec<String> = failures
        .iter()
        .map(|failure| match failure.reason.split_once('\n') {
            Some((reason, advice)) => format!("{} failed ({reason})\n{advice}", failure.title),
            None => format!("{} failed ({})", failure.title, failure.reason),
        })
        .collect();
    lines.join("\n")
}

fn with_failures(error: &IoError, failures: &[Failure]) -> String {
    if failures.is_empty() {
        return error.to_string();
    }
    format!("{}\n{error}", summarize(failures))
}

/// Held while a build directory is in use, so two builds cannot interleave.
pub type BuildLock = FileLock;

pub fn lock_build_dir(dir: &Path, on_wait: impl FnOnce()) -> Result<BuildLock, IoError> {
    fsx::lock(&dir.join(layout::BUILD_LOCK_FILE), on_wait)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Cleaned {
    NoBuildDir,
    /// `build` is a file, or a link that leads out of the package; nothing was touched.
    LeftAlone,
    /// fracht's output is gone. `kept` names what else was in the directory,
    /// which is removed only if nothing was.
    Removed {
        kept: Vec<String>,
        dir_removed: bool,
    },
}

/// Removes what fracht wrote into the `build/` directory of the package at
/// `root`, waiting for a build that uses it to finish.
pub fn clean_build_dir(root: &Path, on_wait: impl FnOnce()) -> Result<Cleaned, IoError> {
    let dir = root.join(layout::BUILD_DIR);
    let metadata = match fs::symlink_metadata(&dir) {
        Ok(metadata) => metadata,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(Cleaned::NoBuildDir),
        Err(source) => return Err(fsx::error("inspect", &dir)(source)),
    };
    let is_link = metadata.file_type().is_symlink();
    let inside_package = || match (fs::canonicalize(&dir), fs::canonicalize(root)) {
        (Ok(target), Ok(root)) => target.is_dir() && target.starts_with(root),
        _ => false,
    };
    if (is_link && !inside_package()) || (!is_link && !metadata.is_dir()) {
        return Ok(Cleaned::LeftAlone);
    }

    let lock = lock_build_dir(&dir, on_wait)?;
    for output in layout::BUILD_OUTPUTS.into_iter().filter(|&o| o != layout::BUILD_LOCK_FILE) {
        let path = dir.join(output);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() => fsx::remove_dir_all(&path)?,
            Ok(_) => fsx::remove_file(&path)?,
            Err(_) => {}
        }
    }
    let mut kept = Vec::new();
    for entry in fs::read_dir(&dir).map_err(fsx::error("list", &dir))? {
        let name = entry.map_err(fsx::error("list", &dir))?.file_name();
        if name != layout::BUILD_LOCK_FILE {
            kept.push(name.to_string_lossy().into_owned());
        }
    }
    kept.sort();
    fsx::remove_file(&dir.join(layout::BUILD_LOCK_FILE))?;
    drop(lock);
    // A link stays, as the user made it; a build started meanwhile keeps the directory.
    let dir_removed = !is_link && kept.is_empty() && fs::remove_dir(&dir).is_ok();
    Ok(Cleaned::Removed { kept, dir_removed })
}

/// Read by CMake 3.12 and newer as the number of jobs for the builds it drives.
const CMAKE_JOBS_VARIABLE: &str = "CMAKE_BUILD_PARALLEL_LEVEL";

struct Queue {
    ready: VecDeque<usize>,
    running: usize,
    /// True while an action runs that uses all the jobs by itself.
    exclusive: bool,
    /// Per action: how many of the actions it waits for have not finished.
    waiting_for: Vec<usize>,
    /// Per action: whether one of its needs was executed in this run.
    need_executed: Vec<bool>,
    unfinished: usize,
    summary: Summary,
    /// What the up-to-date actions printed when they last ran, by index.
    repeated: Vec<(usize, String)>,
    failures: Vec<Failure>,
    error: Option<IoError>,
}

impl Queue {
    fn stopped(&self) -> bool {
        self.unfinished == 0 || !self.failures.is_empty() || self.error.is_some()
    }

    /// The next action to start, if one may start now. An external build
    /// runs alone, because it starts as many jobs as this executor does.
    fn next(&mut self, actions: &[Action]) -> Option<usize> {
        if self.exclusive {
            return None;
        }
        let external = self.ready.iter().position(|&index| actions[index].step.is_external());
        let index = match external {
            // What is running finishes first; nothing new is started meanwhile.
            Some(_) if self.running > 0 => return None,
            Some(position) => self.ready.remove(position)?,
            None => self.ready.pop_front()?,
        };
        self.running += 1;
        self.exclusive = actions[index].step.is_external();
        Some(index)
    }
}

pub fn execute(
    plan: &BuildPlan,
    options: &Options<'_>,
    progress: &dyn Progress,
) -> Result<Summary, ExecuteError> {
    let actions = &plan.actions;
    if options.salts.len() != actions.len() {
        let (actions, salts) = (actions.len(), options.salts.len());
        return Err(ExecuteError::Unsalted { actions, salts });
    }
    // Per action: the actions that wait for it, and whether its running makes them stale.
    let mut dependents: Vec<Vec<(usize, bool)>> = vec![Vec::new(); actions.len()];
    for (index, action) in actions.iter().enumerate() {
        for &need in &action.needs {
            dependents[need].push((index, true));
        }
        for &before in &action.after {
            dependents[before].push((index, false));
        }
    }
    let waiting_for: Vec<usize> =
        actions.iter().map(|action| action.needs.len() + action.after.len()).collect();
    let queue = Mutex::new(Queue {
        ready: (0..actions.len()).filter(|&index| waiting_for[index] == 0).collect(),
        running: 0,
        exclusive: false,
        waiting_for,
        need_executed: vec![false; actions.len()],
        unfinished: actions.len(),
        summary: Summary::default(),
        repeated: Vec::new(),
        failures: Vec::new(),
        error: None,
    });
    let wake = Condvar::new();

    let worker = || {
        loop {
            let (index, forced) = {
                let mut queue = lock(&queue);
                loop {
                    if queue.stopped() {
                        return;
                    }
                    if let Some(index) = queue.next(actions) {
                        break (index, queue.need_executed[index]);
                    }
                    queue = wake.wait(queue).unwrap_or_else(PoisonError::into_inner);
                }
            };
            let salt = &options.salts[index];
            let outcome =
                perform_guarded(index, &actions[index], forced, salt, options.jobs, progress);

            let mut queue = lock(&queue);
            queue.unfinished -= 1;
            queue.running -= 1;
            queue.exclusive = false;
            match outcome {
                Ok(performed) => {
                    let executed = matches!(performed, Performed::Executed);
                    match performed {
                        Performed::Executed => queue.summary.executed += 1,
                        Performed::Fresh(printed) => {
                            queue.summary.fresh += 1;
                            if !printed.is_empty() {
                                queue.repeated.push((index, printed));
                            }
                        }
                    }
                    for &(dependent, forcing) in &dependents[index] {
                        queue.need_executed[dependent] |= executed && forcing;
                        queue.waiting_for[dependent] -= 1;
                        if queue.waiting_for[dependent] == 0 {
                            queue.ready.push_back(dependent);
                        }
                    }
                }
                Err(Stop::Failure(failure)) => queue.failures.push(*failure),
                Err(Stop::Io(error)) => queue.error = Some(error),
            }
            wake.notify_all();
        }
    };
    thread::scope(|scope| {
        for _ in 0..options.jobs.clamp(1, actions.len().max(1)) {
            scope.spawn(worker);
        }
    });

    let mut queue = queue.into_inner().unwrap_or_else(PoisonError::into_inner);
    queue.repeated.sort_by_key(|(index, _)| *index);
    for (index, printed) in &queue.repeated {
        progress.repeated(&actions[*index], printed);
    }
    if let Some(error) = queue.error {
        return Err(ExecuteError::Io { error, failures: queue.failures });
    }
    if !queue.failures.is_empty() {
        return Err(ExecuteError::Failed(queue.failures));
    }
    Ok(queue.summary)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A worker that panicked leaves the queue consistent: it is only changed under the lock.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

enum Performed {
    Executed,
    /// Up to date; with what the action printed when it last ran.
    Fresh(String),
}

enum Stop {
    Failure(Box<Failure>),
    Io(IoError),
}

impl From<IoError> for Stop {
    fn from(error: IoError) -> Self {
        Self::Io(error)
    }
}

/// A panic is a failure of its action, like any other: the remaining
/// workers must learn that it ended, or they would wait for it forever.
fn perform_guarded(
    index: usize,
    action: &Action,
    forced: bool,
    salt: &Salt<'_>,
    jobs: usize,
    progress: &dyn Progress,
) -> Result<Performed, Stop> {
    let performed = || perform(index, action, forced, salt, jobs, progress);
    panic::catch_unwind(AssertUnwindSafe(performed)).unwrap_or_else(|payload| {
        let message = payload
            .downcast_ref::<&str>()
            .map(|text| (*text).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        Err(Stop::Failure(Box::new(Failure {
            action: index,
            title: action.title(),
            command: action.command.clone(),
            output: String::new(),
            reason: format!("fracht failed internally: {message}"),
        })))
    })
}

fn perform(
    index: usize,
    action: &Action,
    forced: bool,
    salt: &Salt<'_>,
    jobs: usize,
    progress: &dyn Progress,
) -> Result<Performed, Stop> {
    let command = &action.command;
    let program = command.program.as_os_str().as_encoded_bytes();
    let generates = match action.step {
        Step::Generate { .. } => true,
        Step::Compile { .. }
        | Step::Archive
        | Step::Link
        | Step::CMakeConfigure { .. }
        | Step::CMakeBuild { .. } => false,
    };
    // A generator does not depend on the compiler, but on the environment it runs with.
    let salted = if generates { salt.tools.fingerprint.as_str() } else { salt.build };
    let parts = [salted.as_bytes(), program, command.cwd.as_os_str().as_encoded_bytes()];
    // Files that an action writes for its command belong to the command.
    let written = match &action.step {
        Step::CMakeConfigure { files, .. } => files.as_slice(),
        Step::Compile { .. }
        | Step::Archive
        | Step::Link
        | Step::Generate { .. }
        | Step::CMakeBuild { .. } => &[],
    };
    let written = written.iter().map(|file| file.contents.as_bytes());
    // So are the files a CMake build or a generator watches, so that an added one calls for a run.
    let watches = match action.step {
        Step::Generate { .. } | Step::CMakeBuild { .. } => true,
        Step::Compile { .. } | Step::Archive | Step::Link | Step::CMakeConfigure { .. } => false,
    };
    let watched: &[PathBuf] = if watches { &action.inputs } else { &[] };
    let watched = watched.iter().map(|path| path.as_os_str().as_encoded_bytes());
    let command_hash = fingerprint::command_hash(
        parts
            .into_iter()
            .chain(command.args.iter().map(String::as_bytes))
            .chain(written)
            .chain(watched),
    );
    let fingerprint_path = &action.fingerprint;

    let outputs = match &action.step {
        Step::Generate { outputs, .. } => outputs.as_slice(),
        Step::Compile { .. }
        | Step::Archive
        | Step::Link
        | Step::CMakeConfigure { .. }
        | Step::CMakeBuild { .. } => std::slice::from_ref(&action.output),
    };
    let missing = || outputs.iter().find(|output| !output.exists());
    let recorded =
        if forced || missing().is_some() { None } else { Fingerprint::load(fingerprint_path) };
    if let Some(recorded) = recorded {
        match recorded.verdict(&command_hash) {
            Verdict::Stale => {}
            Verdict::Fresh => return Ok(Performed::Fresh(recorded.printed().to_owned())),
            Verdict::FreshAndSettled(settled) => {
                fsx::write(fingerprint_path, settled.to_json())?;
                return Ok(Performed::Fresh(settled.printed().to_owned()));
            }
        }
    }

    progress.started(action);
    // Without its fingerprint, the output of an interrupted run is never taken for valid.
    fsx::remove_file(fingerprint_path)?;
    for path in outputs.iter().map(PathBuf::as_path).chain(report_file(action)) {
        if let Some(parent) = path.parent() {
            fsx::create_dir_all(parent)?;
        }
    }
    match &action.step {
        // `ar` adds to an existing archive, which would keep objects of deleted sources.
        Step::Archive => {
            fsx::remove_file(&action.output)?;
        }
        Step::CMakeConfigure { dir, files } => {
            fsx::remove_dir_all(dir)?;
            for file in files {
                fsx::write(&file.path, &file.contents)?;
            }
            fsx::create_dir_all(&command.cwd)?;
        }
        // An output the tool fails to write must not be taken from the last run.
        Step::Generate { outputs, .. } => {
            for output in outputs {
                fsx::remove_file(output)?;
            }
        }
        Step::Compile { .. } | Step::Link | Step::CMakeBuild { .. } => {}
    }
    // Only the inputs a step reports are compared with the start.
    let (started, _marker) = match action.headers {
        Some(_) => {
            let (started, marker) = StartMarker::write(fingerprint_path)?;
            (started, Some(marker))
        }
        None => (SystemTime::now(), None),
    };
    // The report still names the headers of the last run.
    let built = match &action.step {
        Step::Generate { built, .. } => built.as_slice(),
        Step::Compile { .. }
        | Step::Archive
        | Step::Link
        | Step::CMakeConfigure { .. }
        | Step::CMakeBuild { .. } => &[],
    };
    let snapshot = Snapshot::take(started, &action.inputs, &reported_inputs(action), built);
    // A file of the last run would pass for what this run did not write.
    if generates && let Some(path) = report_file(action) {
        fsx::remove_file(path)?;
    }

    let failure = |output: String, reason: String| {
        let title = action.title();
        let command = command.clone();
        Stop::Failure(Box::new(Failure { action: index, title, command, output, reason }))
    };
    let mut process = Command::new(&command.program);
    process.env_clear();
    if generates {
        process.envs(environment::for_tools(std::env::vars_os(), salt.tools));
    } else {
        process.envs(environment::for_build_steps(std::env::vars_os()));
    }
    let output = tools::in_english(&mut process)
        .args(&command.args)
        .current_dir(&command.cwd)
        .env(CMAKE_JOBS_VARIABLE, jobs.to_string())
        .stdin(Stdio::null())
        .output()
        .map_err(|error| {
            failure(String::new(), fracht_core::tools::cannot_run(&command.program, &error))
        })?;
    let mut text = String::from_utf8_lossy(&output.stderr).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stdout));
    if !output.status.success() {
        return Err(failure(text, output.status.to_string()));
    }
    if let Some(output) = missing() {
        let missing = format!("it did not produce {}", output.display());
        return Err(failure(text, missing));
    }
    if !text.is_empty() {
        progress.diagnostics(action, &text);
    }

    let reported = if generates {
        generated_inputs(action).map_err(|reason| failure(text.clone(), reason))?
    } else {
        reported_inputs(action)
    };
    let fingerprint =
        snapshot.and_then(|snapshot| Fingerprint::of(command_hash, snapshot, &reported, text));
    if let Some(fingerprint) = fingerprint {
        fsx::write(fingerprint_path, fingerprint.to_json())?;
    }
    Ok(Performed::Executed)
}

/// A file next to the fingerprint while the action's command runs, whose
/// time is when it started by the clock of the file system: that clock may
/// run behind the system's, advance in ticks of some milliseconds, or count
/// in whole seconds.
struct StartMarker(PathBuf);

impl StartMarker {
    fn write(fingerprint: &Path) -> Result<(SystemTime, Self), IoError> {
        let mut name = fingerprint.file_name().unwrap_or_default().to_owned();
        name.push(".started");
        let path = fingerprint.with_file_name(name);
        if let Some(parent) = path.parent() {
            fsx::create_dir_all(parent)?;
        }
        // A new file, as opening an empty one to truncate it may leave its time alone.
        fsx::remove_file(&path)?;
        let file = fs::File::create_new(&path).map_err(fsx::error("write", &path))?;
        let marker = Self(path);
        let started = file.metadata().and_then(|metadata| metadata.modified());
        Ok((started.map_err(fsx::error("inspect", &marker.0))?, marker))
    }
}

impl Drop for StartMarker {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// The file the step writes its report of further inputs into.
fn report_file(action: &Action) -> Option<&Path> {
    match action.headers.as_ref()? {
        HeaderReport::Depfile(path) => Some(path),
    }
}

/// The headers and other files the compiler, or the tool of a step, reports having read.
fn reported_inputs(action: &Action) -> Vec<PathBuf> {
    let reported = match &action.headers {
        Some(HeaderReport::Depfile(path)) => {
            let kind = if matches!(action.step, Step::Generate { .. }) {
                fsx::Small::DEPFILE
            } else {
                fsx::Small::BUILD_STATE
            };
            let text = fsx::read_small_text(path, kind).ok();
            text.iter().flat_map(|text| depfile::prerequisites(text)).collect()
        }
        None => Vec::new(),
    };
    resolved(action, reported)
}

/// The paths of a report as the files they are: relative ones lie
/// relative to where the command ran. A step's own outputs and report are
/// not its inputs.
fn resolved(action: &Action, reported: Vec<String>) -> Vec<PathBuf> {
    let own: &[PathBuf] = match &action.step {
        Step::Generate { outputs, .. } => outputs,
        _ => &[],
    };
    let mut inputs: Vec<PathBuf> = Vec::new();
    for prerequisite in reported {
        let path = action.command.cwd.join(prerequisite);
        let is_own = own.contains(&path) || report_file(action) == Some(path.as_path());
        if !is_own && !inputs.contains(&path) {
            inputs.push(path);
        }
    }
    inputs
}

/// What the tool of a step that asked for `${depfile}` says it read, after it ran.
/// The error is the reason the step failed.
fn generated_inputs(action: &Action) -> Result<Vec<PathBuf>, String> {
    let Some(path) = report_file(action) else { return Ok(Vec::new()) };
    let text = match fsx::read_small_text(path, fsx::Small::DEPFILE) {
        Ok(text) => text,
        Err(_) if !path.exists() => {
            return Err(format!(
                "it wrote no dependency file\n  its `args` name `${{depfile}}`, which is {}; \
                 make the tool write the files it read there, as `protoc --dependency_out` does, \
                 or remove the placeholder",
                path.display()
            ));
        }
        Err(error) => return Err(error.to_string()),
    };
    let reported = depfile::parse(&text)
        .map_err(|error| format!("its dependency file {} is not valid: {error}", path.display()))?;
    let inputs = resolved(action, reported);
    match inputs.iter().find(|input| !input.exists()) {
        Some(missing) => Err(format!(
            "its dependency file lists {}, which does not exist\n  the tool must list \
             files that it read; relative paths lie in {}",
            missing.display(),
            action.command.cwd.display()
        )),
        None => Ok(inputs),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Barrier, mpsc};
    use std::time::Duration;

    use super::*;
    use crate::testdir::TestDir;

    struct Panicking;

    impl Progress for Panicking {
        fn started(&self, action: &Action) {
            panic!("injected into {}", action.subject);
        }

        fn diagnostics(&self, _: &Action, _: &str) {}

        fn repeated(&self, _: &Action, _: &str) {}
    }

    struct Quiet;

    /// Each action starts only when the other has, so neither is skipped.
    struct BothStarted(Barrier);

    impl Progress for BothStarted {
        fn started(&self, _: &Action) {
            self.0.wait();
        }

        fn diagnostics(&self, _: &Action, _: &str) {}

        fn repeated(&self, _: &Action, _: &str) {}
    }

    impl Progress for Quiet {
        fn started(&self, _: &Action) {}

        fn diagnostics(&self, _: &Action, _: &str) {}

        fn repeated(&self, _: &Action, _: &str) {}
    }

    fn unsalted(actions: usize, tools: &ToolEnvironment) -> Vec<Salt<'_>> {
        vec![Salt { build: "", tools }; actions]
    }

    fn plan(actions: usize) -> BuildPlan {
        let dir = std::env::temp_dir().join("fracht-execute-test-that-does-not-exist");
        let action = |index: usize| Action {
            step: Step::Archive,
            package: String::new(),
            subject: format!("action {index}"),
            command: CommandSpec { program: dir.join("tool"), args: Vec::new(), cwd: dir.clone() },
            inputs: Vec::new(),
            output: dir.join(format!("{index}.out")),
            headers: None,
            fingerprint: dir.join(format!("{index}.fingerprint")),
            needs: Vec::new(),
            after: Vec::new(),
        };
        BuildPlan { actions: (0..actions).map(action).collect(), ..BuildPlan::default() }
    }

    #[test]
    fn a_panicking_step_fails_the_build_instead_of_hanging_it() {
        for jobs in [1, 4] {
            let (sender, receiver) = mpsc::channel();
            thread::spawn(move || {
                let tools = ToolEnvironment::default();
                let options = Options { jobs, salts: unsalted(6, &tools) };
                let _ = sender.send(execute(&plan(6), &options, &Panicking));
            });
            let result = receiver.recv_timeout(Duration::from_secs(30)).unwrap();
            let Err(ExecuteError::Failed(failures)) = result else {
                panic!("with {jobs} jobs: {result:?}");
            };
            assert!(!failures.is_empty());
            assert!(failures[0].reason.contains("injected into action"), "{}", failures[0].reason);
        }
    }

    #[test]
    fn an_error_of_the_file_system_is_reported_with_the_failures_of_the_actions_still_running() {
        let dir = TestDir::new("execute-both");
        let mut plan = plan(2);
        plan.actions[0].fingerprint = dir.join("0.fingerprint");
        let blocked = dir.join("1.fingerprint");
        fsx::write(&blocked.join("in-the-way"), "").unwrap();
        plan.actions[1].fingerprint = blocked;

        let result = execute(
            &plan,
            &Options { jobs: 2, salts: unsalted(2, &ToolEnvironment::default()) },
            &BothStarted(Barrier::new(2)),
        );

        let Err(error) = result else { panic!("{result:?}") };
        assert!(matches!(error, ExecuteError::Io { .. }), "{error:?}");
        assert_eq!(error.failures().len(), 1, "{error:?}");
        assert!(error.failures()[0].reason.starts_with("cannot run "), "{error:?}");
        let message = error.to_string();
        assert!(message.starts_with("Archiving action 0 failed ("), "{message}");
        assert!(message.contains("\ncannot remove "), "{message}");
    }

    #[test]
    fn a_fingerprint_that_cannot_be_removed_stops_the_build() {
        let dir = TestDir::new("execute");
        let mut plan = plan(1);
        let fingerprint = dir.join("0.fingerprint");
        fsx::write(&fingerprint.join("in-the-way"), "").unwrap();
        plan.actions[0].fingerprint = fingerprint;

        let result = execute(
            &plan,
            &Options { jobs: 1, salts: unsalted(1, &ToolEnvironment::default()) },
            &Quiet,
        );

        let Err(ExecuteError::Io { error, .. }) = result else { panic!("{result:?}") };
        assert!(error.to_string().starts_with("cannot remove "), "{error}");
    }

    #[test]
    fn an_old_archive_that_cannot_be_removed_stops_the_build() {
        let dir = TestDir::new("execute-archive");
        let mut plan = plan(1);
        plan.actions[0].fingerprint = dir.join("0.fingerprint");
        let archive = dir.join("libapp.a");
        fsx::write(&archive.join("in-the-way"), "").unwrap();
        plan.actions[0].output = archive.clone();

        let result = execute(
            &plan,
            &Options { jobs: 1, salts: unsalted(1, &ToolEnvironment::default()) },
            &Quiet,
        );

        let Err(ExecuteError::Io { error, .. }) = result else { panic!("{result:?}") };
        let message = error.to_string();
        assert!(
            message.starts_with(&format!("cannot remove {}: ", archive.display())),
            "{message}"
        );
    }
}
