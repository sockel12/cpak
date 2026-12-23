//! Package sources unpacked below the home directory. A source directory is
//! never changed once it exists.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use fracht_core::archive::Entry;
use fracht_core::checksum::Sha256;

use crate::fsx::{self, IoError};

const PARTIAL: &str = ".partial-";

/// A short name for a directory derived from a longer identity such as a URL.
pub fn key(identity: &str) -> String {
    Sha256::of(format!("{identity}\0").as_bytes()).abbreviated(16).to_owned()
}

/// Where a process creates `destination` before renaming it into place.
pub fn partial(destination: &Path) -> PathBuf {
    let mut partial = destination.as_os_str().to_owned();
    partial.push(format!("{PARTIAL}{}", std::process::id()));
    PathBuf::from(partial)
}

/// Removes what processes that were killed while creating `destination`
/// left behind. Only safe under the lock of `destination`.
pub fn remove_partials(destination: &Path) -> Result<(), IoError> {
    let (Some(parent), Some(name)) = (destination.parent(), destination.file_name()) else {
        return Ok(());
    };
    let prefix = format!("{}{PARTIAL}", name.to_string_lossy());
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(fsx::error("list", parent)(error)),
    };
    for entry in entries {
        let entry = entry.map_err(fsx::error("list", parent))?;
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            fsx::remove_dir_all(&entry.path())?;
        }
    }
    Ok(())
}

/// The lock file that guards the creation of `destination`.
pub fn lock_file(destination: &Path) -> PathBuf {
    let mut path = destination.as_os_str().to_owned();
    path.push(".lock");
    PathBuf::from(path)
}

/// Writes the entries to `destination` unless it exists. Nothing is left
/// there on failure.
pub fn place(destination: &Path, entries: &[Entry]) -> Result<(), IoError> {
    place_with(destination, |dir| write_entries(dir, entries))
}

/// Has `write` fill a new directory, which becomes `destination` once it
/// has succeeded, unless `destination` exists already. Nothing is left
/// there on failure.
pub fn place_with<E: From<IoError>>(
    destination: &Path,
    write: impl FnOnce(&Path) -> Result<(), E>,
) -> Result<(), E> {
    // One process at a time writes next to the destination and renames, so
    // that an interrupted run never leaves a half-filled directory behind.
    let _lock = fsx::lock(&lock_file(destination), || {})?;
    if destination.is_dir() {
        return Ok(());
    }
    remove_partials(destination)?;
    let partial = partial(destination);
    let written = fsx::create_dir_all(&partial)
        .map_err(E::from)
        .and_then(|()| write(&partial))
        .and_then(|()| {
            fs::rename(&partial, destination)
                .map_err(|error| E::from(fsx::error("create", destination)(error)))
        });
    if written.is_err() {
        // The first error is the one worth reporting.
        let _ = fsx::remove_dir_all(&partial);
    }
    written
}

/// Writes the entries below `dir`, which they must not leave.
pub fn write_entries(dir: &Path, entries: &[Entry]) -> Result<(), IoError> {
    fsx::create_dir_all(dir)?;
    for entry in entries {
        let path = dir.join(&entry.path);
        fsx::write(&path, &entry.contents)?;
        if entry.executable {
            make_executable(&path)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), IoError> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .map_err(fsx::error("change the mode of", path))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> Result<(), IoError> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::{TestDir, names};

    fn entry(path: &str, executable: bool) -> Entry {
        Entry { path: path.to_owned(), contents: b"x".to_vec(), executable }
    }

    #[test]
    fn a_key_stays_what_it_was_or_existing_caches_are_fetched_again() {
        assert_eq!(key("https://example.com/fmt.git"), "52044b19d89b2174");
    }

    #[test]
    fn failed_and_interrupted_unpacks_leave_nothing_behind() {
        let root = TestDir::new("store");
        let destination = root.join("pkg-1.0.0");
        fsx::write(&root.join("pkg-1.0.0.partial-1/half.h"), "").unwrap();
        fsx::write(&root.join("pkg-1.0.0-other.partial-1/half.h"), "").unwrap();

        let conflicting = [entry("include/u", false), entry("include/u/u.hpp", false)];
        assert!(place(&destination, &conflicting).is_err());
        assert_eq!(names(&root), ["pkg-1.0.0-other.partial-1", "pkg-1.0.0.lock"]);

        place(&destination, &[entry("run.sh", true), entry("src/a.cpp", false)]).unwrap();
        assert_eq!(names(&root), ["pkg-1.0.0", "pkg-1.0.0-other.partial-1", "pkg-1.0.0.lock"]);

        let late = root.join("late");
        let failed: Result<(), IoError> = place_with(&late, |dir| {
            write_entries(dir, &[entry("first.h", false)])?;
            assert!(dir.join("first.h").is_file());
            Err(fsx::error("write", dir)(io::Error::other("a late part failed")))
        });
        assert!(failed.is_err());
        assert_eq!(
            names(&root),
            ["late.lock", "pkg-1.0.0", "pkg-1.0.0-other.partial-1", "pkg-1.0.0.lock"]
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &str| {
                fs::metadata(destination.join(path)).unwrap().permissions().mode() & 0o777
            };
            assert_eq!(mode("run.sh"), 0o755);
            assert_eq!(mode("src/a.cpp") & 0o111, 0);
        }
    }
}
