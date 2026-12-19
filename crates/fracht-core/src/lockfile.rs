//! `Fracht.lock` records the versions a resolution chose, so that the next
//! build, on any machine, uses the same ones.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::brand;
use crate::checksum::Sha256;
use crate::name::PackageName;
use crate::version::Version;

const FORMAT: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lockfile {
    version: u32,
    #[serde(default, rename = "package")]
    pub packages: Vec<LockedPackage>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedPackage {
    pub name: PackageName,
    pub version: Version,
    /// The registry the package came from. Absent for path dependencies.
    pub source: Option<String>,
    pub checksum: Option<Sha256>,
}

#[derive(Debug, thiserror::Error)]
pub enum LockfileError {
    #[error("{0}")]
    Syntax(#[from] toml::de::Error),
    #[error("it has format version {0}, which this version of {tool} does not know; upgrade {tool}", tool = brand::TOOL_NAME)]
    UnknownFormat(u32),
}

impl Lockfile {
    pub fn new(mut packages: Vec<LockedPackage>) -> Self {
        packages.sort_by(|a, b| a.name.cmp(&b.name));
        Self { version: FORMAT, packages }
    }

    pub fn parse(text: &str) -> Result<Self, LockfileError> {
        let lockfile: Self = toml::from_str(text)?;
        if lockfile.version == FORMAT {
            Ok(lockfile)
        } else {
            Err(LockfileError::UnknownFormat(lockfile.version))
        }
    }

    pub fn render(&self) -> String {
        // Serializing strings and numbers cannot fail.
        let body = toml::to_string(self).unwrap_or_default();
        format!(
            "# Written by {}. Commit this file; do not edit it by hand.\n{body}",
            brand::TOOL_NAME
        )
    }

    pub fn versions(&self) -> BTreeMap<PackageName, Version> {
        self.packages
            .iter()
            .map(|package| (package.name.clone(), package.version.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(name: &str, version: &str, source: Option<&str>) -> LockedPackage {
        LockedPackage {
            name: name.parse().unwrap(),
            version: version.parse().unwrap(),
            source: source.map(str::to_owned),
            checksum: None,
        }
    }

    #[test]
    fn rendering_is_sorted_and_parses_back() {
        let lockfile = Lockfile::new(vec![
            package("zlib", "1.3.1", Some("builtin")),
            package("app-lib", "0.1.0", None),
        ]);
        let text = lockfile.render();
        assert_eq!(
            text,
            "# Written by fracht. Commit this file; do not edit it by hand.\nversion = 1\n\n\
             [[package]]\nname = \"app-lib\"\nversion = \"0.1.0\"\n\n\
             [[package]]\nname = \"zlib\"\nversion = \"1.3.1\"\nsource = \"builtin\"\n"
        );
        assert_eq!(Lockfile::parse(&text).unwrap(), lockfile);
    }

    #[test]
    fn newer_format_is_refused_with_advice() {
        let error = Lockfile::parse("version = 2\n").unwrap_err().to_string();
        assert!(error.contains("upgrade fracht"), "{error}");
    }
}
