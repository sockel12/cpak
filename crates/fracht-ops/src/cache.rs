//! Empties the caches of the home directory.

use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};

use crate::fsx::{self, IoError};
use crate::home::Home;

pub struct Cache {
    pub path: PathBuf,
    /// The sizes of its files added up, not the space they take on disk.
    pub bytes: u64,
}

/// Removes the caches that exist and returns them. With `dry_run` they are
/// only measured.
pub fn clean(home: &Home, dry_run: bool) -> Result<Vec<Cache>, IoError> {
    let mut caches = Vec::new();
    for path in home.caches() {
        let Some(metadata) = inspect(&path)? else { continue };
        // A link is taken away as a link: what it points to may lie outside
        // the home directory and hold more than fracht put there.
        let bytes = if metadata.is_symlink() {
            metadata.len()
        } else if metadata.is_dir() {
            size(&path)?
        } else {
            continue;
        };
        if !dry_run {
            if metadata.is_symlink() {
                fs::remove_file(&path).map_err(fsx::error("remove", &path))?;
            } else {
                fsx::remove_dir_all(&path)?;
            }
        }
        caches.push(Cache { path, bytes });
    }
    Ok(caches)
}

/// `None` for what is not there, also if it went away a moment ago: another
/// fracht may be renaming a directory it has just unpacked.
fn inspect(path: &Path) -> Result<Option<Metadata>, IoError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(fsx::error("inspect", path)(error)),
    }
}

fn size(dir: &Path) -> Result<u64, IoError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(fsx::error("list", dir)(error)),
    };
    let mut bytes = 0;
    for entry in entries {
        let path = entry.map_err(fsx::error("list", dir))?.path();
        let Some(metadata) = inspect(&path)? else { continue };
        bytes += if metadata.is_dir() { size(&path)? } else { metadata.len() };
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_caches_are_measured_and_removed() {
        let root = std::env::temp_dir().join(format!("fracht-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let home = Home::at(root.clone());
        fsx::write(&root.join("src/default/fmt-1.0.0/fmt.cpp"), "12345").unwrap();
        fsx::write(&root.join("registry/default/archives/fmt-1.0.0.fracht"), "123").unwrap();
        fsx::write(&root.join("config.toml"), "").unwrap();
        fsx::write(&root.join("unknown/file"), "").unwrap();
        // A file where a cache directory would be is not a cache.
        fsx::write(&root.join("git"), "").unwrap();

        let found = |dry_run| -> Vec<(String, u64)> {
            clean(&home, dry_run)
                .unwrap()
                .iter()
                .map(|cache| {
                    (cache.path.strip_prefix(&root).unwrap().display().to_string(), cache.bytes)
                })
                .collect()
        };
        let expected = [("registry".to_owned(), 3), ("src".to_owned(), 5)];
        assert_eq!(found(true), expected);
        assert!(root.join("src").is_dir(), "a dry run removes nothing");
        assert_eq!(found(false), expected);
        assert!(found(false).is_empty());

        let mut left: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["config.toml", "git", "unknown"]);
        fs::remove_dir_all(&root).unwrap();
    }
}
