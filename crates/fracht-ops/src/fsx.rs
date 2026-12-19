//! File operations whose errors name the path, which `std::io::Error` does not.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
#[error("cannot {action} {}: {source}", path.display())]
pub struct IoError {
    action: &'static str,
    path: PathBuf,
    source: io::Error,
}

pub(crate) fn error(action: &'static str, path: &Path) -> impl FnOnce(io::Error) -> IoError {
    move |source| IoError { action, path: path.to_owned(), source }
}

pub fn read(path: &Path) -> Result<Vec<u8>, IoError> {
    fs::read(path).map_err(error("read", path))
}

pub fn read_to_string(path: &Path) -> Result<String, IoError> {
    fs::read_to_string(path).map_err(error("read", path))
}

/// Creates missing parent directories.
pub fn write(path: &Path, contents: impl AsRef<[u8]>) -> Result<(), IoError> {
    if let Some(parent) = path.parent() {
        create_dir_all(parent)?;
    }
    fs::write(path, contents).map_err(error("write", path))
}

pub fn create_dir_all(path: &Path) -> Result<(), IoError> {
    fs::create_dir_all(path).map_err(error("create", path))
}

/// Succeeds if the directory is already gone.
pub fn remove_dir_all(path: &Path) -> Result<(), IoError> {
    match fs::remove_dir_all(path) {
        Err(source) if source.kind() != io::ErrorKind::NotFound => {
            Err(error("remove", path)(source))
        }
        _ => Ok(()),
    }
}

/// Copies a directory with everything in it, hidden files included.
pub fn copy_dir(from: &Path, to: &Path) -> Result<(), IoError> {
    create_dir_all(to)?;
    for entry in fs::read_dir(from).map_err(error("list", from))? {
        let entry = entry.map_err(error("list", from))?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if source.is_dir() {
            copy_dir(&source, &target)?;
        } else {
            fs::copy(&source, &target).map_err(error("copy", &source))?;
        }
    }
    Ok(())
}

/// All files below `dir`, relative to it with `/` separators, sorted.
/// Hidden entries are skipped. A missing directory has no files.
pub fn files_below(dir: &Path) -> Result<Vec<String>, IoError> {
    let mut files = Vec::new();
    if dir.is_dir() {
        collect(dir, "", &mut files)?;
    }
    files.sort();
    Ok(files)
}

fn collect(dir: &Path, prefix: &str, files: &mut Vec<String>) -> Result<(), IoError> {
    for entry in fs::read_dir(dir).map_err(error("list", dir))? {
        let entry = entry.map_err(error("list", dir))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let relative = format!("{prefix}{name}");
        // `metadata` follows symlinks, so a linked file counts as a file.
        let metadata = fs::metadata(&path).map_err(error("inspect", &path))?;
        if metadata.is_file() {
            files.push(relative);
        } else if metadata.is_dir() {
            collect(&path, &format!("{relative}/"), files)?;
        }
    }
    Ok(())
}

/// Whether anyone may run the file. Always false where files have no such bit.
pub fn is_executable(path: &Path) -> Result<bool, IoError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata = fs::metadata(path).map_err(error("inspect", path))?;
        Ok(metadata.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(false)
    }
}
