use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, ExitStatus};

use crate::fakecc::{CMake, ClangTools, Toolchain};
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

    /// Runs the command there instead of in the project directory.
    pub fn dir(mut self, dir: impl AsRef<Path>) -> Self {
        self.command.current_dir(dir);
        self
    }

    pub fn toolchain(self, toolchain: &Toolchain) -> Self {
        self.env("CXX", toolchain.cxx()).env("CC", toolchain.cc()).env("AR", toolchain.ar())
    }

    pub fn cmake(self, cmake: &CMake) -> Self {
        self.env("CMAKE", cmake.program())
    }

    pub fn clang_tools(self, tools: &ClangTools) -> Self {
        self.env("CLANG_FORMAT", tools.clang_format())
            .env("CLANG_TIDY", tools.clang_tidy())
            .env("CLANG_APPLY_REPLACEMENTS", tools.clang_apply_replacements())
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

    pub fn code(&self) -> Option<i32> {
        self.status.code()
    }

    fn report(&self) -> String {
        format!(
            "command: {}\nstatus: {}\n--- stdout\n{}--- stderr\n{}",
            self.command, self.status, self.stdout, self.stderr
        )
    }
}
