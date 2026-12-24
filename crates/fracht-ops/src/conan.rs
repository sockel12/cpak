//! Runs `conan install` for `[conan]` when what it reads has changed, and
//! reads the run and build environments it generated.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use fracht_core::checksum::Sha256;
use fracht_core::conan::{
    self, BuildProfileUnsupported, ConanTable, Dialect, Proof, Record, UnsupportedVersion,
};
use fracht_core::environment::ToolEnvironment;
use fracht_core::layout;
use fracht_core::plan::CommandSpec;
use fracht_core::target::TargetName;
use fracht_core::tools::CONAN;
use fracht_core::version::{Version, VersionReq};

use crate::detect::Env;
use crate::fsx::{self, IoError};
use crate::home::Home;
use crate::script_env::{self, ScriptEnvError};
use crate::tools::{self, ToolError};

/// How deep a conanfile's `layout()` may put the generated files below the output directory.
const LAYOUT_DEPTH: usize = 4;
/// The directory of fracht's home that holds a [`Proof`] for every install.
const PROOFS_DIR: &str = "conan";

#[derive(Debug, thiserror::Error)]
pub enum ConanError {
    #[error("{owner} has [conan], but {source}")]
    Tool { owner: Owner, source: ToolError },
    #[error(
        "{} does not tell its version, so fracht cannot tell how to drive it\n  \
         `{} --version` should print `Conan version <version>`; fracht drives Conan {}, \
         set CONAN to one of them",
        program.display(), program.display(), conan::supported()
    )]
    NoVersion { program: PathBuf },
    #[error(transparent)]
    Unsupported(#[from] UnsupportedVersion),
    #[error(transparent)]
    BuildProfile(#[from] BuildProfileUnsupported),
    #[error(
        "`conanfile` under [conan] is `{conanfile}`, which does not exist\n  \
         looked for {}; create it, or correct the path, which is relative to the package root",
        path.display()
    )]
    NoConanfile { conanfile: String, path: PathBuf },
    #[error("{}", fracht_core::tools::cannot_run(program, source))]
    Spawn { program: PathBuf, source: io::Error },
    #[error(
        "conan install failed ({status}); its messages are above\n  \
         the command was, in {}: {command}\n  \
         if Conan names a missing binary, build it once with that command and `--build=missing`; \
         Conan keeps it in its cache",
        cwd.display()
    )]
    Failed { status: String, command: String, cwd: PathBuf },
    #[error(
        "Conan has installed nothing in {} yet, and --offline runs nothing that may download\n  \
         run `fracht fetch`, or the command without --offline, where the network is available",
        dir.display()
    )]
    OfflineNothingInstalled { dir: PathBuf },
    #[error(
        "what Conan installed in {} is out of date, and --offline runs nothing that may download\n  \
         run `fracht fetch`, or the command without --offline, where the network is available",
        dir.display()
    )]
    OfflineOutOfDate { dir: PathBuf },
    #[error(
        "cannot read the environments that Conan generated: {source}\n  \
         run `fracht clean` to have Conan generate them again"
    )]
    RunEnvironment { source: ScriptEnvError },
    #[error(
        "Conan installed into {}, but fracht cannot record that in its home: {reason}\n  \
         fracht sources the scripts Conan generated only once it has recorded them there; \
         make {proofs} writable, or set {} to a directory that is",
        dir.display(), fracht_core::brand::HOME_ENV
    )]
    Proof { dir: PathBuf, proofs: String, reason: String },
    #[error(transparent)]
    Io(#[from] IoError),
}

/// The Conan program and how it is driven.
#[derive(Clone, Debug)]
pub struct Conan {
    pub program: PathBuf,
    pub version: Version,
    pub dialect: &'static Dialect,
}

/// Whose `[conan]` an error is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    Package(String),
    Workspace(PathBuf),
}

impl fmt::Display for Owner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Package(name) => write!(f, "package `{name}`"),
            Self::Workspace(top) => write!(f, "the workspace in {}", top.display()),
        }
    }
}

/// The program that CONAN or PATH names, without starting it.
pub fn locate(owner: &Owner, env: &Env) -> Result<PathBuf, ConanError> {
    tools::find(&CONAN, env).map_err(|source| ConanError::Tool { owner: owner.clone(), source })
}

/// The program that CONAN or PATH names, in a version that `[tools]` accepts.
pub fn require(
    owner: &Owner,
    env: &Env,
    requirements: &BTreeMap<String, VersionReq>,
) -> Result<Conan, ConanError> {
    let program = tools::require(&CONAN, env, requirements)
        .map_err(|source| ConanError::Tool { owner: owner.clone(), source })?;
    identify(&program)
}

/// Asks the program for its version.
pub fn identify(program: &Path) -> Result<Conan, ConanError> {
    let version = tools::version(program)
        .map_err(|error| match error {
            ToolError::Spawn { program, source } => ConanError::Spawn { program, source },
            _ => ConanError::NoVersion { program: program.to_owned() },
        })?
        .ok_or_else(|| ConanError::NoVersion { program: program.to_owned() })?;
    let dialect = Dialect::of(program, &version)?;
    Ok(Conan { program: program.to_owned(), version, dialect })
}

/// An install to run, or that ran last.
pub struct Install {
    record: Record,
    root: PathBuf,
    output: PathBuf,
}

impl Install {
    /// What `conan install` would be for `table` with this Conan.
    pub fn new(
        conan: &Conan,
        root: &Path,
        target: Option<&TargetName>,
        table: &ConanTable,
    ) -> Result<Self, ConanError> {
        let conanfile = root.join(table.conanfile.as_str());
        if !conanfile.is_file() {
            return Err(ConanError::NoConanfile {
                conanfile: table.conanfile.as_str().to_owned(),
                path: conanfile,
            });
        }
        let var = |name: &str| std::env::var(name).ok();
        let user_home = std::env::var_os("HOME").filter(|home| !home.is_empty()).map(PathBuf::from);
        let profiles_of = |profile: Option<&conan::ProfileName>| {
            conan.dialect.profile_files(profile, root, var, user_home.as_deref())
        };
        let mut roots = profiles_of(table.profile.as_ref());
        if let Some(build) = &table.build_profile {
            roots.extend(profiles_of(Some(build)));
        }
        let profiles_dir = conan.dialect.profiles_dir(var, user_home.as_deref());
        let profiles = conan::profile_closure(&roots, profiles_dir.as_deref(), |path| {
            fsx::read_small_text(path, fsx::Small::PROFILE).ok()
        });
        let mut inputs = vec![(conanfile.clone(), digest(&conanfile)?)];
        inputs.extend(profiles.into_iter().map(|path| {
            let digest = profile_digest(&path);
            (path, digest)
        }));
        let lockfile = conan::lockfile(root, table);
        inputs.push((lockfile.clone(), digest(&lockfile)?));
        let output = layout::conan_dir(root, target);
        let args = conan.dialect.install_args(table, &output, (&conan.program, &conan.version))?;
        let record =
            Record { conan: conan.version.clone(), program: conan.program.clone(), args, inputs };
        Ok(Self { record, root: root.to_owned(), output })
    }

    pub fn command(&self) -> CommandSpec {
        CommandSpec {
            program: self.record.program.clone(),
            args: self.record.args.clone(),
            cwd: self.root.clone(),
        }
    }

    pub fn version(&self) -> &Version {
        &self.record.conan
    }

    /// Whether the last install that succeeded was made from what this one would be.
    pub fn is_current(&self) -> bool {
        recorded(&self.output).as_ref() == Some(&self.record)
    }

    /// Runs Conan with fracht's whole environment, as the user's own tool
    /// with its own settings, and shows what it prints on stderr while it
    /// runs. `display` is the command as it is shown in an error.
    pub fn run(&self, display: &str) -> Result<(), ConanError> {
        let dir = self.output.clone();
        let record = dir.join(conan::RECORD_FILE);
        if record.exists() {
            fsx::remove_file(&record)?;
        }
        fsx::create_dir_all(&dir)?;
        let command = self.command();
        let program = &command.program;
        let status = Command::new(program)
            .args(&command.args)
            .current_dir(&command.cwd)
            .stdin(Stdio::null())
            .stdout(io::stderr())
            .status()
            .map_err(|source| ConanError::Spawn { program: program.clone(), source })?;
        if !status.success() {
            return Err(ConanError::Failed {
                status: status.to_string(),
                command: display.to_owned(),
                cwd: command.cwd,
            });
        }
        let rendered = self.record.render();
        fsx::write(&record, &rendered)?;
        prove(&dir, &Sha256::of(rendered.as_bytes()))
    }
}

/// Where fracht's home keeps the proofs of installs, if there is a home.
fn proofs_dir() -> Option<PathBuf> {
    Home::from_env().ok().map(|home| home.root().join(PROOFS_DIR))
}

/// Records in fracht's home that Conan, run by fracht, wrote the scripts
/// in `output`, whose record has the digest `record`.
fn prove(output: &Path, record: &Sha256) -> Result<(), ConanError> {
    let failed = |proofs: &Path, reason: String| ConanError::Proof {
        dir: output.to_owned(),
        proofs: proofs.display().to_string(),
        reason,
    };
    let Some(proofs) = proofs_dir() else {
        return Err(ConanError::Proof {
            dir: output.to_owned(),
            proofs: "a home directory".to_owned(),
            reason: crate::home::NoHome.to_string(),
        });
    };
    let canonical = fs::canonicalize(output).map_err(|error| failed(&proofs, error.to_string()))?;
    let generators_dir = generators_dir_in(&canonical);
    let mut names: Vec<PathBuf> = match fs::read_dir(&generators_dir) {
        Ok(entries) => entries.flatten().map(|entry| entry.path()).collect(),
        Err(error) => {
            return Err(failed(&proofs, fsx::error("list", &generators_dir)(error).to_string()));
        }
    };
    names.sort();
    let mut scripts = Vec::new();
    for path in names {
        let is_script =
            path.file_name().and_then(|name| name.to_str()).is_some_and(conan::is_script);
        if !is_script || !path.is_file() {
            continue;
        }
        let digest = script_digest(&path)
            .ok_or_else(|| failed(&proofs, format!("cannot read {}", path.display())))?;
        scripts.push((path, digest));
    }
    let proof =
        Proof { output_dir: canonical.clone(), record: record.clone(), generators_dir, scripts };
    fsx::replace(&proofs.join(Proof::file_name(&canonical)), proof.render())
        .map_err(|error| failed(&proofs, error.to_string()))
}

fn script_digest(path: &Path) -> Option<Sha256> {
    fsx::read_small(path, fsx::Small::SCRIPT).ok().map(|bytes| Sha256::of(&bytes))
}

/// The record and the directory of the generated files of the install in
/// `root`, if fracht's home holds the proof that fracht ran it and its
/// scripts are those Conan wrote then; else there is no install.
fn proven(output: &Path) -> Option<(Record, Proof)> {
    let output = fs::canonicalize(output).ok()?;
    let text = fsx::read_small_text(&output.join(conan::RECORD_FILE), fsx::Small::RECORD).ok()?;
    let proofs = proofs_dir()?;
    let proof =
        fsx::read_small_text(&proofs.join(Proof::file_name(&output)), fsx::Small::RECORD).ok()?;
    let proof = Proof::parse(&proof)?;
    if !proof.proves(&output, &Sha256::of(text.as_bytes()), script_digest) {
        return None;
    }
    Some((Record::parse(&text)?, proof))
}

/// The digest of a profile, none for one that is not there or cannot be
/// read in full: Conan reports what is wrong with it when it runs.
fn profile_digest(path: &Path) -> Option<Sha256> {
    fsx::read_small(path, fsx::Small::PROFILE).ok().map(|bytes| Sha256::of(&bytes))
}

fn digest(path: &Path) -> Result<Option<Sha256>, IoError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(Sha256::of(&bytes))),
        Err(error)
            if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) =>
        {
            Ok(None)
        }
        Err(error) => Err(fsx::error("read", path)(error)),
    }
}

/// What the last install that succeeded in the Conan directory `output`
/// left, if it left anything readable and fracht's home proves that fracht
/// ran it.
pub fn recorded(output: &Path) -> Option<Record> {
    proven(output).map(|(record, _)| record)
}

/// Whether the install recorded in `root` would be made again from what is
/// there now, judged without starting Conan: with the program `program`
/// and the version the record names.
pub fn is_current(
    root: &Path,
    target: Option<&TargetName>,
    table: &ConanTable,
    program: &Path,
) -> Result<bool, ConanError> {
    let Some(record) = recorded(&layout::conan_dir(root, target)) else { return Ok(false) };
    let Ok(dialect) = Dialect::of(&record.program, &record.conan) else { return Ok(false) };
    let conan = Conan { program: program.to_owned(), version: record.conan.clone(), dialect };
    let install = Install::new(&conan, root, target, table)?;
    Ok(install.record == record)
}

/// The directory of the files Conan generated in the Conan directory
/// `output`, if fracht had it install there.
pub fn generators_dir(output: &Path) -> Option<PathBuf> {
    proven(output).map(|(_, proof)| proof.generators_dir)
}

/// Where the files are that Conan has just generated in `output`.
fn generators_dir_in(output: &Path) -> PathBuf {
    let output = output.to_owned();
    let mut dirs = vec![output.clone()];
    let mut level = vec![output.clone()];
    for _ in 0..LAYOUT_DEPTH {
        let mut next = Vec::new();
        for dir in &level {
            let Ok(entries) = fs::read_dir(dir) else { continue };
            let mut below: Vec<PathBuf> =
                entries.flatten().map(|entry| entry.path()).filter(|path| path.is_dir()).collect();
            below.sort();
            next.extend(below);
        }
        dirs.extend(next.iter().cloned());
        level = next;
    }
    conan::generators_dir(&output, &dirs, Path::is_file)
}

/// What Conan's scripts make of fracht's environment.
#[derive(Clone, Debug, Default)]
pub struct Environments {
    /// The variables that the run environment sets, sorted by name, with
    /// the values they have once it is applied to fracht's environment.
    pub run: Vec<(OsString, OsString)>,
    /// The same with the values the run environment sets in a known
    /// environment: lists such as `LD_LIBRARY_PATH` without the entries
    /// that fracht's own environment adds.
    pub run_alone: Vec<(OsString, OsString)>,
    /// For the tools of `[[generate]]` steps: the run environment with the
    /// build environment sourced after it, so that the build environment
    /// wins, as its programs are those meant to run during a build.
    pub tools: ToolEnvironment,
}

/// The environments that Conan generated in the Conan directory `output`, learnt with one start
/// of the shell; none if fracht has not had Conan install there, or if a
/// script is no longer the one Conan wrote.
pub fn environments(output: &Path) -> Result<Environments, ConanError> {
    let Some((record, proof)) = proven(output) else {
        return Ok(Environments::default());
    };
    let Ok(dialect) = Dialect::of(&record.program, &record.conan) else {
        return Ok(Environments::default());
    };
    let dir = &proof.generators_dir;
    let listed = |path: &Path| proof.lists(path);
    let stages = [dialect.run_scripts(dir, listed), dialect.build_scripts(dir, listed)];
    let sourced =
        script_env::sourced(&stages).map_err(|source| ConanError::RunEnvironment { source })?;
    let (Some(run), Some(tools)) = (sourced.first(), sourced.get(1)) else {
        return Ok(Environments::default());
    };
    Ok(Environments {
        run: script_env::os_variables(&run.variables),
        run_alone: script_env::os_variables(&run.known),
        tools: ToolEnvironment::new(tools, |bytes| script_env::os_string(bytes.to_vec())),
    })
}

/// Whether what Conan installed for `target` in `root` is there and would be made
/// again from what is there now, judged with the program it was made with.
pub fn has_current_install(root: &Path, target: Option<&TargetName>, table: &ConanTable) -> bool {
    let Some(record) = recorded(&layout::conan_dir(root, target)) else { return false };
    is_current(root, target, table, &record.program).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_owner_reads_as_the_package_or_the_workspace() {
        assert_eq!(Owner::Package("app".to_owned()).to_string(), "package `app`");
        assert_eq!(
            Owner::Workspace(PathBuf::from("/w/shop")).to_string(),
            "the workspace in /w/shop"
        );
    }
}
