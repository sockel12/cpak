//! Everything fracht itself says goes to stderr; stdout belongs to the
//! programs it runs and to output meant for other tools.
//!
//! A reader that has gone away, such as `head`, is no reason to fail: what
//! fracht says is then lost, and the command goes on as if it had been read.

use std::ffi::OsStr;
use std::fmt::Display;
use std::io::{self, IsTerminal, Write};

use fracht_core::plan::{Action, CommandSpec};
use fracht_ops::execute::Progress;

const GREEN: &str = "\x1b[1;32m";
const YELLOW: &str = "\x1b[1;33m";
const RED: &str = "\x1b[1;31m";
const CYAN: &str = "\x1b[1;36m";
const RESET: &str = "\x1b[0m";

pub struct Shell {
    verbose: bool,
    color: bool,
}

impl Shell {
    pub fn new(verbose: bool) -> Self {
        let color = colored(
            io::stderr().is_terminal(),
            std::env::var_os("NO_COLOR").as_deref(),
            std::env::var_os("TERM").as_deref(),
        );
        Self { verbose, color }
    }

    /// A progress line: a right-aligned verb and what it applies to.
    pub fn status(&self, verb: &str, message: impl Display) {
        stderr(&format!("{} {message}\n", self.paint(GREEN, &format!("{verb:>12}"))));
    }

    pub fn note(&self, message: impl Display) {
        stderr(&format!("{}: {message}\n", self.paint(CYAN, "note")));
    }

    pub fn warn(&self, message: impl Display) {
        stderr(&format!("{}: {message}\n", self.paint(YELLOW, "warning")));
    }

    pub fn error(&self, message: impl Display) {
        stderr(&format!("{}: {message}\n", self.paint(RED, "error")));
    }

    /// Shows a command in verbose mode.
    pub fn command(&self, command: &CommandSpec) {
        if self.verbose {
            self.status("Running", format!("`{}`", display(command)));
        }
    }

    fn paint(&self, color: &str, text: &str) -> String {
        if self.color { format!("{color}{text}{RESET}") } else { text.to_owned() }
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
        // Another build system reports every step it takes; that is only of interest when it fails.
        if self.verbose || !action.step.is_external() {
            stderr(output);
        }
    }

    fn repeated(&self, _: &Action, _: &str) {}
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
