//! System dependencies: libraries already on the machine, described by
//! pkg-config files. fracht reads the `.pc` files itself, so no `pkg-config`
//! program is needed and the result does not depend on which one is installed.

use std::fmt;
use std::str::FromStr;

use serde::Deserialize;
use serde::de::value::MapAccessDeserializer;
use serde::de::{self, Deserializer, MapAccess, Visitor};

use crate::version::VersionReq;

mod file;
mod flags;
mod install;
mod pattern;
mod resolve;
mod search;
mod words;

pub use self::file::{Comparison, Constraint, PcFile, PcFileError, Required, lenient_version};
pub use self::flags::{LinkItem, SystemFlags};
pub use self::install::{
    DependencyInstall, ForeignRequirement, Install, InstalledExports, InstalledExportsError,
    ModuleFile, Note, read as read_installed, unexported_requirements,
};
pub use self::pattern::{ModulePattern, ModulePatternError};
pub use self::resolve::{Finder, Found, Machine, Resolved, SystemDependencyError};
pub use self::search::{Defaults, SEARCH_LIBDIR_VARIABLE, SEARCH_PATH_VARIABLE, search_dirs};

/// The name of a pkg-config module: the name of its `.pc` file without `.pc`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct ModuleName(String);

impl ModuleName {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn file_name(&self) -> String {
        format!("{}.pc", self.0)
    }
}

/// Why a string is not the name of a pkg-config module.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ModuleNameError {
    #[error(
        "`{name}` names the file; a pkg-config module is named without `.pc`, \
         so write `{stem}`"
    )]
    NamesFile { name: String, stem: String },
    #[error(
        "`{name}` is not a pkg-config module name: it {problem}\n  \
         a module is named after its .pc file without `.pc`, such as `zlib` for zlib.pc"
    )]
    Malformed { name: String, problem: &'static str },
}

impl FromStr for ModuleName {
    type Err = ModuleNameError;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        check_name(name)?;
        Ok(Self(name.to_owned()))
    }
}

/// What a module name and a pattern for module names have in common, `*` aside.
fn check_name(name: &str) -> Result<(), ModuleNameError> {
    let problem = if name.is_empty() {
        "is empty"
    } else if name.chars().any(char::is_whitespace) {
        "contains whitespace"
    } else if name.starts_with('-') {
        "starts with `-`"
    } else if name.contains(['/', '\\']) {
        "contains a path separator"
    } else if name.contains([',', '<', '>', '=', '!']) {
        "contains `,`, `<`, `>`, `=` or `!`, which pkg-config reads as list or comparison"
    } else if let Some(stem) = name.strip_suffix(".pc") {
        return Err(ModuleNameError::NamesFile { name: name.to_owned(), stem: stem.to_owned() });
    } else {
        return Ok(());
    };
    Err(ModuleNameError::Malformed { name: name.to_owned(), problem })
}

impl TryFrom<String> for ModuleName {
    type Error = ModuleNameError;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        name.parse()
    }
}

impl std::borrow::Borrow<str> for ModuleName {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ModuleName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// An entry of `[system-dependencies]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemDependency {
    pub version: VersionReq,
    /// The module names to try in order, the first found wins; empty for the key alone.
    pub pkg_config: Vec<ModuleName>,
}

impl SystemDependency {
    /// The modules that may provide the dependency named `key`, in the order they are tried.
    pub fn candidates<'a>(&'a self, key: &'a ModuleName) -> Vec<&'a ModuleName> {
        if self.pkg_config.is_empty() { vec![key] } else { self.pkg_config.iter().collect() }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct SystemDependencyTable {
    version: VersionReq,
    pkg_config: Option<Vec<ModuleName>>,
}

impl<'de> Deserialize<'de> for SystemDependency {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Forms;
        impl<'de> Visitor<'de> for Forms {
            type Value = SystemDependency;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "a version requirement such as \">=1.2\", or a table such as \
                     { version = \">=1.80\", pkg-config = [\"boost-filesystem\"] }",
                )
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<SystemDependency, E> {
                let version = text.parse().map_err(E::custom)?;
                Ok(SystemDependency { version, pkg_config: Vec::new() })
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<SystemDependency, A::Error> {
                let table = SystemDependencyTable::deserialize(MapAccessDeserializer::new(map))?;
                let pkg_config = match table.pkg_config {
                    Some(names) if names.is_empty() => {
                        return Err(de::Error::custom(
                            "`pkg-config` lists no module; name at least one, \
                             or leave `pkg-config` out to use the key",
                        ));
                    }
                    names => names.unwrap_or_default(),
                };
                Ok(SystemDependency { version: table.version, pkg_config })
            }
        }
        deserializer.deserialize_any(Forms)
    }
}

/// Files that Conan 1 and Conan 2 generated, built in so that the tests
/// also run where the sources are not, as on the old systems of CI.
#[cfg(test)]
pub(crate) fn fixture(path: &str) -> &'static str {
    const FIXTURES: &[(&str, &str)] = &[
        ("conan1/_fmt.pc", include_str!("../../tests/pkg-config/conan1/_fmt.pc")),
        ("conan1/_libboost.pc", include_str!("../../tests/pkg-config/conan1/_libboost.pc")),
        ("conan1/boost_atomic.pc", include_str!("../../tests/pkg-config/conan1/boost_atomic.pc")),
        (
            "conan1/boost_filesystem.pc",
            include_str!("../../tests/pkg-config/conan1/boost_filesystem.pc"),
        ),
        ("conan1/boost_system.pc", include_str!("../../tests/pkg-config/conan1/boost_system.pc")),
        ("conan1/fmt.pc", include_str!("../../tests/pkg-config/conan1/fmt.pc")),
        ("conan1/zlib.pc", include_str!("../../tests/pkg-config/conan1/zlib.pc")),
        ("conan2/Qt6Core.pc", include_str!("../../tests/pkg-config/conan2/Qt6Core.pc")),
        ("conan2/Qt6Widgets.pc", include_str!("../../tests/pkg-config/conan2/Qt6Widgets.pc")),
        (
            "conan2/boost-filesystem.pc",
            include_str!("../../tests/pkg-config/conan2/boost-filesystem.pc"),
        ),
        ("conan2/fmt-_fmt.pc", include_str!("../../tests/pkg-config/conan2/fmt-_fmt.pc")),
        ("conan2/fmt.pc", include_str!("../../tests/pkg-config/conan2/fmt.pc")),
        ("conan2/zlib.pc", include_str!("../../tests/pkg-config/conan2/zlib.pc")),
    ];
    FIXTURES.iter().find(|(name, _)| *name == path).map(|(_, text)| *text).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_names_are_file_names_without_the_extension() {
        for name in ["zlib", "Qt6Widgets", "gtk+-3.0", "_fmt", "fmt-_fmt", "boost_filesystem"] {
            assert_eq!(name.parse::<ModuleName>().unwrap().as_str(), name);
        }
        assert_eq!("zlib".parse::<ModuleName>().unwrap().file_name(), "zlib.pc");
        for (name, problem) in [
            ("", "is empty"),
            ("a b", "contains whitespace"),
            ("-lz", "starts with `-`"),
            ("lib/z", "contains a path separator"),
            ("z>=1", "reads as list or comparison"),
            ("zlib.pc", "so write `zlib`"),
        ] {
            let error = name.parse::<ModuleName>().unwrap_err().to_string();
            assert!(error.contains(problem), "{name}: {error}");
        }
    }
}
