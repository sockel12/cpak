//! Packages shipped inside the executable, so that a new project's tests
//! build without a network. One googletest release per C++ standard it is
//! the newest for; the resolver picks by the project's standard.

use std::path::PathBuf;

use fracht_core::archive::{self, ArchiveError};
use fracht_core::checksum::Sha256;
use fracht_core::cxx_std::CxxStd;

use crate::fsx::IoError;
use crate::home::Home;
use crate::store;

/// Below the sources of the home directory.
const SOURCES_DIR: &str = "builtin";

pub struct Builtin {
    pub name: &'static str,
    pub version: &'static str,
    pub cxx_std: CxxStd,
    archive: &'static [u8],
}

macro_rules! googletest {
    ($version:literal, $cxx_std:expr) => {
        Builtin {
            name: "googletest",
            version: $version,
            cxx_std: $cxx_std,
            archive: include_bytes!(concat!("../builtin/googletest-", $version, ".fracht")),
        }
    };
}

/// Entries are only ever added: a lockfile may name any version listed here.
pub static PACKAGES: [Builtin; 4] = [
    googletest!("1.8.1", CxxStd::Cxx98),
    googletest!("1.12.1", CxxStd::Cxx11),
    googletest!("1.16.0", CxxStd::Cxx14),
    googletest!("1.18.0", CxxStd::Cxx17),
];

impl Builtin {
    pub fn id(&self) -> String {
        format!("{}-{}", self.name, self.version)
    }

    /// Makes the source available on disk and returns its directory.
    pub fn unpack(&self, home: &Home) -> Result<PathBuf, BuiltinError> {
        // A later release may ship a corrected archive under the same version.
        let digest = Sha256::of(self.archive);
        let dir = format!("{}-{}", self.id(), &digest.as_str()[..12]);
        let destination = home.sources()?.join(SOURCES_DIR).join(dir);
        if !destination.is_dir() {
            store::place(&destination, &archive::unpack(self.archive)?)?;
        }
        Ok(destination)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum BuiltinError {
    #[error(transparent)]
    Archive(#[from] ArchiveError),
    #[error(transparent)]
    Io(#[from] IoError),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_matches_the_manifests_inside_the_archives() {
        for package in &PACKAGES {
            let manifest = archive::manifest(&archive::unpack(package.archive).unwrap()).unwrap();
            assert_eq!(manifest.package.name.as_str(), package.name);
            assert_eq!(manifest.package.version.to_string(), package.version);
            assert_eq!(manifest.package.cxx_std, Some(package.cxx_std.into()));
            assert!(
                manifest.dependencies.is_empty(),
                "a built-in package cannot have dependencies"
            );
        }
    }
}
