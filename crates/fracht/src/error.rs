//! The errors of the command line itself. The binary hands on the typed
//! errors of `fracht-core` and `fracht-ops` as they are.

use std::fmt;
use std::path::PathBuf;

use fracht_core::brand::{LOCK_FILE, MANIFEST_FILE, TOOL_NAME};
use fracht_core::cxx_std::CxxStd;
use fracht_core::manifest::ManifestError;
use fracht_core::name::PackageName;
use fracht_core::settings::DEFAULT_REGISTRY;
use fracht_core::target::TargetName;
use fracht_ops::fsx::IoError;

use crate::templates;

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
    #[error(
        "`-p {name}` names no package here: {} holds the package `{own}`, which is in no \
         workspace\n  leave `-p` out, or run the command in the package `{name}`",
        .dir.display()
    )]
    NotHere { name: PackageName, dir: PathBuf, own: PackageName },
    #[error(
        "`{TOOL_NAME} {command}` acts on one package, but {count} members of the workspace in {} \
         are selected\n  choose one with `-p <name>`, or run the command in its directory; the \
         members are {members}",
        .top.display()
    )]
    SeveralSelected { command: String, count: usize, top: PathBuf, members: String },
    #[error("`{TOOL_NAME} {command}` found no package to act on")]
    NoneSelected { command: String },
    #[error(
        "`--features` names features of one package, but {0} members of the workspace are \
         selected\n  choose the member with `-p <name>`"
    )]
    FeaturesOfSeveral(usize),
    #[error("no package to load")]
    NothingToLoad,
    #[error("no package to build")]
    NothingToBuild,
    #[error(
        "{} is not a directory, but fracht keeps its build output in a directory of that name\n  \
         move or rename it",
        .0.display()
    )]
    BuildDirNotADir(PathBuf),
    #[error("{text}{}", .foreign.as_ref().map(|target| format!("\n  {}", NotHere(target))).unwrap_or_default())]
    CannotRun { text: String, foreign: Option<TargetName> },
    #[error("{} of {total} test programs failed\n  {}", .failed.len(), .failed.join("\n  "))]
    TestsFailed { failed: Vec<String>, total: usize },
    #[error("the package has no graph")]
    NoGraph,
    #[error("a git dependency needs --tag, --rev or --branch")]
    GitWithoutReference,
    #[error(
        "`{name}` was not found in any source{}",
        .settings.as_ref().map(|settings| format!(
            "\n  no registry is configured; add [registries.{DEFAULT_REGISTRY}] with its `index` to {}",
            settings.display()
        )).unwrap_or_default()
    )]
    NotFound { name: PackageName, settings: Option<PathBuf> },
    #[error(
        "none of the {offered} versions of `{name}` can be used{}; name a requirement with \
         `{name}@<req>` to see why",
        .standard.map(|standard| format!(" with {standard}")).unwrap_or_default()
    )]
    NoUsableVersion { name: PackageName, offered: usize, standard: Option<CxxStd> },
    #[error("{error}\n{restoring}\n  {} keeps the change; undo it by hand", .path.display())]
    NotRestored { error: Error, restoring: IoError, path: PathBuf },
    #[error("{} failed ({status})", .program.display())]
    ToolFailed { program: PathBuf, status: String },
    #[error("{count} of {all} need formatting\n  `{TOOL_NAME} fmt` formats them")]
    NeedFormatting { count: usize, all: String },
    #[error(
        "{} is not a source file of {}\n  clang-tidy checks the files that are compiled; headers \
         are checked through the sources that include them",
        .file.display(),
        .package.as_ref().map_or_else(
            || "a selected member of the workspace".to_owned(),
            |package| format!("package `{package}`")
        )
    )]
    NotASource { file: PathBuf, package: Option<PackageName> },
    #[error(
        "clang-tidy reported errors in {} of {total} {}{}",
        .failed.len(),
        files(.total),
        .failed.iter().map(|name| format!("\n  {name}")).collect::<String>()
    )]
    TidyReported { failed: Vec<String>, total: usize },
    #[cfg(not(target_pointer_width = "64"))]
    #[error(
        "the language server is not part of 32-bit builds of fracht; \
         run `fracht lsp` from a 64-bit build (x86_64 or arm64)"
    )]
    NoLanguageServer,
    #[error("{}: {source}", .path.display())]
    UnreadableManifest { path: PathBuf, source: ManifestError },
    #[error("{}: {reason}", .path.display())]
    ManifestNotEdited { path: PathBuf, reason: String },
    #[error(
        "{} exists, so `--cxx-std` and `--license` have no [workspace.package] to set\n  \
         leave them out, or set `cxx-std` and `license` in {MANIFEST_FILE} yourself",
        .manifest.display()
    )]
    WorkspaceOptions { manifest: PathBuf },
    #[error(
        "{} is below the workspace in {}, and a workspace cannot hold another\n  \
         create it outside that workspace, or add \"{relative}\" to `exclude` under [workspace] \
         in {} first; `{TOOL_NAME} new <name>` there creates a package",
        .dir.display(),
        .top.display(),
        .manifest.display()
    )]
    InsideWorkspace { dir: PathBuf, top: PathBuf, relative: String, manifest: PathBuf },
    #[error(
        "`--template {name}` looks like a path, but `--template` takes the name of a \
         template{}\n  copy or link the template there and pass its name",
        .templates.as_ref().map(|dir| format!(", a directory in {}", dir.display())).unwrap_or_default()
    )]
    TemplateNotAName { name: String, templates: Option<PathBuf> },
    #[error(
        "there is no template `{name}`{}\n  `new --eject-template <dir>` writes the built-in \
         template as a starting point",
        .templates.as_ref().map(|dir| format!(" in {}", dir.display())).unwrap_or_default()
    )]
    NoTemplate { name: String, templates: Option<PathBuf> },
    #[error(
        "the template in {} {missing}\n  a template is laid out as\n    \
         {base}/             files every package gets, such as {MANIFEST_FILE}\n    \
         {bin}/src/main.cpp  the program of an application\n  \
         `new --eject-template <dir>` writes the built-in template in this layout",
        .dir.display(),
        base = templates::BASE_LAYER,
        bin = templates::BIN_LAYER
    )]
    TemplateLayout { dir: PathBuf, missing: String },
    #[error(
        "{} {what}\n  `--eject-template` writes into a new or empty directory; name another one",
        .dir.display()
    )]
    EjectInto { dir: PathBuf, what: &'static str },
    #[error("{LOCK_FILE} is missing")]
    NoLockfile,
}

fn files(total: &usize) -> &'static str {
    if *total == 1 { "file" } else { "files" }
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
