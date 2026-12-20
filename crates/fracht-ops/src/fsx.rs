//! File operations whose errors name the path, which `std::io::Error` does not.

use std::fs::{self, File, TryLockError};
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

/// Succeeds if the file is already gone. A symlink is removed, not what it points to.
pub fn remove_file(path: &Path) -> Result<(), IoError> {
    match fs::remove_file(path) {
        Err(source) if source.kind() != io::ErrorKind::NotFound => {
            Err(error("remove", path)(source))
        }
        _ => Ok(()),
    }
}

/// Held while one process uses something that other fracht processes share;
/// released when dropped.
#[derive(Debug)]
pub struct FileLock {
    _file: File,
}

/// Waits until no other process holds the lock of `path`, a file that is
/// created with its parent directories if needed and left in place.
/// `on_wait` runs before waiting, if there is anything to wait for.
pub fn lock(path: &Path, on_wait: impl FnOnce()) -> Result<FileLock, IoError> {
    if let Some(parent) = path.parent() {
        create_dir_all(parent)?;
    }
    let file = File::create(path).map_err(error("create", path))?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            on_wait();
            file.lock().map_err(error("lock", path))?;
        }
        Err(TryLockError::Error(source)) => return Err(error("lock", path)(source)),
    }
    Ok(FileLock { _file: file })
}

/// Copies a directory with everything in it, hidden files included.
pub fn copy_dir(from: &Path, to: &Path) -> Result<(), IoError> {
    copy_below(from, to, &mut Vec::new())
}

fn copy_below(from: &Path, to: &Path, inside: &mut Vec<PathBuf>) -> Result<(), IoError> {
    create_dir_all(to)?;
    let entries = fs::read_dir(from).map_err(error("list", from))?;
    inside.push(fs::canonicalize(from).map_err(error("inspect", from))?);
    for entry in entries {
        let entry = entry.map_err(error("list", from))?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if source.is_dir() {
            if leads_back(&source, inside) {
                return Err(error("copy", &source)(io::Error::from_raw_os_error(ELOOP)));
            }
            copy_below(&source, &target, inside)?;
        } else {
            fs::copy(&source, &target).map_err(error("copy", &source))?;
        }
    }
    inside.pop();
    Ok(())
}

/// Whether `dir` is one of the directories `inside` names, which are canonical.
pub(crate) fn leads_back(dir: &Path, inside: &[PathBuf]) -> bool {
    fs::canonicalize(dir).is_ok_and(|canonical| inside.contains(&canonical))
}

/// All files below `dir`, relative to it with `/` separators, sorted.
/// Hidden entries are skipped. A missing directory has no files.
pub fn files_below(dir: &Path) -> Result<Vec<String>, IoError> {
    files_below_except(dir, &[])
}

/// [`files_below`] without the entries directly below `dir` that `skipped` names.
/// A symbolic link that leads nowhere is skipped, and so is one that leads
/// to a directory the walk is already inside.
pub fn files_below_except(dir: &Path, skipped: &[&str]) -> Result<Vec<String>, IoError> {
    let mut files = Vec::new();
    if dir.is_dir() {
        let canonical = fs::canonicalize(dir).map_err(error("inspect", dir))?;
        let mut walk = Walk { skipped, inside: vec![canonical], files: &mut files };
        walk.collect(dir, "")?;
    }
    files.sort();
    Ok(files)
}

struct Walk<'a> {
    skipped: &'a [&'a str],
    /// The canonical paths of the directories being walked, outermost first.
    inside: Vec<PathBuf>,
    files: &'a mut Vec<String>,
}

impl Walk<'_> {
    fn collect(&mut self, dir: &Path, prefix: &str) -> Result<(), IoError> {
        for entry in fs::read_dir(dir).map_err(error("list", dir))? {
            let entry = entry.map_err(error("list", dir))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || (prefix.is_empty() && self.skipped.contains(&name.as_str()))
            {
                continue;
            }
            let path = entry.path();
            let relative = format!("{prefix}{name}");
            // `metadata` follows symlinks, so a linked file counts as a file.
            let metadata = match fs::metadata(&path) {
                Ok(metadata) => metadata,
                Err(source) if is_unresolvable_link(&entry, &source) => continue,
                Err(source) => return Err(error("inspect", &path)(source)),
            };
            if metadata.is_file() {
                self.files.push(relative);
            } else if metadata.is_dir() {
                let is_link = entry.file_type().is_ok_and(|kind| kind.is_symlink());
                let canonical = match (is_link, self.inside.last()) {
                    (false, Some(parent)) => parent.join(&name),
                    _ => fs::canonicalize(&path).map_err(error("inspect", &path))?,
                };
                if self.inside.contains(&canonical) {
                    continue;
                }
                self.inside.push(canonical);
                self.collect(&path, &format!("{relative}/"))?;
                self.inside.pop();
            }
        }
        Ok(())
    }
}

/// A link to nothing, or one of a cycle of links that never reaches a file.
fn is_unresolvable_link(entry: &fs::DirEntry, error: &io::Error) -> bool {
    let is_link = entry.file_type().is_ok_and(|kind| kind.is_symlink());
    is_link && (error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(ELOOP))
}

/// "Too many levels of symbolic links", which `io::ErrorKind` names only on nightly.
#[cfg(target_os = "linux")]
pub(crate) const ELOOP: i32 = 40;
#[cfg(not(target_os = "linux"))]
pub(crate) const ELOOP: i32 = 62;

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

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;
    use crate::testdir::TestDir;

    #[test]
    fn walk_skips_links_to_nothing_and_does_not_go_round_in_circles() {
        let root = TestDir::new("fsx");
        write(&root.join("src/a.cpp"), "").unwrap();
        write(&root.join("build/dev/obj.o"), "").unwrap();
        symlink("build/compile_commands.json", root.join("compile_commands.json")).unwrap();
        symlink("itself", root.join("src/itself")).unwrap();
        symlink("../src", root.join("src/loop")).unwrap();
        symlink("a.cpp", root.join("src/b.cpp")).unwrap();

        assert_eq!(files_below(&root).unwrap(), ["build/dev/obj.o", "src/a.cpp", "src/b.cpp"]);
        assert_eq!(files_below_except(&root, &["build"]).unwrap(), ["src/a.cpp", "src/b.cpp"]);
        assert_eq!(files_below_except(&root.join("src"), &["build"]).unwrap(), ["a.cpp", "b.cpp"]);
    }

    #[test]
    fn a_copy_stops_at_a_link_back_into_the_directory_it_copies() {
        let root = TestDir::new("fsx-copy-cycle");
        let from = root.join("from");
        write(&from.join("src/a.cpp"), "").unwrap();
        symlink("..", from.join("src/up")).unwrap();

        let error = copy_dir(&from, &root.join("to")).unwrap_err().to_string();

        let link = from.join("src/up");
        assert!(error.starts_with(&format!("cannot copy {}: ", link.display())), "{error}");
        assert!(!root.join("to/src/up/src").exists());
    }

    #[test]
    fn a_held_lock_makes_the_next_taker_wait_and_say_so() {
        let root = TestDir::new("fsx-lock");
        let path = root.join("below/the.lock");
        let held = lock(&path, || panic!("nobody holds the lock yet")).unwrap();
        let (waiting, waited) = std::sync::mpsc::channel();
        let taker = {
            let path = path.clone();
            std::thread::spawn(move || lock(&path, || waiting.send(()).unwrap()).map(drop))
        };
        waited.recv().unwrap();
        drop(held);
        taker.join().unwrap().unwrap();
    }
}
