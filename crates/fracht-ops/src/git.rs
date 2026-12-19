//! `git` dependencies, through the `git` program: a bare clone per
//! repository under the home directory and one exported tree per commit.

use std::path::{Path, PathBuf};
use std::process::Command;

use fracht_core::archive;
use fracht_core::manifest::GitReference;

use crate::fsx::IoError;
use crate::session::Session;
use crate::store;

pub struct Checkout {
    pub dir: PathBuf,
    pub commit: String,
}

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("the dependency on {url} needs the `git` program, which could not be run: {message}")]
    NoGit { url: String, message: String },
    #[error("`git {command}` failed for {url}:\n{output}")]
    Failed { url: String, command: String, output: String },
    #[error("{url} has not been fetched before and `--offline` forbids the network")]
    Offline { url: String },
    #[error("{url} at {commit}: {source}")]
    Archive { url: String, commit: String, source: archive::ArchiveError },
    #[error(transparent)]
    Io(#[from] IoError),
}

/// Makes the tree of the wanted commit available on disk. With a commit
/// from the lockfile that is already there, git is not even started.
pub fn checkout(
    session: &Session,
    url: &str,
    reference: &GitReference,
    locked_commit: Option<&str>,
) -> Result<Checkout, GitError> {
    let fetch_url = session.settings.mirrored(url);
    let key = store::key(url);
    let trees = session.home.sources()?.join("git");
    let tree = |commit: &str| trees.join(format!("{key}-{commit}"));
    if let Some(commit) = locked_commit.filter(|commit| tree(commit).is_dir()) {
        return Ok(Checkout { dir: tree(commit), commit: commit.to_owned() });
    }

    let repository = session.home.git()?.join(&key);
    let offline = session.http.offline();
    let git = |args: &[&str]| run(url, &repository, args);
    if !repository.is_dir() {
        if offline {
            return Err(GitError::Offline { url: url.to_owned() });
        }
        let target = repository.to_string_lossy().into_owned();
        run(url, Path::new("."), &["clone", "--bare", "--quiet", &fetch_url, &target])?;
    } else if !offline
        && !locked_commit.is_some_and(|commit| git(&["cat-file", "-e", commit]).is_ok())
    {
        git(&["fetch", "--quiet", "--force", "--tags", &fetch_url, "+refs/heads/*:refs/heads/*"])?;
    }

    let commit = match locked_commit {
        Some(commit) => commit.to_owned(),
        None => {
            let name = match reference {
                GitReference::Tag(tag) => format!("refs/tags/{tag}^{{commit}}"),
                GitReference::Branch(branch) => format!("refs/heads/{branch}^{{commit}}"),
                GitReference::Rev(rev) => format!("{rev}^{{commit}}"),
            };
            String::from_utf8_lossy(&git(&["rev-parse", "--verify", "--quiet", &name])?)
                .trim()
                .to_owned()
        }
    };
    let destination = tree(&commit);
    if !destination.is_dir() {
        // Plain tar: git 1.7.1 on CentOS 6 cannot write compressed archives.
        let tar = git(&["archive", "--format=tar", &commit])?;
        let entries = archive::unpack_tar(&tar).map_err(|source| GitError::Archive {
            url: url.to_owned(),
            commit: commit.clone(),
            source,
        })?;
        store::place(&destination, &entries)?;
    }
    Ok(Checkout { dir: destination, commit })
}

fn run(url: &str, repository: &Path, args: &[&str]) -> Result<Vec<u8>, GitError> {
    let mut command = Command::new("git");
    if repository != Path::new(".") {
        command.arg("--git-dir").arg(repository);
    }
    // No prompt may appear in the middle of a build; missing credentials are an error.
    let output = command
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|error| GitError::NoGit { url: url.to_owned(), message: error.to_string() })?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let mut text = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if text.is_empty() {
        text = format!("{} (no such commit, tag or branch?)", output.status);
    }
    Err(GitError::Failed { url: url.to_owned(), command: args.join(" "), output: text })
}
