use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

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

    /// The name as a C++ identifier, for namespaces and the like.
    pub fn identifier(&self) -> String {
        self.0.replace('-', "_")
    }
}

impl FromStr for PackageName {
    type Err = InvalidName;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        let reason = if name.is_empty() {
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
        };
        match reason {
            Some(reason) => Err(InvalidName { name: name.to_owned(), reason }),
            None => Ok(Self(name.to_owned())),
        }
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn identifier_is_valid_in_cxx() {
        let name: PackageName = "yaml-cpp".parse().unwrap();
        assert_eq!(name.identifier(), "yaml_cpp");
    }
}
