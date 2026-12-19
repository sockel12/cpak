//! Package sources unpacked below the home directory. A source directory is
//! never changed once it exists.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use fracht_core::archive::Entry;

use crate::fingerprint;
use crate::fsx::{self, IoError};

const PARTIAL: &str = ".partial-";

/// A short name for a directory derived from a longer identity such as a URL.
pub fn key(identity: &str) -> String {
    fingerprint::command_hash([identity])[..16].to_owned()
}

/// Held while one process creates something in a directory that other
/// fracht processes share; released when dropped.
pub struct Lock {
    _file: File,
}

/// Waits until no other process holds the lock of `path`, a file that is
/// created if needed and left in place.
pub fn lock(path: &Path) -> Result<Lock, IoError> {
    if let Some(parent) = path.parent() {
        fsx::create_dir_all(parent)?;
    }
    let file = File::create(path).map_err(fsx::error("create", path))?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => file.lock().map_err(fsx::error("lock", path))?,
        Err(TryLockError::Error(source)) => return Err(fsx::error("lock", path)(source)),
    }
    Ok(Lock { _file: file })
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
    // One process at a time writes next to the destination and renames, so
    // that an interrupted run never leaves a half-filled directory behind.
    let _lock = lock(&lock_file(destination))?;
    if destination.is_dir() {
        return Ok(());
    }
    remove_partials(destination)?;
    let partial = partial(destination);
    let written = write_entries(&partial, entries).and_then(|()| {
        match fs::rename(&partial, destination) {
            // An older fracht, which takes no lock, may have been quicker.
            Err(_) if destination.is_dir() => fsx::remove_dir_all(&partial),
            renamed => renamed.map_err(fsx::error("create", destination)),
        }
    });
    if written.is_err() {
        // The first error is the one worth reporting.
        let _ = fsx::remove_dir_all(&partial);
    }
    written
}

fn write_entries(dir: &Path, entries: &[Entry]) -> Result<(), IoError> {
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

    fn entry(path: &str, executable: bool) -> Entry {
        Entry { path: path.to_owned(), contents: b"x".to_vec(), executable }
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn failed_and_interrupted_unpacks_leave_nothing_behind() {
        let root = std::env::temp_dir().join(format!("fracht-store-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let destination = root.join("pkg-1.0.0");
        fsx::write(&root.join("pkg-1.0.0.partial-1/half.h"), "").unwrap();
        fsx::write(&root.join("pkg-1.0.0-other.partial-1/half.h"), "").unwrap();

        let conflicting = [entry("include/u", false), entry("include/u/u.hpp", false)];
        assert!(place(&destination, &conflicting).is_err());
        assert_eq!(names(&root), ["pkg-1.0.0-other.partial-1", "pkg-1.0.0.lock"]);

        place(&destination, &[entry("run.sh", true), entry("src/a.cpp", false)]).unwrap();
        assert_eq!(names(&root), ["pkg-1.0.0", "pkg-1.0.0-other.partial-1", "pkg-1.0.0.lock"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &str| {
                fs::metadata(destination.join(path)).unwrap().permissions().mode() & 0o777
            };
            assert_eq!(mode("run.sh"), 0o755);
            assert_eq!(mode("src/a.cpp") & 0o111, 0);
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
