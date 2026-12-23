//! `git` dependencies, through the `git` program: a bare clone per
//! repository under the home directory and one exported tree per commit,
//! with the trees of its submodules in it. Every run of `git` in fracht goes
//! through [`Git`].

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

use fracht_core::archive::{self, Names};
use fracht_core::commit::CommitId;
use fracht_core::manifest::GitReference;
use fracht_core::submodule::{self, SubmoduleError, Tree};

use crate::fsx::{self, FileLock, IoError};
use crate::session::Session;
use crate::store;

/// Below the sources of the home. The number goes up when trees of the same
/// commit would hold other files, as they did before submodules came with
/// them, so that no tree of the old form is taken.
const TREES_DIR: &str = "git-2";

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
        "the commit {commit} of {url} has not been fetched before and `--offline` forbids the network"
    )]
    OfflineCommit { url: String, commit: CommitId },
    #[error(
        "{url} has no commit {commit} on a branch or tag, and fetching the commit itself failed\n  \
         the commit may have been removed, or the server or this git does not hand out \
         single commits; ask the dependency's authors to push it to a branch or tag of {url}, \
         or depend on a commit of the dependency whose submodules are there"
    )]
    NoSuchCommit { url: String, commit: CommitId },
    #[error(
        "`git rev-parse` named `{output}` as the commit of {reference} in {url}, which is not a commit id"
    )]
    NotACommit { url: String, reference: String, output: String },
    #[error("{url} at {commit}: {source}")]
    Archive { url: String, commit: CommitId, source: archive::ArchiveError },
    #[error("{url} at {commit}: {source}")]
    Submodules { url: String, commit: CommitId, source: SubmoduleError },
    #[error("the submodule `{path}` of {parent}: {source}")]
    Submodule { parent: String, path: String, source: Box<GitError> },
    #[error(
        "the submodules nest deeper than {} levels below the dependency, the last at {url}",
        submodule::MAX_DEPTH
    )]
    TooDeep { url: String },
    #[error("{url} brings more than {} submodules, nested ones included", submodule::MAX_COUNT)]
    TooMany { url: String },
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
    let key = store::key(url);
    let trees = session.home.sources()?.join(TREES_DIR);
    let tree = |commit: &CommitId| trees.join(format!("{key}-{commit}"));
    if let Some(commit) = locked_commit.filter(|commit| tree(commit).is_dir()) {
        return Ok(Checkout { dir: tree(commit), commit: commit.clone() });
    }

    let repository = Repository::open(session, url, locked_commit)?;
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
            let output = repository.git(&["rev-parse", "--verify", "--quiet", &name])?;
            let output = String::from_utf8_lossy(&output).trim().to_owned();
            output.parse().map_err(|_| GitError::NotACommit {
                url: url.to_owned(),
                reference: fracht_core::lockfile::describe(reference),
                output,
            })?
        }
    };
    let destination = tree(&commit);
    store::place_with(&destination, |dir| {
        let mut export = Export { session, dir, names: Names::default(), count: 0 };
        export.repository(repository, &commit, "", 0)
    })?;
    Ok(Checkout { dir: destination, commit })
}

/// Writes the files of a commit and, below their paths, those of its
/// submodules into `dir`, one repository at a time, so that only one
/// archive is held in memory. Their URLs and paths come from the
/// dependency and are checked in [`submodule::submodules`], and a
/// repository's files are checked before any of them is written; git only
/// ever reads them from the object database, so no file of a dependency
/// acts as git configuration or hook.
struct Export<'a> {
    session: &'a Session,
    dir: &'a Path,
    names: Names,
    count: usize,
}

impl Export<'_> {
    fn repository(
        &mut self,
        repository: Repository,
        commit: &CommitId,
        prefix: &str,
        depth: usize,
    ) -> Result<(), GitError> {
        let url = repository.url.clone();
        let listing = repository.git(&["ls-tree", "-r", "-z", commit.as_str()])?;
        let listed =
            |source| GitError::Submodules { url: url.clone(), commit: commit.clone(), source };
        let tree = Tree::parse(&listing).map_err(listed)?;
        let gitmodules = match (&tree.gitmodules, tree.gitlinks.is_empty()) {
            (Some(blob), false) => {
                let text = repository.git(&["cat-file", "blob", blob])?;
                Some(String::from_utf8_lossy(&text).into_owned())
            }
            _ => None,
        };
        let submodules =
            submodule::submodules(&url, &tree, gitmodules.as_deref()).map_err(listed)?;
        // Plain tar: git 1.7.1 on CentOS 6 cannot write compressed archives.
        let tar = repository.git(&["archive", "--format=tar", commit.as_str()])?;
        // Other fracht processes wait for this repository only while it is read.
        drop(repository);
        let in_tree =
            |source| GitError::Archive { url: url.clone(), commit: commit.clone(), source };
        let entries = archive::unpack_tar(&tar).map_err(in_tree)?;
        drop(tar);
        let below = |path: &str| {
            if prefix.is_empty() { path.to_owned() } else { format!("{prefix}/{path}") }
        };
        for entry in &entries {
            self.names.add(&below(&entry.path)).map_err(in_tree)?;
        }
        store::write_entries(&self.dir.join(prefix), &entries)?;
        drop(entries);

        for found in submodules {
            let within = |source| within(&url, found.path.as_str(), source);
            // Gitlinks cannot form a cycle without a hash collision, but a chain can be long.
            if depth >= submodule::MAX_DEPTH {
                return Err(within(GitError::TooDeep { url: found.url }));
            }
            self.count += 1;
            if self.count > submodule::MAX_COUNT {
                return Err(GitError::TooMany { url });
            }
            Repository::open(self.session, &found.url, Some(&found.commit))
                .and_then(|repository| repository.fetch_commit(self.session, &found.commit))
                .and_then(|repository| {
                    self.repository(
                        repository,
                        &found.commit,
                        &below(found.path.as_str()),
                        depth + 1,
                    )
                })
                .map_err(within)?;
        }
        Ok(())
    }
}

/// An error of a submodule, named by its path from the top of the dependency.
fn within(parent: &str, path: &str, source: GitError) -> GitError {
    match source {
        GitError::Submodule { path: inner, source, .. } => GitError::Submodule {
            parent: parent.to_owned(),
            path: format!("{path}/{inner}"),
            source,
        },
        source => GitError::Submodule {
            parent: parent.to_owned(),
            path: path.to_owned(),
            source: Box::new(source),
        },
    }
}

/// The bare clone of a repository below the home directory, locked while
/// this is held.
struct Repository {
    url: String,
    fetch_url: String,
    dir: PathBuf,
    _lock: FileLock,
}

impl Repository {
    /// Clones the repository, or fetches its branches and tags unless it
    /// already has `wanted`.
    fn open(session: &Session, url: &str, wanted: Option<&CommitId>) -> Result<Self, GitError> {
        let fetch_url = session.settings.mirrored(url);
        let dir = session.home.git()?.join(store::key(url));
        // Other fracht processes may clone or fetch the same repository.
        let lock = fsx::lock(&store::lock_file(&dir), || {})?;
        let repository = Self { url: url.to_owned(), fetch_url, dir, _lock: lock };
        let offline = session.http.offline();
        store::remove_partials(&repository.dir)?;
        let usable = || {
            repository.dir.join("HEAD").is_file()
                && repository.dir.join("objects").is_dir()
                && repository.git(&["rev-parse", "--git-dir"]).is_ok()
        };
        if repository.dir.exists() && !usable() {
            fsx::remove_dir_all(&repository.dir)?;
        }
        if !repository.dir.is_dir() {
            if offline {
                return Err(GitError::Offline { url: url.to_owned() });
            }
            let partial = store::partial(&repository.dir);
            let target = partial.to_string_lossy().into_owned();
            let cloned = run(
                url,
                Git::new(),
                &["clone", "--bare", "--quiet", "--", &repository.fetch_url, &target],
            )
            .and_then(|_| {
                std::fs::rename(&partial, &repository.dir)
                    .map_err(|error| GitError::Io(fsx::error("create", &repository.dir)(error)))
            });
            if let Err(error) = cloned {
                let _ = fsx::remove_dir_all(&partial);
                return Err(error);
            }
        } else if !offline && !wanted.is_some_and(|commit| repository.has(commit)) {
            repository.git(&[
                "fetch",
                "--quiet",
                "--force",
                "--tags",
                "--",
                &repository.fetch_url,
                "+refs/heads/*:refs/heads/*",
            ])?;
        }
        Ok(repository)
    }

    /// Makes sure that `commit` is there, also if no branch or tag holds it,
    /// as a submodule's commit need not be on one.
    fn fetch_commit(self, session: &Session, commit: &CommitId) -> Result<Self, GitError> {
        if self.has(commit) {
            return Ok(self);
        }
        if session.http.offline() {
            return Err(GitError::OfflineCommit { url: self.url.clone(), commit: commit.clone() });
        }
        // Not every server hands out a commit that no branch or tag holds, and
        // old git cannot ask for one, so a failure here is no error yet. The
        // ref keeps the commit from `git gc`.
        let refspec = format!("+{commit}:refs/fracht/{commit}");
        let _ = self.git(&["fetch", "--quiet", "--", &self.fetch_url, &refspec]);
        if self.has(commit) {
            return Ok(self);
        }
        Err(GitError::NoSuchCommit { url: self.url.clone(), commit: commit.clone() })
    }

    fn has(&self, commit: &CommitId) -> bool {
        self.git(&["cat-file", "-e", commit.as_str()]).is_ok()
    }

    fn git(&self, args: &[&str]) -> Result<Vec<u8>, GitError> {
        run(&self.url, Git::new().git_dir(&self.dir), args)
    }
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
