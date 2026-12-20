//! Version control for a new package.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::git::{Git, RunError};

#[derive(Debug, PartialEq, Eq)]
pub enum Repository {
    Created,
    /// The directory, or one above it, already is a repository.
    Present,
    /// There is no `git` program to create one with.
    NoGit,
}

#[derive(Debug, thiserror::Error)]
#[error("`git init` failed in {}: {message}", dir.display())]
pub struct InitError {
    dir: PathBuf,
    message: String,
}

/// Makes `dir` a git repository unless it already lies in one.
pub fn init_git(dir: &Path) -> Result<Repository, InitError> {
    // Resolved, so that `..` in the path does not lead through other directories.
    let resolved = dir.canonicalize().unwrap_or_else(|_| dir.to_owned());
    if resolved.ancestors().any(|above| above.join(".git").exists()) {
        return Ok(Repository::Present);
    }
    let failed = |message: String| InitError { dir: dir.to_owned(), message };
    match Git::new().current_dir(dir).run(&["init", "--quiet"]) {
        Ok(_) => Ok(Repository::Created),
        Err(RunError::Start(error)) if error.kind() == ErrorKind::NotFound => Ok(Repository::NoGit),
        Err(error) => Err(failed(error.to_string())),
    }
}
