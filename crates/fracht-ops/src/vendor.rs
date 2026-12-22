//! The copies of dependencies in a project's `vendor/` directory, and the
//! record next to each that ties it to the lockfile.
//!
//! The archive a copy came from cannot be checked again: an archive that
//! another tool made does not come out of packing the files again with the
//! same bytes, and git dependencies have no archive. So `fracht vendor`
//! records the source and checksum the lockfile names, and a checksum of the
//! files it copied, and a copy is used only while both still match.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use fracht_core::brand;
use fracht_core::checksum::Sha256;
use fracht_core::lockfile::{LockedPackage, LockedSource, Lockfile};
use fracht_core::name::{PackageName, package_id};
use fracht_core::version::Version;
use serde::{Deserialize, Serialize};

use crate::fsx::{self, IoError};
use crate::package::VENDOR_DIR;

/// Inside each copy. Hidden, so that no build and no package picks it up.
pub const RECORD_FILE: &str = ".fracht-vendored";
const RECORD_HEADER: &str = "# Written by `fracht vendor`. Builds use this directory only while \
                             its files and Fracht.lock match what is recorded here.\n";

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    source: Option<LockedSource>,
    checksum: Option<Sha256>,
    files: Sha256,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Matches,
    Missing,
    /// The copy has no record of what it was copied from.
    Unrecorded,
    /// Copied from another source or archive than the lockfile names.
    OtherSource,
    /// The files were changed after they were copied.
    Changed,
}

/// A package of the lockfile that `vendor/` does not hold as recorded.
#[derive(Debug)]
pub struct Stale {
    pub name: PackageName,
    pub version: Version,
    pub status: Status,
}

impl fmt::Display for Stale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let dir = format!("{VENDOR_DIR}/{}", package_id(&self.name, &self.version));
        let (name, version) = (&self.name, &self.version);
        match self.status {
            Status::Matches => write!(f, "{name} {version}: {dir} is up to date"),
            Status::Missing => write!(f, "{name} {version}: {VENDOR_DIR}/ has no copy of it"),
            Status::Unrecorded => write!(
                f,
                "{name} {version}: {dir} has no {RECORD_FILE} file, which says what it was copied from"
            ),
            Status::OtherSource => write!(
                f,
                "{name} {version}: {dir} was copied from another archive or commit than the one {} records",
                brand::LOCK_FILE
            ),
            Status::Changed => write!(
                f,
                "{name} {version}: the files in {dir} differ from the ones `{} vendor` copied there",
                brand::TOOL_NAME
            ),
        }
    }
}

/// Records what a copy that was just made came from.
pub fn record(dir: &Path, locked: &LockedPackage) -> Result<(), IoError> {
    let record = Record {
        source: locked.source.clone(),
        checksum: locked.checksum.clone(),
        files: files_checksum(dir)?,
    };
    // Two optional strings and a digest always serialize.
    let text = toml::to_string(&record).unwrap_or_default();
    fsx::replace(&dir.join(RECORD_FILE), format!("{RECORD_HEADER}{text}"))
}

/// The copies a session has checked. Their files are read in full, so each
/// copy is checked once for each record it has.
#[derive(Debug, Default)]
pub struct Checks {
    known: Mutex<BTreeMap<CheckKey, Status>>,
}

type CheckKey = (PathBuf, Option<String>, Option<Sha256>, Option<String>);

impl Checks {
    /// Whether `dir` holds the copy of `locked` as `fracht vendor` made it.
    pub fn status(&self, dir: &Path, locked: &LockedPackage) -> Result<Status, IoError> {
        let record = fsx::read_small_text(&dir.join(RECORD_FILE), fsx::Small::RECORD).ok();
        let source = locked.source.as_ref().map(LockedSource::to_string);
        let key = (dir.to_owned(), source, locked.checksum.clone(), record);
        if let Some(status) = self.known().get(&key) {
            return Ok(*status);
        }
        let status = check(dir, locked)?;
        self.known().insert(key, status);
        Ok(status)
    }

    fn known(&self) -> MutexGuard<'_, BTreeMap<CheckKey, Status>> {
        // A panic while the lock was held leaves at worst a missing entry.
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn check(dir: &Path, locked: &LockedPackage) -> Result<Status, IoError> {
    if !dir.join(brand::MANIFEST_FILE).is_file() {
        return Ok(Status::Missing);
    }
    let record_file = dir.join(RECORD_FILE);
    if !record_file.is_file() {
        return Ok(Status::Unrecorded);
    }
    let Ok(record) =
        toml::from_str::<Record>(&fsx::read_small_text(&record_file, fsx::Small::RECORD)?)
    else {
        return Ok(Status::Changed);
    };
    Ok(if record.source != locked.source || record.checksum != locked.checksum {
        Status::OtherSource
    } else if record.files != files_checksum(dir)? {
        Status::Changed
    } else {
        Status::Matches
    })
}

/// The packages of the project's lockfile that `fracht vendor` would copy
/// but that `vendor/` does not hold as recorded. Empty if the project has
/// no `vendor/` or no usable lockfile.
pub fn stale(project: &Path, checks: &Checks) -> Result<Vec<Stale>, IoError> {
    let vendor_dir = project.join(VENDOR_DIR);
    let lock_file = project.join(brand::LOCK_FILE);
    if !vendor_dir.is_dir() || !lock_file.is_file() {
        return Ok(Vec::new());
    }
    let Ok(lockfile) = Lockfile::parse(&fsx::read_small_text(&lock_file, fsx::Small::LOCKFILE)?)
    else {
        return Ok(Vec::new());
    };
    let mut stale = Vec::new();
    for locked in &lockfile.packages {
        // Path dependencies have no source, and built-in packages travel with the executable.
        if matches!(locked.source, None | Some(LockedSource::Builtin)) {
            continue;
        }
        let dir = vendor_dir.join(package_id(&locked.name, &locked.version));
        let status = checks.status(&dir, locked)?;
        if status != Status::Matches {
            let (name, version) = (locked.name.clone(), locked.version.clone());
            stale.push(Stale { name, version, status });
        }
    }
    Ok(stale)
}

/// The directories below `vendor/` that the lockfile no longer names.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    /// Copies `fracht vendor` made, now removed.
    pub removed: Vec<String>,
    /// Left in place: without a record, fracht did not make them.
    pub foreign: Vec<String>,
}

/// Removes the copies in `vendor_dir` of packages that `lockfile` no
/// longer has, as after an update. Sorted by name.
pub fn prune(vendor_dir: &Path, lockfile: &Lockfile) -> Result<Pruned, IoError> {
    let mut pruned = Pruned::default();
    let Ok(entries) = std::fs::read_dir(vendor_dir) else { return Ok(pruned) };
    let named: Vec<String> = lockfile
        .packages
        .iter()
        .filter(|locked| !matches!(locked.source, None | Some(LockedSource::Builtin)))
        .map(|locked| package_id(&locked.name, &locked.version))
        .collect();
    let mut names = Vec::new();
    for entry in entries {
        names.push(entry.map_err(fsx::error("list", vendor_dir))?.file_name());
    }
    names.sort();
    for name in names {
        let shown = name.to_string_lossy().into_owned();
        let dir = vendor_dir.join(&name);
        let is_dir = std::fs::symlink_metadata(&dir).is_ok_and(|metadata| metadata.is_dir());
        if !is_dir || named.contains(&shown) {
            continue;
        }
        if dir.join(RECORD_FILE).is_file() {
            fsx::remove_dir_all(&dir)?;
            pruned.removed.push(shown);
        } else {
            pruned.foreign.push(shown);
        }
    }
    Ok(pruned)
}

/// A checksum of the paths, executable bits and contents of the files below
/// `dir`, without hidden ones.
fn files_checksum(dir: &Path) -> Result<Sha256, IoError> {
    let mut listing = String::new();
    for file in fsx::files_below(dir)? {
        let path = dir.join(&file);
        let contents = Sha256::of(&fsx::read(&path)?);
        let mode = if fsx::is_executable(&path)? { "755" } else { "644" };
        listing.push_str(&format!("{mode} {contents} {file}\n"));
    }
    Ok(Sha256::of(listing.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    #[test]
    fn copy_matches_until_its_files_or_the_lockfile_change() {
        let dir = TestDir::new("vendor");
        fsx::write(&dir.join("Fracht.toml"), "[package]\n").unwrap();
        fsx::write(&dir.join("src/a.cpp"), "int a;\n").unwrap();
        let locked = LockedPackage {
            name: "a".parse().unwrap(),
            version: "1.0.0".parse().unwrap(),
            source: Some(LockedSource::Registry("default".parse().unwrap())),
            checksum: Some(Sha256::of(b"archive")),
        };
        assert_eq!(check(&dir, &locked).unwrap(), Status::Unrecorded);
        record(&dir, &locked).unwrap();
        assert_eq!(check(&dir, &locked).unwrap(), Status::Matches);

        let other = LockedPackage { checksum: Some(Sha256::of(b"other")), ..locked.clone() };
        assert_eq!(check(&dir, &other).unwrap(), Status::OtherSource);
        let company = Some(LockedSource::Registry("company".parse().unwrap()));
        let elsewhere = LockedPackage { source: company, ..locked.clone() };
        assert_eq!(check(&dir, &elsewhere).unwrap(), Status::OtherSource);

        fsx::write(&dir.join("src/b.cpp"), "").unwrap();
        assert_eq!(check(&dir, &locked).unwrap(), Status::Changed);
        std::fs::remove_file(dir.join("src/b.cpp")).unwrap();
        fsx::write(&dir.join(".hidden"), "").unwrap();
        assert_eq!(check(&dir, &locked).unwrap(), Status::Matches);
        fsx::write(&dir.join("src/a.cpp"), "int b;\n").unwrap();
        assert_eq!(check(&dir, &locked).unwrap(), Status::Changed);

        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(check(&dir, &locked).unwrap(), Status::Missing);
    }

    #[test]
    fn prune_removes_only_copies_it_made_that_the_lockfile_no_longer_names() {
        let vendor = TestDir::new("vendor-prune");
        let locked = |name: &str, version: &str| LockedPackage {
            name: name.parse().unwrap(),
            version: version.parse().unwrap(),
            source: Some(LockedSource::Registry("default".parse().unwrap())),
            checksum: Some(Sha256::of(b"archive")),
        };
        for (name, version) in [("a", "1.2.0"), ("a", "1.3.0"), ("b", "1.0.0")] {
            let dir = vendor.join(format!("{name}-{version}"));
            fsx::write(&dir.join("Fracht.toml"), "[package]\n").unwrap();
            record(&dir, &locked(name, version)).unwrap();
        }
        fsx::write(&vendor.join("mine/notes.txt"), "").unwrap();
        fsx::write(&vendor.join("README"), "").unwrap();
        let lockfile = Lockfile::new(vec![locked("a", "1.3.0")]);

        let pruned = prune(&vendor, &lockfile).unwrap();

        let removed = ["a-1.2.0", "b-1.0.0"].map(str::to_owned).to_vec();
        assert_eq!(pruned, Pruned { removed, foreign: vec!["mine".to_owned()] });
        assert_eq!(crate::testdir::names(&vendor), ["README", "a-1.3.0", "mine"]);
    }

    #[test]
    fn a_copy_recorded_after_it_was_checked_matches() {
        let dir = TestDir::new("vendor-again");
        fsx::write(&dir.join("Fracht.toml"), "[package]\n").unwrap();
        let locked = LockedPackage {
            name: "a".parse().unwrap(),
            version: "1.0.0".parse().unwrap(),
            source: Some(LockedSource::Registry("default".parse().unwrap())),
            checksum: Some(Sha256::of(b"archive")),
        };
        let checks = Checks::default();
        assert_eq!(checks.status(&dir, &locked).unwrap(), Status::Unrecorded);
        record(&dir, &locked).unwrap();
        assert_eq!(checks.status(&dir, &locked).unwrap(), Status::Matches);
    }
}
