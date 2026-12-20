//! Turns a package directory into the archive and index entry a registry stores.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use fracht_core::archive::{self, ArchiveError, Entry};
use fracht_core::brand;
use fracht_core::checksum::Sha256;
use fracht_core::index::{IndexEntry, IndexError};
use fracht_core::layout;

use crate::fsx::{self, BadLink, BadLinks, Hidden, IoError, Kind, Links, Vanished, Walk};
use crate::graph::{UPSTREAM_DIR, VENDOR_DIR};
use crate::package::Package;

/// Top-level files that travel with the sources if present.
const DOCUMENT_PREFIXES: [&str; 4] = ["LICENSE", "COPYING", "NOTICE", "README"];
/// Top-level directories that fracht fills itself, besides `build/`.
const OWN_DIRS: [&str; 2] = [VENDOR_DIR, UPSTREAM_DIR];

pub struct Packed {
    pub archive: Vec<u8>,
    pub entry: IndexEntry,
    /// Paths inside the archive, sorted.
    pub files: Vec<String>,
    /// What the user should know about how the files were chosen.
    pub notes: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum PackError {
    #[error("the package cannot be published: {0}")]
    Index(#[from] IndexError),
    #[error(transparent)]
    Archive(#[from] ArchiveError),
    #[error(
        "{link} is a symbolic link to {}, which {why}\n  \
         a package holds the files themselves; copy what it needs into the package, or remove the link",
        target.display()
    )]
    Link { link: String, target: PathBuf, why: &'static str },
    #[error("cannot ask git which files of {} it ignores: {message}", dir.display())]
    Git { dir: PathBuf, message: String },
    #[error(transparent)]
    Io(#[from] IoError),
}

pub fn pack(package: &Package) -> Result<Packed, PackError> {
    let (ignored_by_git, notes) = git_files(&package.root)?;
    // A CMake project may lie below `build/`, as zstd's does in `build/cmake`;
    // then only what fracht itself writes there stays out.
    let cmake_dir = package.cmake_source_dir();
    let keeps_build = package.manifest.source.is_none()
        && package.is_built_by_cmake()
        && cmake_dir
            .strip_prefix(&package.root)
            .is_ok_and(|dir| dir.starts_with(layout::BUILD_DIR));
    let all = collect(&package.root, ignored_by_git.as_ref(), keeps_build)?;
    let is_document = |name: &str| DOCUMENT_PREFIXES.iter().any(|prefix| name.starts_with(prefix));
    let in_dir = |file: &str, dirs: &[&str]| {
        file.split_once('/').is_some_and(|(top, _)| dirs.contains(&top))
    };
    let wanted = |file: &str| {
        if file == brand::MANIFEST_FILE || (!file.contains('/') && is_document(file)) {
            true
        } else if package.manifest.uses_fixed_layout() {
            in_dir(file, &layout::REQUIRED_DIRS)
                || package.sources.elsewhere.iter().any(|elsewhere| elsewhere == file)
        } else {
            // A recipe travels alone; its code is fetched from where `[source]` points.
            package.manifest.source.is_none()
        }
    };
    let found: Vec<Found> = all.into_iter().filter(|found| wanted(&found.path)).collect();

    let entries = found
        .iter()
        .map(|found| {
            let contents = fsx::read(&found.real)?;
            let executable = fsx::is_executable(&found.real)?;
            Ok(Entry { path: found.path.clone(), contents, executable })
        })
        .collect::<Result<Vec<_>, IoError>>()?;
    let archive = archive::pack(&entries)?;
    let entry = IndexEntry::from_manifest(&package.manifest, Sha256::of(&archive))?;
    let files = found.into_iter().map(|found| found.path).collect();
    Ok(Packed { archive, entry, files, notes })
}

/// The files of a git work tree that git does not ignore, tracked or not,
/// relative to `root`; `None` outside a work tree.
type GitFiles = Option<BTreeSet<String>>;

fn git_files(root: &Path) -> Result<(GitFiles, Vec<String>), PackError> {
    let git = |args: &[&str]| Command::new("git").args(args).current_dir(root).output();
    let failed = |message: String| PackError::Git { dir: root.to_owned(), message };
    // git ends every fatal error with the same status, so only its message
    // tells "not a repository" apart, and only untranslated.
    let probe = Command::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(root)
        .env("LC_ALL", "C")
        .env_remove("LANGUAGE")
        .output();
    let inside = match probe {
        Ok(output) if output.status.success() => {
            String::from_utf8_lossy(&output.stdout).trim() == "true"
        }
        Ok(output) => {
            let message = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            // Git before 1.8 wrote "Not a git repository".
            if !message.to_lowercase().contains("not a git repository") {
                return Err(failed(message));
            }
            false
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let note = format!(
                "git could not be run, so files that .gitignore names are packaged too; \
                 check the list with `{} package --list`",
                brand::TOOL_NAME
            );
            return Ok((None, vec![note]));
        }
        Err(error) => return Err(failed(error.to_string())),
    };
    if !inside {
        return Ok((None, Vec::new()));
    }
    let output = git(&["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .map_err(|error| failed(error.to_string()))?;
    if !output.status.success() {
        return Err(failed(String::from_utf8_lossy(&output.stderr).trim().to_owned()));
    }
    let files: BTreeSet<String> = output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| String::from_utf8_lossy(path).into_owned())
        .collect();
    if !files.contains(brand::MANIFEST_FILE) {
        let note = format!(
            "git ignores {} itself, so which files git ignores is not taken into account; \
             check the list with `{} package --list`",
            brand::MANIFEST_FILE,
            brand::TOOL_NAME
        );
        return Ok((None, vec![note]));
    }
    Ok((Some(files), Vec::new()))
}

/// A file to pack: its path in the archive and the file to read.
struct Found {
    path: String,
    real: PathBuf,
}

/// Every file below `root` that may go into an archive at all, sorted.
/// Hidden files, what fracht keeps in the package itself and what git
/// ignores are left out. A symbolic link is packed as what it points to,
/// which must lie inside the package.
fn collect(
    root: &Path,
    git: Option<&BTreeSet<String>>,
    keeps_build: bool,
) -> Result<Vec<Found>, PackError> {
    const PACKAGE: Walk = Walk {
        hidden: Hidden::Skip,
        links: Links::FollowInside,
        bad_links: BadLinks::Report,
        vanished: Vanished::Fail,
    };
    let real_root = root.canonicalize().map_err(fsx::error("resolve", root))?;
    let mut found = Vec::new();
    fsx::walk(&real_root, PACKAGE, |entry| {
        let (parent, name) = entry.relative.rsplit_once('/').unwrap_or(("", &entry.relative));
        let build_output = parent == layout::BUILD_DIR && layout::BUILD_OUTPUTS.contains(&name);
        let own = build_output
            || parent.is_empty()
                && (OWN_DIRS.contains(&name)
                    || name == brand::LOCK_FILE
                    || (name == layout::BUILD_DIR && !keeps_build));
        if own {
            return Ok(false);
        }
        if let Kind::BadLink(bad) = &entry.kind {
            let why = match bad {
                BadLink::Dangling(_) => "does not exist",
                BadLink::LeadsOutside => "lies outside the package",
                BadLink::LeadsBack => "contains the link itself",
            };
            let target = fs::read_link(&entry.path).unwrap_or_default();
            return Err(PackError::Link { link: entry.relative, target, why });
        }
        let is_dir = matches!(entry.kind, Kind::Dir);
        if !allowed_by_git(git, &entry.relative, is_dir && !entry.is_link) {
            return Ok(false);
        }
        if let Kind::NotDir(metadata) = &entry.kind
            && metadata.is_file()
        {
            let real = entry.target.unwrap_or(entry.path);
            found.push(Found { path: entry.relative, real });
        }
        Ok(is_dir)
    })?;
    found.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(found)
}

/// Whether git lists the file or something it is part of; for a
/// directory, whether git lists anything below it.
fn allowed_by_git(git: Option<&BTreeSet<String>>, relative: &str, is_dir: bool) -> bool {
    let Some(files) = git else { return true };
    let listed = relative
        .match_indices('/')
        .map(|(at, _)| &relative[..at])
        .chain([relative])
        .any(|path| files.contains(path));
    let below = format!("{relative}/");
    listed || (is_dir && files.range(below.clone()..).next().is_some_and(|f| f.starts_with(&below)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_decides_by_the_file_what_it_is_part_of_and_what_lies_below() {
        let files: BTreeSet<String> =
            ["src/a.cpp", "third_party/sub", "link"].map(str::to_owned).into();
        let git = Some(&files);
        assert!(allowed_by_git(git, "src", true));
        assert!(allowed_by_git(git, "src/a.cpp", false));
        assert!(!allowed_by_git(git, "src/secret.cpp", false));
        assert!(!allowed_by_git(git, "sr", true));
        assert!(allowed_by_git(git, "third_party/sub/x/y.h", false));
        assert!(allowed_by_git(git, "link/inner.h", false));
        assert!(!allowed_by_git(git, "cmake-build-debug", true));
        assert!(allowed_by_git(None, "anything", false));
    }
}
