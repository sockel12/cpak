//! Everything fracht itself says goes to stderr; stdout belongs to the
//! programs it runs and to output meant for other tools. With
//! `--message-format json`, the messages of fracht and of the tools it runs
//! go to stdout as JSON lines instead, and only progress stays on stderr.
//!
//! A reader that has gone away, such as `head`, is no reason to fail: what
//! fracht says is then lost, and the command goes on as if it had been read.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fmt::Display;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use fracht_core::diagnostic::{self, Item, Place, Severity};
use fracht_core::message::{CompilerMessage, FrachtMessage, Message, ToolOutput};
use fracht_core::plan::{Action, CommandSpec};
use fracht_ops::execute::Progress;

const GREEN: &str = "\x1b[1;32m";
const YELLOW: &str = "\x1b[1;33m";
const RED: &str = "\x1b[1;31m";
const CYAN: &str = "\x1b[1;36m";
const RESET: &str = "\x1b[0m";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum MessageFormat {
    #[default]
    Human,
    Json,
}

pub struct Shell {
    verbose: bool,
    color: bool,
    format: MessageFormat,
    /// Warnings and notes already shown: a command says each of them once, however
    /// often it loads what they are about.
    said: Mutex<BTreeSet<(u8, String)>>,
    /// The steps whose output was shown, by fingerprint file: the sessions of a
    /// workspace share the steps of a member that another member uses.
    shown: Mutex<BTreeSet<PathBuf>>,
}

impl Shell {
    pub fn new(verbose: bool, format: MessageFormat) -> Self {
        let color = colored(
            io::stderr().is_terminal(),
            std::env::var_os("NO_COLOR").as_deref(),
            std::env::var_os("TERM").as_deref(),
        );
        Self { verbose, color, format, said: Mutex::default(), shown: Mutex::default() }
    }

    pub fn is_json(&self) -> bool {
        self.format == MessageFormat::Json
    }

    /// A progress line: a right-aligned verb and what it applies to.
    pub fn status(&self, verb: &str, message: impl Display) {
        stderr(&format!("{} {message}\n", self.paint(GREEN, &format!("{verb:>12}"))));
    }

    pub fn note(&self, message: impl Display) {
        self.message(Severity::Note, &message.to_string(), None);
    }

    /// A note that only `-v` shows.
    pub fn detail(&self, message: impl Display) {
        if self.verbose {
            self.note(message);
        }
    }

    pub fn warn(&self, message: impl Display) {
        self.message(Severity::Warning, &message.to_string(), None);
    }

    pub fn error(&self, message: impl Display) {
        self.message(Severity::Error, &message.to_string(), None);
    }

    /// An error, with the place in a file it is about if it has one.
    pub fn error_at(&self, message: impl Display, place: Option<&Place>) {
        self.message(Severity::Error, &message.to_string(), place);
    }

    /// A printer of warnings for another thread, which cannot borrow the shell.
    pub fn warner(&self) -> impl Fn(&str) + Send + 'static {
        let (color, format) = (self.color, self.format);
        move |message| say(color, format, Severity::Warning, message, None)
    }

    fn message(&self, severity: Severity, message: &str, place: Option<&Place>) {
        if severity != Severity::Error && self.said_before(severity, message) {
            return;
        }
        say(self.color, self.format, severity, message, place);
    }

    /// Notes that the output of the step is shown, and whether it was already.
    fn output_shown_before(&self, action: &Action) -> bool {
        let mut shown = self.shown.lock().unwrap_or_else(PoisonError::into_inner);
        !shown.insert(action.fingerprint.clone())
    }

    fn said_before(&self, severity: Severity, message: &str) -> bool {
        let mut said = self.said.lock().unwrap_or_else(PoisonError::into_inner);
        !said.insert((severity as u8, message.to_owned()))
    }

    /// What a step printed, as it printed it or as JSON lines. Relative
    /// paths in it are relative to `cwd`.
    pub fn tool_output(&self, package: &str, step: &str, cwd: &Path, output: &str) {
        if !self.is_json() {
            stderr(output);
            return;
        }
        for item in diagnostic::read(&diagnostic::without_escapes(output), cwd) {
            match &item {
                Item::Diagnostic(diagnostic) => {
                    emit(&Message::CompilerMessage(CompilerMessage::of(package, diagnostic)));
                }
                Item::Text(text) => {
                    emit(&Message::ToolOutput(ToolOutput { package, step, text }));
                }
            }
        }
    }

    pub fn step_output(&self, action: &Action, output: &str) {
        self.tool_output(&action.package, &action.title(), &action.command.cwd, output);
    }

    /// The last line of a command that takes `--message-format`.
    pub fn finished(&self, success: bool) {
        if self.is_json() {
            emit(&Message::BuildFinished { success });
        }
    }

    /// Shows a command in verbose mode.
    pub fn command(&self, command: &CommandSpec) {
        if self.verbose {
            self.status("Running", format!("`{}`", display(command)));
        }
    }

    fn paint(&self, color: &str, text: &str) -> String {
        paint(self.color, color, text)
    }
}

fn paint(colored: bool, color: &str, text: &str) -> String {
    if colored { format!("{color}{text}{RESET}") } else { text.to_owned() }
}

fn say(
    colored: bool,
    format: MessageFormat,
    severity: Severity,
    message: &str,
    place: Option<&Place>,
) {
    if format == MessageFormat::Json {
        let message = message.trim_end();
        emit(&Message::FrachtMessage(FrachtMessage { severity, message, place }));
        return;
    }
    let (color, word) = match severity {
        Severity::Error => (RED, "error"),
        Severity::Warning => (YELLOW, "warning"),
        Severity::Note => (CYAN, "note"),
    };
    stderr(&format!("{}: {message}\n", paint(colored, color, word)));
}

impl Shell {
    /// As Cargo does, warnings stay in sight until their cause is fixed,
    /// not only in the build that compiled the file. Without this, text
    /// output shows a step's output only when the step runs.
    fn repeat_as_text(&self, action: &Action, output: &str) {
        if self.verbose || !action.step.is_external() {
            self.status("Fresh", &action.subject);
            stderr(output);
        }
    }
}

/// <https://no-color.org>: an empty `NO_COLOR` counts as not set.
fn colored(terminal: bool, no_color: Option<&OsStr>, term: Option<&OsStr>) -> bool {
    let no_color = no_color.is_some_and(|value| !value.is_empty());
    terminal && !no_color && term.is_none_or(|term| term != "dumb")
}

/// Writes output meant for other tools to stdout. Returns false once the
/// reader has gone, so that a command whose purpose is this output can stop.
pub fn stdout(text: &str) -> bool {
    let mut out = io::stdout().lock();
    out.write_all(text.as_bytes()).and_then(|()| out.flush()).is_ok()
}

/// [`stdout`] for output that need not be text.
pub fn stdout_bytes(bytes: &[u8]) -> bool {
    let mut out = io::stdout().lock();
    out.write_all(bytes).and_then(|()| out.flush()).is_ok()
}

/// One line written at once, so that lines from parallel steps stay whole.
fn emit(message: &Message<'_>) {
    stdout(&message.line());
}

pub fn stderr(text: &str) {
    let _ = io::stderr().lock().write_all(text.as_bytes());
}

/// The command as it could be typed into a shell.
pub fn display(command: &CommandSpec) -> String {
    let quote = |word: &str| {
        let plain = !word.is_empty()
            && word.chars().all(|c| c.is_ascii_alphanumeric() || "-_=+,./:@%".contains(c));
        if plain { word.to_owned() } else { format!("'{}'", word.replace('\'', "'\\''")) }
    };
    let program = command.program.to_string_lossy();
    let words: Vec<String> = std::iter::once(&*program)
        .chain(command.args.iter().map(String::as_str))
        .map(quote)
        .collect();
    words.join(" ")
}

impl Progress for Shell {
    fn started(&self, action: &Action) {
        self.status(action.step.verb(), &action.subject);
        self.command(&action.command);
    }

    fn diagnostics(&self, action: &Action, output: &str) {
        self.output_shown_before(action);
        // Another build system reports every step it takes; that is only of interest when it fails.
        if self.verbose || !action.step.is_external() {
            self.step_output(action, output);
        }
    }

    fn repeated(&self, action: &Action, output: &str) {
        if self.output_shown_before(action) {
            return;
        }
        if self.is_json() {
            self.diagnostics(action, output);
        } else {
            self.repeat_as_text(action, output);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_needs_a_terminal_and_no_non_empty_no_color_or_dumb_term() {
        let some = |text| Some(OsStr::new(text));
        assert!(colored(true, None, some("xterm")));
        assert!(colored(true, some(""), None));
        assert!(!colored(true, some("1"), None));
        assert!(!colored(true, None, some("dumb")));
        assert!(!colored(false, None, None));
    }

    #[test]
    fn displayed_command_quotes_what_a_shell_would_split() {
        let command = CommandSpec {
            program: "/usr/bin/g++".into(),
            args: vec!["-DNAME=two words".to_owned(), "-c".to_owned(), "it's.cpp".to_owned()],
            cwd: "/".into(),
        };
        assert_eq!(display(&command), r"/usr/bin/g++ '-DNAME=two words' -c 'it'\''s.cpp'");
    }
}
