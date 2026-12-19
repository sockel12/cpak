//! Empties the caches of the home directory.

use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};

use fracht_core::brand;

use crate::fsx::{self, IoError};
use crate::home::{CACHE_MARKER, Cache, Home};
use crate::legacy;

#[derive(Debug, thiserror::Error)]
pub enum CleanError {
    #[error(
        "refusing to clean {}: {what}, not fracht's\n  \
         {} should name a directory of its own such as ~/{}; check what it is set to",
        path.display(),
        brand::HOME_ENV,
        brand::HOME_DIR_NAME
    )]
    NotFrachts { path: PathBuf, what: String },
    #[error(transparent)]
    Io(#[from] IoError),
}

pub struct Removed {
    pub path: PathBuf,
    /// The sizes of its files added up, not the space they take on disk.
    pub bytes: u64,
}

pub struct Cleaned {
    pub removed: Vec<Removed>,
    /// Cache directories that fracht cannot tell are its own, left in place.
    pub kept: Vec<PathBuf>,
}

/// Removes the caches that exist and that fracht created. With `dry_run`
/// they are only measured.
pub fn clean(home: &Home, dry_run: bool) -> Result<Cleaned, CleanError> {
    let user_home = std::env::var_os("HOME").map(PathBuf::from);
    if let Some(what) = foreign(home.root(), user_home.as_deref()) {
        return Err(CleanError::NotFrachts { path: home.root().to_owned(), what });
    }
    let mut cleaned = Cleaned { removed: Vec::new(), kept: Vec::new() };
    for cache in Cache::ALL {
        let path = home.cache_dir(cache);
        let Some(metadata) = inspect(&path)? else { continue };
        // A link is taken away as a link: what it points to may lie outside
        // the home directory and hold more than fracht put there.
        let bytes = if metadata.is_symlink() {
            metadata.len()
        } else if !metadata.is_dir() {
            continue;
        } else if path.join(CACHE_MARKER).is_file() || legacy::recognizes(cache, &path)? {
            size(&path)?
        } else {
            cleaned.kept.push(path);
            continue;
        };
        if !dry_run {
            if metadata.is_symlink() {
                fs::remove_file(&path).map_err(fsx::error("remove", &path))?;
            } else {
                fsx::remove_dir_all(&path)?;
            }
        }
        cleaned.removed.push(Removed { path, bytes });
    }
    Ok(cleaned)
}

/// Says what the directory is if it cannot be fracht's own: there, `src` or
/// `git` are most likely the user's.
fn foreign(root: &Path, user_home: Option<&Path>) -> Option<String> {
    let resolved = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
    let root = resolved(root);
    let package = root.ancestors().find(|dir| dir.join(brand::MANIFEST_FILE).is_file());
    if root.parent().is_none() {
        Some("it is the root of the file system".to_owned())
    } else if user_home.is_some_and(|user_home| resolved(user_home) == root) {
        Some("it is your home directory".to_owned())
    } else if package == Some(root.as_path()) {
        Some(format!("it holds {}", brand::MANIFEST_FILE))
    } else if let Some(package) = package {
        Some(format!("it lies inside the package {}", package.display()))
    } else if root.join(".git").exists() {
        Some("it holds .git".to_owned())
    } else {
        None
    }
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

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("fracht-cache-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        root
    }

    fn names(root: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn only_the_caches_are_measured_and_removed() {
        let root = scratch("only");
        let home = Home::at(root.clone());
        let sources = home.sources().unwrap();
        fsx::write(&sources.join("default/fmt-1.0.0/fmt.cpp"), "12345").unwrap();
        let registry = home.registry_cache("default").unwrap();
        fsx::write(&registry.join("archives/fmt-1.0.0.fracht"), "123").unwrap();
        fsx::write(&root.join("config.toml"), "").unwrap();
        fsx::write(&root.join("unknown/file"), "").unwrap();
        // A file where a cache directory would be is not a cache.
        fsx::write(&root.join("git"), "").unwrap();

        let found = |dry_run| -> (Vec<(String, u64)>, usize) {
            let cleaned = clean(&home, dry_run).unwrap();
            let removed = cleaned
                .removed
                .iter()
                .map(|cache| {
                    (cache.path.strip_prefix(&root).unwrap().display().to_string(), cache.bytes)
                })
                .collect();
            (removed, cleaned.kept.len())
        };
        let marker = crate::home::CACHE_MARKER_TEXT.len() as u64;
        let expected = vec![("registry".to_owned(), 3 + marker), ("src".to_owned(), 5 + marker)];
        assert_eq!(found(true), (expected.clone(), 0));
        assert!(root.join("src").is_dir(), "a dry run removes nothing");
        assert_eq!(found(false), (expected, 0));
        assert!(found(false).0.is_empty());
        assert_eq!(names(&root), ["config.toml", "git", "unknown"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn unmarked_directories_are_removed_only_if_fracht_0_1_made_them() {
        let root = scratch("unmarked");
        let home = Home::at(root.clone());
        let manifest = "[package]\nname = \"fmt\"\nversion = \"1.0.0\"\n";
        fsx::write(&root.join("src/default/fmt-1.0.0/Fracht.toml"), manifest).unwrap();
        fsx::write(&root.join("git/notes.txt"), "mine").unwrap();
        let cleaned = clean(&home, false).unwrap();
        let removed: Vec<&Path> =
            cleaned.removed.iter().map(|cache| cache.path.as_path()).collect();
        assert_eq!(removed, [root.join("src")]);
        assert_eq!(cleaned.kept, [root.join("git")]);
        assert_eq!(names(&root), ["git"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_recognized_cache_is_marked_when_it_is_used() {
        let root = scratch("marked");
        let home = Home::at(root.clone());
        fsx::write(&root.join(format!("src/url/{}/Fracht.toml", "ab".repeat(32))), "").unwrap();
        fsx::write(&root.join("git/notes.txt"), "mine").unwrap();
        home.sources().unwrap();
        home.git().unwrap();
        assert!(root.join("src").join(CACHE_MARKER).is_file());
        assert!(!root.join("git").join(CACHE_MARKER).exists());
        home.registry_cache("default").unwrap();
        assert!(root.join("registry").join(CACHE_MARKER).is_file());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn file_system_root_the_users_home_directory_and_projects_are_not_frachts() {
        let user_home = std::env::temp_dir();
        let user_home = user_home.as_path();
        let what = |root: &Path, user_home| foreign(root, user_home);
        assert_eq!(
            what(Path::new("/"), Some(user_home)).as_deref(),
            Some("it is the root of the file system")
        );
        assert_eq!(what(user_home, Some(user_home)).as_deref(), Some("it is your home directory"));
        assert_eq!(
            what(&user_home.join("."), Some(user_home)).as_deref(),
            Some("it is your home directory")
        );
        assert_eq!(what(&user_home.join(".fracht"), Some(user_home)), None);
        assert_eq!(what(user_home, None), None);

        let project = scratch("project");
        fsx::write(&project.join("Fracht.toml"), "").unwrap();
        fsx::write(&project.join("tools/.git/HEAD"), "").unwrap();
        assert_eq!(what(&project, None).as_deref(), Some("it holds Fracht.toml"));
        let inside = what(&project.join("tools/cache"), None).unwrap();
        assert!(inside.starts_with("it lies inside the package /"), "{inside}");
        fs::remove_file(project.join("Fracht.toml")).unwrap();
        assert_eq!(what(&project.join("tools"), None).as_deref(), Some("it holds .git"));
        fs::remove_dir_all(&project).unwrap();
    }
}
