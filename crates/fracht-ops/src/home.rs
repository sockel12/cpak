use std::path::{Path, PathBuf};

use fracht_core::brand;

/// The per-user directory holding templates, settings and caches.
#[derive(Clone, Debug)]
pub struct Home {
    root: PathBuf,
}

#[derive(Debug, thiserror::Error)]
#[error("cannot find a home directory: neither {} nor HOME is set", brand::HOME_ENV)]
pub struct NoHome;

impl Home {
    pub fn from_env() -> Result<Self, NoHome> {
        let explicit = std::env::var_os(brand::HOME_ENV).map(PathBuf::from);
        let default = || {
            let home = std::env::var_os("HOME").filter(|home| !home.is_empty())?;
            Some(PathBuf::from(home).join(brand::HOME_DIR_NAME))
        };
        explicit
            .filter(|path| !path.as_os_str().is_empty())
            .or_else(default)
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
        self.root.join("src")
    }

    /// Per registry: copies of index files and downloaded archives.
    pub fn registry_cache(&self, registry: &str) -> PathBuf {
        self.root.join("registry").join(registry)
    }

    /// Bare clones of git dependencies.
    pub fn git(&self) -> PathBuf {
        self.root.join("git")
    }

    pub fn settings_file(&self) -> PathBuf {
        self.root.join("config.toml")
    }

    pub fn credentials_file(&self) -> PathBuf {
        self.root.join("credentials.toml")
    }

    /// Builds of packages whose source never changes, shared by all projects.
    pub fn built(&self) -> PathBuf {
        self.root.join("built")
    }
}
