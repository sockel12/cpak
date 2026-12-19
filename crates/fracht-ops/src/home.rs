use std::path::{Path, PathBuf};

use fracht_core::brand;

const SOURCES_DIR: &str = "src";
const REGISTRY_DIR: &str = "registry";
const GIT_DIR: &str = "git";
/// Held the builds of dependencies until those moved into the projects. An
/// older fracht may have left it behind.
const FORMER_BUILDS_DIR: &str = "built";

/// The per-user directory holding templates, settings and caches.
#[derive(Clone, Debug)]
pub struct Home {
    root: PathBuf,
}

#[derive(Debug, thiserror::Error)]
#[error("cannot find a home directory: neither {} nor HOME is set", brand::HOME_ENV)]
pub struct NoHome;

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

    /// Unpacked package sources.
    pub fn sources(&self) -> PathBuf {
        self.root.join(SOURCES_DIR)
    }

    /// Per registry: copies of index files and downloaded archives.
    pub fn registry_cache(&self, registry: &str) -> PathBuf {
        self.root.join(REGISTRY_DIR).join(registry)
    }

    /// Bare clones of git dependencies.
    pub fn git(&self) -> PathBuf {
        self.root.join(GIT_DIR)
    }

    pub fn settings_file(&self) -> PathBuf {
        self.root.join("config.toml")
    }

    pub fn credentials_file(&self) -> PathBuf {
        self.root.join("credentials.toml")
    }

    /// The directories that hold nothing but what fracht can download or
    /// make again. Whatever else is in the home directory is the user's.
    pub fn caches(&self) -> Vec<PathBuf> {
        [REGISTRY_DIR, SOURCES_DIR, GIT_DIR, FORMER_BUILDS_DIR]
            .map(|dir| self.root.join(dir))
            .to_vec()
    }
}
