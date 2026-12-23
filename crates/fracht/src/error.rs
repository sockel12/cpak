//! The errors of the command line itself. The binary hands on the typed
//! errors of `fracht-core` and `fracht-ops` as they are.

use std::fmt;
use std::path::PathBuf;

use fracht_core::target::TargetName;

pub type Error = Box<dyn std::error::Error>;
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum CliError {
    #[error("`-C {}` {what}", .dir.display())]
    NoDirectory { dir: PathBuf, what: &'static str },
    #[error("cannot change to `-C {}`: {source}", .dir.display())]
    CannotEnter { dir: PathBuf, source: std::io::Error },
    #[error("cannot find the current directory: {0}")]
    NoCurrentDir(std::io::Error),
    #[error("{text}{}", .foreign.as_ref().map(|target| format!("\n  {}", NotHere(target))).unwrap_or_default())]
    CannotRun { text: String, foreign: Option<TargetName> },
    #[error("{} of {total} test programs failed\n  {}", .failed.len(), .failed.join("\n  "))]
    TestsFailed { failed: Vec<String>, total: usize },
}

/// Why a program built for another target does not start here.
pub struct NotHere<'a>(pub &'a TargetName);

impl fmt::Display for NotHere<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "it was built for {} and cannot run on this machine; \
             copy it to a machine of that target and run it there",
            self.0
        )
    }
}
