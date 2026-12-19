//! Package sources unpacked below the home directory. A source directory is
//! never changed once it exists, so builds of it can be shared.

use std::fs;
use std::path::{Path, PathBuf};

use fracht_core::archive::Entry;

use crate::fingerprint;
use crate::fsx::{self, IoError};
use crate::home::Home;

/// Where the build of an immutable package goes. `configuration` is
/// everything that makes two builds of the same source differ.
pub fn build_dir(home: &Home, package_id: &str, configuration: &[&str]) -> PathBuf {
    let key = fingerprint::command_hash(configuration);
    home.built().join(format!("{package_id}-{}", &key[..16]))
}

/// A short name for a directory derived from a longer identity such as a URL.
pub fn key(identity: &str) -> String {
    fingerprint::command_hash([identity])[..16].to_owned()
}

/// Writes the entries to `destination`. Nothing is left there on failure.
pub fn place(destination: &Path, entries: &[Entry]) -> Result<(), IoError> {
    // Written next to the destination and renamed, so that an interrupted
    // or concurrent run never leaves a half-filled directory behind.
    let mut partial = destination.as_os_str().to_owned();
    partial.push(format!(".partial-{}", std::process::id()));
    let partial = Path::new(&partial);
    fsx::remove_dir_all(partial)?;
    fsx::create_dir_all(partial)?;
    for entry in entries {
        let path = partial.join(&entry.path);
        fsx::write(&path, &entry.contents)?;
        if entry.executable {
            make_executable(&path)?;
        }
    }
    match fs::rename(partial, destination) {
        Ok(()) => Ok(()),
        Err(_) if destination.is_dir() => fsx::remove_dir_all(partial),
        Err(source) => Err(fsx::error("create", destination)(source)),
    }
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
