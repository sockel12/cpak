use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::fakecc::{CMake, ClangTools, Conan, Generator, Toolchain};
use crate::pattern;

pub struct Cmd {
    command: Command,
}

impl Cmd {
    pub(crate) fn new(command: Command) -> Self {
        Self { command }
    }

    /// Adds whitespace-separated arguments. Use [`Cmd::arg`] for one that contains spaces.
    pub fn args(mut self, command_line: &str) -> Self {
        self.command.args(command_line.split_whitespace());
        self
    }

    pub fn arg(mut self, argument: impl AsRef<OsStr>) -> Self {
        self.command.arg(argument);
        self
    }

    pub fn env(mut self, name: &str, value: impl AsRef<OsStr>) -> Self {
        self.command.env(name, value);
        self
    }

    pub fn env_remove(mut self, name: &str) -> Self {
        self.command.env_remove(name);
        self
    }

    /// Runs the command there instead of in the project directory.
    pub fn dir(mut self, dir: impl AsRef<Path>) -> Self {
        self.command.current_dir(dir);
        self
    }

    pub fn toolchain(self, toolchain: &Toolchain) -> Self {
        self.env("CXX", toolchain.cxx()).env("CC", toolchain.cc()).env("AR", toolchain.ar())
    }

    /// Puts the directories of these toolchains first in `PATH`, in this order.
    pub fn on_path(self, toolchains: &[&Toolchain]) -> Self {
        let dirs = toolchains.iter().map(|toolchain| toolchain.dir().to_owned());
        let path = std::env::join_paths(dirs.chain(["/usr/bin".into(), "/bin".into()]))
            .expect("join PATH");
        self.env("PATH", path)
    }

    /// Makes the directories of these toolchains all there is in `PATH`, to
    /// hide the compilers of the machine.
    pub fn on_path_only(self, toolchains: &[&Toolchain]) -> Self {
        let dirs = toolchains.iter().map(|toolchain| toolchain.dir().to_owned());
        self.env("PATH", std::env::join_paths(dirs).expect("join PATH"))
    }

    /// Puts the directories of these generators first in `PATH`, before the system's.
    pub fn generators(self, generators: &[&Generator]) -> Self {
        let dirs = generators.iter().map(|generator| generator.dir().to_owned());
        let path = std::env::join_paths(dirs.chain(["/usr/bin".into(), "/bin".into()]))
            .expect("join PATH");
        self.env("PATH", path)
    }

    pub fn cmake(self, cmake: &CMake) -> Self {
        self.env("CMAKE", cmake.program())
    }

    pub fn conan(self, conan: &Conan) -> Self {
        self.env("CONAN", conan.program())
    }

    pub fn clang_tools(self, tools: &ClangTools) -> Self {
        self.env("CLANG_FORMAT", tools.clang_format())
            .env("CLANG_TIDY", tools.clang_tidy())
            .env("CLANG_APPLY_REPLACEMENTS", tools.clang_apply_replacements())
    }

    /// Runs the command with stdout and stderr connected to a pipe that
    /// nobody reads, as in `fracht build 2>&1 | head -0`. Fails if the command
    /// is still running after a minute.
    #[track_caller]
    pub fn assert_with_closed_output(mut self) -> Assert {
        let (reader, writer) = std::io::pipe().unwrap_or_else(|error| panic!("no pipe: {error}"));
        drop(reader);
        let copy = writer.try_clone().unwrap_or_else(|error| panic!("no pipe: {error}"));
        let mut child = self
            .command
            .stdout(writer)
            .stderr(copy)
            .spawn()
            .unwrap_or_else(|error| panic!("cannot run {:?}: {error}", self.command));
        let deadline = Instant::now() + Duration::from_secs(60);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap_or_else(|error| panic!("{error}")) {
                break status;
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                panic!("{:?} still runs after a minute", self.command);
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        Assert {
            command: format!("{:?}", self.command),
            status,
            stdout: String::new(),
            stderr: String::new(),
        }
    }

    /// Runs the command with `input` on its stdin, which is closed after it.
    #[track_caller]
    pub fn assert_with_input(mut self, input: &[u8]) -> Assert {
        let mut child = self
            .command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|error| panic!("cannot run {:?}: {error}", self.command));
        let mut stdin = child.stdin.take().expect("piped stdin");
        let input = input.to_vec();
        // A command that stops reading early closes the pipe; that is its business.
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
        let output = child.wait_with_output().unwrap_or_else(|error| panic!("{error}"));
        let _ = writer.join();
        Assert {
            command: format!("{:?}", self.command),
            status: output.status,
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    /// Starts the command and returns while it runs, to wait for what it
    /// prints with [`Running::wait_for_stderr`].
    #[track_caller]
    pub fn spawn(mut self) -> Running {
        let mut child = self
            .command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|error| panic!("cannot run {:?}: {error}", self.command));
        let mut stdout = child.stdout.take().expect("piped stdout");
        let stdout = std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stdout.read_to_string(&mut text);
            text
        });
        let stderr = BufReader::new(child.stderr.take().expect("piped stderr"));
        let (sender, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in stderr.lines() {
                let Ok(line) = line else { break };
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Running {
            command: format!("{:?}", self.command),
            child,
            stdout,
            lines,
            stderr: String::new(),
        }
    }

    #[track_caller]
    pub fn assert(mut self) -> Assert {
        let output = self
            .command
            .output()
            .unwrap_or_else(|error| panic!("cannot run {:?}: {error}", self.command));
        Assert {
            command: format!("{:?}", self.command),
            status: output.status,
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }
}

/// A command started by [`Cmd::spawn`].
pub struct Running {
    command: String,
    child: Child,
    stdout: JoinHandle<String>,
    lines: Receiver<String>,
    stderr: String,
}

impl Running {
    /// Whether the command has ended.
    pub fn has_ended(&mut self) -> bool {
        self.child.try_wait().is_ok_and(|status| status.is_some())
    }

    /// The process id of the command.
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Waits up to a minute for a line on stderr that has `text`.
    #[track_caller]
    pub fn wait_for_stderr(&mut self, text: &str) {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Ok(line) = self.lines.recv_timeout(left) else {
                panic!("{} printed no line with `{text}`; stderr:\n{}", self.command, self.stderr);
            };
            self.stderr.push_str(&line);
            self.stderr.push('\n');
            if line.contains(text) {
                return;
            }
        }
    }

    /// Waits for the command to end.
    #[track_caller]
    pub fn finish(mut self) -> Assert {
        let status = self.child.wait().unwrap_or_else(|error| panic!("{error}"));
        for line in self.lines.iter() {
            self.stderr.push_str(&line);
            self.stderr.push('\n');
        }
        let stdout = self.stdout.join().unwrap_or_default();
        Assert { command: self.command, status, stdout, stderr: self.stderr }
    }
}

pub struct Assert {
    command: String,
    status: ExitStatus,
    stdout: String,
    stderr: String,
}

impl Assert {
    #[track_caller]
    pub fn success(self) -> Self {
        assert!(self.status.success(), "expected success\n{}", self.report());
        self
    }

    pub fn succeeded(&self) -> bool {
        self.status.success()
    }

    #[track_caller]
    pub fn failure(self) -> Self {
        assert!(!self.status.success(), "expected failure\n{}", self.report());
        self
    }

    /// `[..]` in the pattern matches any text within one line.
    #[track_caller]
    pub fn stdout_has(self, pattern: &str) -> Self {
        assert!(
            pattern::found_in(&self.stdout, pattern),
            "stdout lacks `{pattern}`\n{}",
            self.report()
        );
        self
    }

    /// `[..]` in the pattern matches any text within one line.
    #[track_caller]
    pub fn stderr_has(self, pattern: &str) -> Self {
        assert!(
            pattern::found_in(&self.stderr, pattern),
            "stderr lacks `{pattern}`\n{}",
            self.report()
        );
        self
    }

    #[track_caller]
    pub fn stdout_lacks(self, text: &str) -> Self {
        assert!(!self.stdout.contains(text), "stdout has `{text}`\n{}", self.report());
        self
    }

    #[track_caller]
    pub fn stderr_lacks(self, text: &str) -> Self {
        assert!(!self.stderr.contains(text), "stderr has `{text}`\n{}", self.report());
        self
    }

    pub fn stdout(&self) -> &str {
        &self.stdout
    }

    pub fn stderr(&self) -> &str {
        &self.stderr
    }

    /// Standard output as one JSON document.
    #[track_caller]
    pub fn stdout_json(&self) -> serde_json::Value {
        serde_json::from_str(&self.stdout)
            .unwrap_or_else(|error| panic!("stdout is not JSON: {error}\n{}", self.report()))
    }

    /// Standard output as JSON lines that end with the line of a finished
    /// build, which comes once.
    #[track_caller]
    pub fn json_lines(&self, success: bool) -> Vec<serde_json::Value> {
        assert!(self.stdout.ends_with('\n'), "stdout does not end a line\n{}", self.report());
        let lines: Vec<serde_json::Value> = self
            .stdout
            .lines()
            .map(|line| {
                serde_json::from_str(line)
                    .unwrap_or_else(|error| panic!("not JSON: {error}: {line}\n{}", self.report()))
            })
            .collect();
        let finished = serde_json::json!({"reason": "build-finished", "success": success});
        assert_eq!(lines.last(), Some(&finished), "{}", self.report());
        let count = lines.iter().filter(|line| line["reason"] == "build-finished").count();
        assert_eq!(count, 1, "{}", self.report());
        lines
    }

    pub fn code(&self) -> Option<i32> {
        self.status.code()
    }

    /// The signal that ended the command, if one did.
    #[cfg(unix)]
    pub fn signal(&self) -> Option<i32> {
        std::os::unix::process::ExitStatusExt::signal(&self.status)
    }

    fn report(&self) -> String {
        format!(
            "command: {}\nstatus: {}\n--- stdout\n{}--- stderr\n{}",
            self.command, self.status, self.stdout, self.stderr
        )
    }
}

/// Sends `SIGINT` to the processes, as the terminal does on Ctrl-C, through
/// the shell's `kill`, which needs no crate; the caller checks for `sh`.
#[track_caller]
pub fn interrupt(pids: &[u32]) {
    let pids: Vec<String> = pids.iter().map(u32::to_string).collect();
    let status = std::process::Command::new("/bin/sh")
        .args(["-c", &format!("kill -INT {}", pids.join(" "))])
        .status()
        .expect("run sh");
    assert!(status.success(), "kill -INT {} failed", pids.join(" "));
}

/// Whether a process with this id exists.
pub fn process_exists(pid: u32) -> bool {
    std::process::Command::new("/bin/sh")
        .args(["-c", &format!("kill -0 {pid} 2>/dev/null")])
        .status()
        .is_ok_and(|status| status.success())
}

/// Waits up to a minute for a program of the fake compiler that waits (see
/// `fakecc::WAITING_PROGRAMS`) to write its process id into `dir`, and returns it.
#[track_caller]
pub fn waiting_program(dir: &Path, program: &str) -> u32 {
    let file = dir.join(format!("{program}.pid"));
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Ok(text) = std::fs::read_to_string(&file) {
            return text.trim().parse().expect("process id in the file");
        }
        assert!(Instant::now() < deadline, "{program} did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
}
