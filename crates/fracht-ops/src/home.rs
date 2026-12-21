use std::io;
use std::path::{Path, PathBuf};

use fracht_core::brand;
use fracht_core::name::RegistryName;

use crate::fsx::{self, IoError};

const SOURCES_DIR: &str = "src";
const REGISTRY_DIR: &str = "registry";
const GIT_DIR: &str = "git";

/// Written into every cache directory fracht creates. `fracht cache clean`
/// removes only directories that have it, or that are empty.
pub const CACHE_MARKER: &str = ".fracht-cache";
pub(crate) const CACHE_MARKER_TEXT: &str = "This directory was created by fracht. It holds only what fracht can \
     download or unpack again, and `fracht cache clean` removes it.\n";

/// The per-user directory holding templates, settings and caches.
#[derive(Clone, Debug)]
pub struct Home {
    root: PathBuf,
}

#[derive(Debug, thiserror::Error)]
#[error("cannot find a home directory: neither {} nor HOME is set", brand::HOME_ENV)]
pub struct NoHome;

/// One of the directories of the home directory that hold only what fracht
/// can download or make again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cache {
    Registry,
    Sources,
    Git,
}

impl Cache {
    pub const ALL: [Cache; 3] = [Cache::Registry, Cache::Sources, Cache::Git];

    fn dir_name(self) -> &'static str {
        match self {
            Cache::Registry => REGISTRY_DIR,
            Cache::Sources => SOURCES_DIR,
            Cache::Git => GIT_DIR,
        }
    }
}

impl Home {
    /// A relative path is taken from the current directory, which `-C` has
    /// already changed: the compiler and other tools run elsewhere.
    pub fn from_env() -> Result<Self, NoHome> {
        let explicit = std::env::var_os(brand::HOME_ENV).map(PathBuf::from);
        let default = || {
            let home = std::env::var_os("HOME").filter(|home| !home.is_empty())?;
            Some(PathBuf::from(home).join(brand::HOME_DIR_NAME))
        };
        explicit
            .filter(|path| !path.as_os_str().is_empty())
            .or_else(default)
            .map(|path| std::path::absolute(&path).unwrap_or(path))
            .map(Self::at)
            .ok_or(NoHome)
    }

    pub fn at(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn templates(&self) -> PathBuf {
        self.root.join("templates")
    }

    pub fn settings_file(&self) -> PathBuf {
        self.root.join("config.toml")
    }

    pub fn credentials_file(&self) -> PathBuf {
        self.root.join("credentials.toml")
    }

    pub fn cache_dir(&self, cache: Cache) -> PathBuf {
        self.root.join(cache.dir_name())
    }

    /// The directory of a cache, created and marked as fracht's if it does
    /// not exist or is empty. One that holds something but no marker stays
    /// unmarked, and is used all the same.
    pub fn open_cache(&self, cache: Cache) -> Result<PathBuf, IoError> {
        let dir = self.cache_dir(cache);
        let marker = dir.join(CACHE_MARKER);
        if marker.is_file() {
            return Ok(dir);
        }
        match std::fs::symlink_metadata(&dir) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fsx::create_dir_all(&dir)?;
                fsx::write(&marker, CACHE_MARKER_TEXT)?;
            }
            Err(error) => return Err(fsx::error("inspect", &dir)(error)),
            Ok(_) => {
                if is_empty_dir(&dir)? {
                    fsx::write(&marker, CACHE_MARKER_TEXT)?;
                }
            }
        }
        Ok(dir)
    }

    /// Unpacked package sources.
    pub fn sources(&self) -> Result<PathBuf, IoError> {
        self.open_cache(Cache::Sources)
    }

    /// Per registry: copies of index files and downloaded archives.
    pub fn registry_cache(&self, registry: &RegistryName) -> Result<PathBuf, IoError> {
        Ok(self.open_cache(Cache::Registry)?.join(registry.as_str()))
    }

    /// Bare clones of git dependencies.
    pub fn git(&self) -> Result<PathBuf, IoError> {
        self.open_cache(Cache::Git)
    }
}

/// An empty directory holds nothing to lose, so fracht takes it as its own:
/// an interrupted first use leaves one behind between creating the directory
/// and marking it.
pub(crate) fn is_empty_dir(dir: &Path) -> Result<bool, IoError> {
    match std::fs::read_dir(dir) {
        Ok(mut entries) => Ok(entries.next().is_none()),
        Err(error)
            if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) =>
        {
            Ok(false)
        }
        Err(error) => Err(fsx::error("list", dir)(error)),
    }
}
