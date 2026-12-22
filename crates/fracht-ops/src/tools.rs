//! Finds and runs the tools that work on a package's sources: clang-format,
//! clang-tidy and their kind.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;

use fracht_core::locale::{self, EnvChange};
use fracht_core::plan::CommandSpec;
use fracht_core::tools::{self, Tool};
use fracht_core::version::{Version, VersionReq};
use fracht_core::{brand, layout};

use crate::detect::Env;
use crate::fsx::{self, IoError};

#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("{}", not_found(.0))]
    NotFound(Tool),
    #[error(
        "{variable} is set to `{value}`, which does not exist\n  \
         set {variable} to a program that exists, or unset it to use the one in PATH"
    )]
    ChosenToolMissing { variable: &'static str, value: String },
    #[error("{}", tools::cannot_run(program, source))]
    Spawn { program: PathBuf, source: io::Error },
    #[error(
        "{} does not tell its version, so the requirement `{required}` in {} cannot be checked",
        path.display(), brand::MANIFEST_FILE
    )]
    NoVersion { path: PathBuf, required: VersionReq },
    #[error("{}", wrong_version(.0))]
    WrongVersion(Box<WrongVersion>),
}

#[derive(Debug)]
pub struct WrongVersion {
    pub tool: Tool,
    pub found: Version,
    pub required: VersionReq,
    pub path: PathBuf,
}

fn not_found(tool: &Tool) -> String {
    let program = tool.program;
    let mut text = format!("{program} not found\n  looked for `{program}` in PATH");
    if let Some(variable) = tool.variable {
        text.push_str(&format!("; set {variable} to point to it"));
    }
    text
}

fn wrong_version(wrong: &WrongVersion) -> String {
    let WrongVersion { tool, found, required, path } = wrong;
    let mut text = format!(
        "{} {found} does not satisfy the requirement `{required}` in {}\n  \
         found at {}; install a matching version",
        tool.program,
        brand::MANIFEST_FILE,
        path.display()
    );
    if let Some(variable) = tool.variable {
        text.push_str(&format!(" or set {variable} to one"));
    }
    text
}

/// The program the tool's variable names, or else the one on PATH.
pub fn find(tool: &Tool, env: &Env) -> Result<PathBuf, ToolError> {
    let chosen = tool.variable.and_then(|variable| {
        let value = std::env::var_os(variable).filter(|value| !value.is_empty())?;
        Some((variable, value))
    });
    match chosen {
        Some((variable, value)) => env.find(&value).ok_or_else(|| {
            let value = value.to_string_lossy().into_owned();
            ToolError::ChosenToolMissing { variable, value }
        }),
        None => env.find(OsStr::new(tool.program)).ok_or(ToolError::NotFound(*tool)),
    }
}

/// `None` if what the program prints for `--version` holds no version.
pub fn version(program: &Path) -> Result<Option<Version>, ToolError> {
    let output = Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .map_err(|source| ToolError::Spawn { program: program.to_owned(), source })?;
    Ok(tools::parse_version(&String::from_utf8_lossy(&output.stdout)))
}

/// Finds the tool and, if the manifest's `[tools]` table names it, checks
/// that its version is one the package accepts.
pub fn require(
    tool: &Tool,
    env: &Env,
    requirements: &BTreeMap<String, VersionReq>,
) -> Result<PathBuf, ToolError> {
    let path = find(tool, env)?;
    if let Some(required) = requirements.get(tool.program) {
        let required = required.clone();
        match version(&path)? {
            Some(found) if required.matches(&found) => {}
            Some(found) => {
                let wrong = WrongVersion { tool: *tool, found, required, path };
                return Err(ToolError::WrongVersion(Box::new(wrong)));
            }
            None => return Err(ToolError::NoVersion { path, required }),
        }
    }
    Ok(path)
}

/// The files a tool that rewrites them may touch.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct OwnFiles {
    /// The package's own C and C++ files, relative to its root, sorted.
    pub files: Vec<String>,
    /// The links among them that lead out of the package, relative to its root, sorted.
    pub leading_out: Vec<String>,
}

/// The C and C++ files in `include/`, `src/` and `tests/` and those of
/// `others` that lie in the package, also through a link inside it.
pub fn own_files(root: &Path, others: &[String]) -> Result<OwnFiles, IoError> {
    const OWN: fsx::Walk = fsx::Walk {
        hidden: fsx::Hidden::Skip,
        links: fsx::Links::FollowInside,
        bad_links: fsx::BadLinks::Report,
        vanished: fsx::Vanished::Fail,
    };
    let in_layout = |path: &str| {
        let top = path.split('/').next().unwrap_or_default();
        layout::REQUIRED_DIRS.contains(&top)
    };
    let mut own = OwnFiles::default();
    fsx::walk(root, OWN, |entry| {
        if !in_layout(&entry.relative) {
            return Ok::<_, IoError>(false);
        }
        match entry.kind {
            fsx::Kind::Dir => return Ok(true),
            fsx::Kind::NotDir(metadata)
                if metadata.is_file() && layout::is_code(&entry.relative) =>
            {
                own.files.push(entry.relative);
            }
            fsx::Kind::BadLink(fsx::BadLink::LeadsOutside) => own.leading_out.push(entry.relative),
            _ => {}
        }
        Ok(false)
    })?;
    let real_root = fs::canonicalize(root).map_err(fsx::error("inspect", root))?;
    for file in others.iter().filter(|file| layout::is_code(file)) {
        match fs::canonicalize(root.join(file)) {
            Ok(real) if real.starts_with(&real_root) => own.files.push(file.clone()),
            _ => own.leading_out.push(file.clone()),
        }
    }
    own.files.sort();
    own.leading_out.sort();
    Ok(own)
}

#[derive(Debug)]
pub struct Outcome {
    pub success: bool,
    /// How the process ended, e.g. `exit status: 1`.
    pub status: String,
    pub stdout: String,
    pub stderr: String,
}

pub fn run(command: &CommandSpec) -> Result<Outcome, ToolError> {
    let output = in_english(&mut Command::new(&command.program))
        .args(&command.args)
        .current_dir(&command.cwd)
        .stdin(Stdio::null())
        .output()
        .map_err(|source| ToolError::Spawn { program: command.program.clone(), source })?;
    Ok(Outcome {
        success: output.status.success(),
        status: output.status.to_string(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// For a compiler or clang tool whose messages fracht reads or keeps.
pub(crate) fn in_english(command: &mut Command) -> &mut Command {
    for change in locale::english_messages(std::env::var_os("LC_ALL").as_deref()) {
        match change {
            EnvChange::Set(name, value) => command.env(name, value),
            EnvChange::Remove(name) => command.env_remove(name),
        };
    }
    command
}

/// Runs the commands, at most `jobs` at a time. `finished` gets each result
/// with the command's position as soon as it is there, and always on the
/// calling thread, so it can print one command's output in one piece.
pub fn run_all(
    commands: &[CommandSpec],
    jobs: usize,
    mut finished: impl FnMut(usize, Result<Outcome, ToolError>),
) {
    let next = AtomicUsize::new(0);
    let (sender, receiver) = mpsc::channel();
    thread::scope(|scope| {
        for _ in 0..jobs.clamp(1, commands.len().max(1)) {
            let (sender, next) = (sender.clone(), &next);
            scope.spawn(move || {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(command) = commands.get(index) else { return };
                    if sender.send((index, run(command))).is_err() {
                        return;
                    }
                }
            });
        }
        drop(sender);
        for (index, result) in receiver {
            finished(index, result);
        }
    });
}

/// Collects the fixes clang-tidy suggests, one file per run, until they are
/// applied together. Removed when dropped.
pub struct FixesDir {
    path: PathBuf,
}

impl FixesDir {
    /// Creates the directory, empty, below `parent`.
    pub fn create(parent: &Path) -> Result<Self, IoError> {
        let path = parent.join(format!("tidy-fixes-{}", std::process::id()));
        fsx::remove_dir_all(&path)?;
        fsx::create_dir_all(&path)?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn file(&self, number: usize) -> PathBuf {
        self.path.join(format!("{number}.yaml"))
    }

    /// Removes the fixes for the source of `number` if they change a file
    /// outside `root`, and returns those files where they really are.
    pub fn withdraw_outside(&self, number: usize, root: &Path) -> Result<Vec<PathBuf>, IoError> {
        let file = self.file(number);
        let text = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => return Err(fsx::error("read", &file)(source)),
        };
        let real_root = fs::canonicalize(root).map_err(fsx::error("inspect", root))?;
        let outside: Vec<PathBuf> = tools::files_in_fixes(&text)
            .into_iter()
            .map(|changed| {
                let path = root.join(changed);
                fs::canonicalize(&path).unwrap_or(path)
            })
            .filter(|real| !real.starts_with(&real_root))
            .collect();
        if !outside.is_empty() {
            fsx::remove_file(&file)?;
        }
        Ok(outside)
    }

    pub fn is_empty(&self) -> Result<bool, IoError> {
        Ok(fsx::files_below(&self.path)?.is_empty())
    }
}

impl Drop for FixesDir {
    fn drop(&mut self) {
        let _ = fsx::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    #[cfg(unix)]
    #[test]
    fn fixes_that_change_a_file_outside_the_package_are_withdrawn() {
        let root = TestDir::new("tools-fixes");
        let package = root.join("app");
        fsx::write(&package.join("src/main.cpp"), "").unwrap();
        fsx::write(&root.join("outside/shared.hpp"), "").unwrap();
        std::os::unix::fs::symlink("../../outside", package.join("src/shared")).unwrap();
        let fixes = FixesDir::create(&package.join("build")).unwrap();
        fsx::write(&fixes.file(0), "---\nMainSourceFile: 'src/main.cpp'\n...\n").unwrap();
        fsx::write(
            &fixes.file(1),
            "---\nMainSourceFile: 'src/main.cpp'\nDiagnostics:\n  - FilePath: 'src/shared/shared.hpp'\n...\n",
        )
        .unwrap();

        assert!(fixes.withdraw_outside(0, &package).unwrap().is_empty());
        assert!(fixes.file(0).is_file());
        let outside = fixes.withdraw_outside(1, &package).unwrap();
        assert_eq!(outside, [fs::canonicalize(root.join("outside/shared.hpp")).unwrap()]);
        assert!(!fixes.file(1).exists());
        assert!(fixes.withdraw_outside(2, &package).unwrap().is_empty());
    }
}
