use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::version::Version;

const MAX_LENGTH: usize = 64;

/// A package name: lowercase ASCII letters, digits, `-` and `_`, starting with a letter.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PackageName(String);

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid package name `{name}`: {reason}")]
pub struct InvalidName {
    name: String,
    reason: &'static str,
}

impl InvalidName {
    pub fn reason(&self) -> &'static str {
        self.reason
    }
}

impl PackageName {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Stands for a whole workspace where the resolver needs one root. No
    /// package can have it: it does not parse.
    pub fn workspace_root() -> Self {
        Self("the workspace".to_owned())
    }

    /// The name as a C++ identifier, for namespaces and the like.
    pub fn identifier(&self) -> String {
        self.0.replace('-', "_")
    }
}

impl FromStr for PackageName {
    type Err = InvalidName;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        match problem(name) {
            Some(reason) => Err(InvalidName { name: name.to_owned(), reason }),
            None => Ok(Self(name.to_owned())),
        }
    }
}

/// Why `name` is no package or registry name, if it is none.
fn problem(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        Some("it is empty")
    } else if name.len() > MAX_LENGTH {
        Some("it is longer than 64 characters")
    } else if !name.starts_with(|first: char| first.is_ascii_lowercase()) {
        Some("it must start with a lowercase letter from `a` to `z`")
    } else if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_".contains(c))
    {
        Some("only lowercase ASCII letters, digits, `-` and `_` are allowed")
    } else {
        None
    }
}

impl TryFrom<String> for PackageName {
    type Error = InvalidName;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        name.parse()
    }
}

impl From<PackageName> for String {
    fn from(name: PackageName) -> Self {
        name.0
    }
}

impl fmt::Display for PackageName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The name of a registry, as `[registries.NAME]` and `registry = "NAME"`
/// spell it, with the rules of package names: it names directories in the home.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RegistryName(String);

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid registry name `{name}`: {reason}")]
pub struct InvalidRegistryName {
    name: String,
    reason: &'static str,
}

impl RegistryName {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The registry of a dependency that names none.
    pub fn default_registry() -> Self {
        Self(crate::settings::DEFAULT_REGISTRY.to_owned())
    }
}

impl FromStr for RegistryName {
    type Err = InvalidRegistryName;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        match problem(name) {
            Some(reason) => Err(InvalidRegistryName { name: name.to_owned(), reason }),
            None => Ok(Self(name.to_owned())),
        }
    }
}

impl TryFrom<String> for RegistryName {
    type Error = InvalidRegistryName;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        name.parse()
    }
}

impl From<RegistryName> for String {
    fn from(name: RegistryName) -> Self {
        name.0
    }
}

impl std::borrow::Borrow<str> for RegistryName {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl PartialEq<&str> for RegistryName {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl fmt::Display for RegistryName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One version of a package as file and directory names spell it: `fmt-10.2.1`.
pub fn package_id(name: &PackageName, version: &Version) -> String {
    format!("{name}-{version}")
}

/// A library that is linked as `-l<name>`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct SystemLib(String);

impl SystemLib {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An entry of `exports.system-libs` that is not a library name.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "the entry {name:?} of `exports.system-libs` {problem}; \
     it takes library names such as \"m\", which become -l<name>\n  {instead}"
)]
pub struct SystemLibError {
    name: String,
    problem: &'static str,
    instead: String,
}

impl TryFrom<String> for SystemLib {
    type Error = SystemLibError;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        let problem = if name.is_empty() {
            "is empty"
        } else if name.chars().any(char::is_whitespace) {
            "contains whitespace"
        } else if name.starts_with('-') {
            "starts with `-`"
        } else if name.contains(['/', '\\']) {
            "contains a path separator"
        } else {
            return Ok(Self(name));
        };
        let instead = match name.strip_prefix("-l").map(|lib| Self::try_from(lib.to_owned())) {
            Some(Ok(lib)) => format!("write {:?} for -l{}", lib.0, lib.0),
            _ => "put other linker arguments into `exports.link-flags`, one argument per entry, \
                  such as link-flags = [\"-framework\", \"Cocoa\"]"
                .to_owned(),
        };
        Err(SystemLibError { name, problem, instead })
    }
}

/// A library that a CMake build installs, as `[exports] libs` names it:
/// `greet` for `libgreet.a` in the install prefix.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct LibName(String);

impl LibName {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl PartialEq<&str> for LibName {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

/// An entry of `exports.libs` that is not a library name.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "the entry {name:?} of `exports.libs` {problem}; it takes the names of the libraries \
     that the CMake build installs, such as \"greet\" for libgreet.a"
)]
pub struct LibNameError {
    name: String,
    problem: &'static str,
}

impl TryFrom<String> for LibName {
    type Error = LibNameError;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        let problem = if name.is_empty() {
            "is empty"
        } else if name.chars().any(char::is_whitespace) {
            "contains whitespace"
        } else if name.starts_with('-') {
            "starts with `-`"
        } else if name.contains(['/', '\\']) {
            "contains a path separator"
        } else if name.contains("..") {
            "contains `..`"
        } else {
            return Ok(Self(name));
        };
        Err(LibNameError { name, problem })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::testing::parse_with;

    #[test]
    fn package_id_joins_name_and_version_with_a_dash() {
        let version = "1.0.0-rc.1+build.5".parse().unwrap();
        assert_eq!(
            package_id(&"yaml-cpp".parse().unwrap(), &version),
            "yaml-cpp-1.0.0-rc.1+build.5"
        );
    }

    #[test]
    fn accepts_common_library_names() {
        for name in ["fmt", "yaml-cpp", "nlohmann_json", "sdl2"] {
            assert!(name.parse::<PackageName>().is_ok(), "{name}");
        }
    }

    #[test]
    fn rejects_names_that_break_paths_or_urls() {
        for name in ["", "Fmt", "2fast", "a/b", "a b", "-x", &"a".repeat(65)] {
            assert!(name.parse::<PackageName>().is_err(), "{name}");
        }
    }

    #[test]
    fn registry_names_follow_the_rules_of_package_names() {
        for name in ["default", "company", "my-corp", "corp_2"] {
            assert_eq!(name.parse::<RegistryName>().unwrap().as_str(), name);
        }
        for name in ["", "Company", "../x", "a/b", "a.b", "-x", &"a".repeat(65)] {
            assert!(name.parse::<RegistryName>().is_err(), "{name}");
        }
        assert_eq!(
            "../x".parse::<RegistryName>().unwrap_err().to_string(),
            "invalid registry name `../x`: it must start with a lowercase letter from `a` to `z`"
        );
        assert_eq!(RegistryName::default_registry().as_str(), "default");
    }

    #[test]
    fn identifier_is_valid_in_cxx() {
        let name: PackageName = "yaml-cpp".parse().unwrap();
        assert_eq!(name.identifier(), "yaml_cpp");
    }

    #[test]
    fn libs_are_library_names_and_neither_paths_nor_options() {
        for (entry, problem) in [
            ("", "is empty"),
            ("-Wl,--wrap=x", "starts with `-`"),
            ("../../lib/evil", "contains a path separator"),
            ("a\\b", "contains a path separator"),
            ("a..b", "contains `..`"),
            ("lib greet", "contains whitespace"),
        ] {
            for table in ["[exports]", "[target.'cfg(unix)'.exports]"] {
                let toml = format!("{table}\nlibs = [\"greet\", {entry:?}]\n");
                let error = parse_with(&toml).unwrap_err().to_string();
                let expected = format!("the entry {entry:?} of `exports.libs` {problem}");
                assert!(error.contains(&expected), "{error}");
                assert!(error.contains("line 6"), "{error}");
            }
        }
        let manifest = parse_with(
            "[build]\nsystem = \"cmake\"\n[exports]\nlibs = [\"greet\", \"stdc++fs\"]\n",
        )
        .unwrap();
        let libs: Vec<&str> = manifest.exports.libs.iter().map(LibName::as_str).collect();
        assert_eq!(libs, ["greet", "stdc++fs"]);
    }

    #[test]
    fn system_lib_that_is_not_a_library_name_points_to_link_flags() {
        for (entry, problem) in [
            ("framework Cocoa", "contains whitespace"),
            ("", "is empty"),
            ("-pthread", "starts with `-`"),
            ("/usr/lib/libz.a", "contains a path separator"),
            ("a\\b", "contains a path separator"),
        ] {
            let toml = format!("[exports]\nsystem-libs = [\"m\", {entry:?}]\n");
            let error = parse_with(&toml).unwrap_err().to_string();
            let expected = format!("the entry {entry:?} of `exports.system-libs` {problem}");
            assert!(error.contains(&expected), "{error}");
            assert!(error.contains("line 6"), "{error}");
            assert!(error.contains("`exports.link-flags`"), "{error}");
        }
        let error = parse_with("[exports]\nsystem-libs = [\"-lz\"]\n").unwrap_err().to_string();
        assert!(error.contains("write \"z\" for -lz"), "{error}");
    }
}
