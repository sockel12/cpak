//! `git` dependencies, through the `git` program: a bare clone per
//! repository under the home directory and one exported tree per commit.
//! Every run of `git` in fracht goes through [`Git`].

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

use fracht_core::archive;
use fracht_core::commit::CommitId;
use fracht_core::manifest::GitReference;

use crate::fsx::{self, IoError};
use crate::session::Session;
use crate::store;

pub struct Checkout {
    pub dir: PathBuf,
    pub commit: CommitId,
}

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("the dependency on {url} needs the `git` program, which could not be run: {message}")]
    NoGit { url: String, message: String },
    #[error("`git {command}` failed for {url}:\n{output}")]
    Failed { url: String, command: String, output: String },
    #[error("{url} has not been fetched before and `--offline` forbids the network")]
    Offline { url: String },
    #[error(
        "`git rev-parse` named `{output}` as the commit of {reference} in {url}, which is not a commit id"
    )]
    NotACommit { url: String, reference: String, output: String },
    #[error("{url} at {commit}: {source}")]
    Archive { url: String, commit: CommitId, source: archive::ArchiveError },
    #[error(transparent)]
    Io(#[from] IoError),
}

/// Makes the tree of the wanted commit available on disk. With a commit
/// from the lockfile that is already there, git is not even started.
pub fn checkout(
    session: &Session,
    url: &str,
    reference: &GitReference,
    locked_commit: Option<&CommitId>,
) -> Result<Checkout, GitError> {
    let fetch_url = session.settings.mirrored(url);
    let key = store::key(url);
    let trees = session.home.sources()?.join("git");
    let tree = |commit: &CommitId| trees.join(format!("{key}-{commit}"));
    if let Some(commit) = locked_commit.filter(|commit| tree(commit).is_dir()) {
        return Ok(Checkout { dir: tree(commit), commit: commit.clone() });
    }

    let repository = session.home.git()?.join(&key);
    // Other fracht processes may clone or fetch the same repository.
    let _lock = fsx::lock(&store::lock_file(&repository), || {})?;
    let offline = session.http.offline();
    let git = |args: &[&str]| run(url, Git::new().git_dir(&repository), args);
    store::remove_partials(&repository)?;
    let usable = || {
        repository.join("HEAD").is_file()
            && repository.join("objects").is_dir()
            && git(&["rev-parse", "--git-dir"]).is_ok()
    };
    if repository.exists() && !usable() {
        fsx::remove_dir_all(&repository)?;
    }
    if !repository.is_dir() {
        if offline {
            return Err(GitError::Offline { url: url.to_owned() });
        }
        let partial = store::partial(&repository);
        let target = partial.to_string_lossy().into_owned();
        let cloned =
            run(url, Git::new(), &["clone", "--bare", "--quiet", "--", &fetch_url, &target])
                .and_then(|_| {
                    std::fs::rename(&partial, &repository)
                        .map_err(|error| GitError::Io(fsx::error("create", &repository)(error)))
                });
        if let Err(error) = cloned {
            let _ = fsx::remove_dir_all(&partial);
            return Err(error);
        }
    } else if !offline
        && !locked_commit.is_some_and(|commit| git(&["cat-file", "-e", commit.as_str()]).is_ok())
    {
        git(&[
            "fetch",
            "--quiet",
            "--force",
            "--tags",
            "--",
            &fetch_url,
            "+refs/heads/*:refs/heads/*",
        ])?;
    }

    let commit = match locked_commit {
        Some(commit) => commit.clone(),
        None => {
            let name = match reference {
                GitReference::Tag(tag) => format!("refs/tags/{tag}^{{commit}}"),
                GitReference::Branch(branch) => format!("refs/heads/{branch}^{{commit}}"),
                GitReference::Rev(rev) => format!("{rev}^{{commit}}"),
            };
            // No `--`: it would end the revisions, and `--verify` would find none. The
            // name starts with `refs/`, or with a rev that the manifest keeps from `-`.
            let output = git(&["rev-parse", "--verify", "--quiet", &name])?;
            let output = String::from_utf8_lossy(&output).trim().to_owned();
            output.parse().map_err(|_| GitError::NotACommit {
                url: url.to_owned(),
                reference: fracht_core::lockfile::describe(reference),
                output,
            })?
        }
    };
    let destination = tree(&commit);
    if !destination.is_dir() {
        // Plain tar: git 1.7.1 on CentOS 6 cannot write compressed archives.
        let tar = git(&["archive", "--format=tar", commit.as_str()])?;
        let entries = archive::unpack_tar(&tar).map_err(|source| GitError::Archive {
            url: url.to_owned(),
            commit: commit.clone(),
            source,
        })?;
        store::place(&destination, &entries)?;
    }
    Ok(Checkout { dir: destination, commit })
}

fn run(url: &str, git: Git, args: &[&str]) -> Result<Vec<u8>, GitError> {
    git.run(args).map_err(|error| match error {
        RunError::Start(error) => {
            GitError::NoGit { url: url.to_owned(), message: error.to_string() }
        }
        RunError::Failed { status, stderr } => {
            let output = if stderr.is_empty() {
                format!("{status} (no such commit, tag or branch?)")
            } else {
                stderr
            };
            GitError::Failed { url: url.to_owned(), command: args.join(" "), output }
        }
    })
}

/// A run of the `git` program.
pub(crate) struct Git {
    command: Command,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum RunError {
    /// `git` could not be started; of kind `NotFound` if there is none.
    #[error("{0}")]
    Start(io::Error),
    /// `git` ran and failed; `stderr` is what it wrote there, trimmed.
    #[error("{}", if stderr.is_empty() { status.to_string() } else { stderr.clone() })]
    Failed { status: ExitStatus, stderr: String },
}

impl Git {
    pub(crate) fn new() -> Self {
        let mut command = Command::new("git");
        // Searched as the compiler is, so that no `git` of the project's directory runs.
        if let Some(path) = std::env::var_os("PATH") {
            let dirs = fracht_core::environment::program_dirs(&path);
            command.env("PATH", std::env::join_paths(dirs).unwrap_or(path));
        }
        // No prompt may appear in the middle of a build; missing credentials are an error.
        command.env("GIT_TERMINAL_PROMPT", "0");
        Self { command }
    }

    /// The repository to work on instead of the one around the working directory.
    pub(crate) fn git_dir(mut self, dir: &Path) -> Self {
        self.command.arg("--git-dir").arg(dir);
        self
    }

    pub(crate) fn current_dir(mut self, dir: &Path) -> Self {
        self.command.current_dir(dir);
        self
    }

    /// For a run whose messages fracht reads: git translates them.
    pub(crate) fn untranslated(mut self) -> Self {
        self.command.env("LC_ALL", "C").env_remove("LANGUAGE");
        self
    }

    /// What git wrote to standard output.
    pub(crate) fn run(mut self, args: &[&str]) -> Result<Vec<u8>, RunError> {
        let output = self.command.args(args).output().map_err(RunError::Start)?;
        if output.status.success() {
            return Ok(output.stdout);
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(RunError::Failed { status: output.status, stderr })
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::os::unix::process::ExitStatusExt;

    use super::*;

    #[test]
    fn git_never_prompts_and_speaks_english_where_its_words_are_read() {
        let envs = |git: Git| -> Vec<(String, Option<String>)> {
            let text = |value: &OsStr| value.to_string_lossy().into_owned();
            let all = git.command.get_envs().map(|(name, value)| (text(name), value.map(text)));
            all.filter(|(name, _)| name != "PATH").collect()
        };
        let prompt = ("GIT_TERMINAL_PROMPT".to_owned(), Some("0".to_owned()));
        assert_eq!(envs(Git::new()), std::slice::from_ref(&prompt));
        let mut untranslated = envs(Git::new().untranslated());
        untranslated.sort();
        assert_eq!(
            untranslated,
            [prompt, ("LANGUAGE".to_owned(), None), ("LC_ALL".to_owned(), Some("C".to_owned()))]
        );
    }

    #[test]
    fn a_failed_run_says_what_git_wrote_or_how_it_ended() {
        let status = ExitStatus::from_raw(128 << 8);
        let failed = |stderr: &str| RunError::Failed { status, stderr: stderr.to_owned() };
        assert_eq!(failed("fatal: no").to_string(), "fatal: no");
        assert_eq!(failed("").to_string(), "exit status: 128");
    }
}
