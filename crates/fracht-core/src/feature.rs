//! The `[features]` table of a manifest and the features a build switches on.

use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize};

use crate::brand;
use crate::name::PackageName;

const MAX_LENGTH: usize = 64;
pub const DEFAULT: &str = "default";

/// A feature name: lowercase ASCII letters, digits, `-` and `_`, starting
/// with a letter or a digit.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct FeatureName(String);

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid feature name `{name}`: {reason}")]
pub struct InvalidFeatureName {
    name: String,
    reason: &'static str,
}

impl FeatureName {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for FeatureName {
    type Err = InvalidFeatureName;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_".contains(c);
        let reason = if name.is_empty() {
            Some("it is empty")
        } else if name.len() > MAX_LENGTH {
            Some("it is longer than 64 characters")
        } else if !name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit()) {
            Some("it must start with a lowercase letter or a digit")
        } else if !name.chars().all(allowed) {
            Some("only lowercase ASCII letters, digits, `-` and `_` are allowed")
        } else {
            None
        };
        match reason {
            Some(reason) => Err(InvalidFeatureName { name: name.to_owned(), reason }),
            None => Ok(Self(name.to_owned())),
        }
    }
}

impl TryFrom<String> for FeatureName {
    type Error = InvalidFeatureName;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        name.parse()
    }
}

impl From<FeatureName> for String {
    fn from(name: FeatureName) -> Self {
        name.0
    }
}

impl Borrow<str> for FeatureName {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for FeatureName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The features that are on for one package in a build.
pub type FeatureSet = BTreeSet<FeatureName>;

/// `[features]`: each feature with the features it switches on as well.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Features(BTreeMap<FeatureName, Vec<FeatureName>>);

impl Features {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn contains(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    pub fn names(&self) -> impl Iterator<Item = &FeatureName> {
        self.0.keys()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&FeatureName, &[FeatureName])> {
        self.0.iter().map(|(name, entries)| (name, entries.as_slice()))
    }

    /// The declared features as a message lists them.
    pub fn listed(&self) -> String {
        listed(self.0.keys().map(FeatureName::as_str))
    }

    /// The features that are on when nobody chooses: `default` and what it lists.
    pub fn defaults(&self) -> FeatureSet {
        let default = self.0.keys().filter(|name| name.as_str() == DEFAULT);
        self.closure(default.cloned())
    }

    /// The features that `start` switches on, `start` included.
    fn closure(&self, start: impl IntoIterator<Item = FeatureName>) -> FeatureSet {
        let mut on = FeatureSet::new();
        let mut pending: Vec<FeatureName> = start.into_iter().collect();
        while let Some(next) = pending.pop() {
            if let Some(entries) = self.0.get(&next) {
                pending.extend(entries.iter().filter(|entry| !on.contains(*entry)).cloned());
            }
            on.insert(next);
        }
        on
    }

    /// The features a build of the package `package` switches on, as the
    /// command line asks for them.
    pub fn select(
        &self,
        package: &PackageName,
        selection: &Selection,
    ) -> Result<FeatureSet, SelectionError> {
        let mut start: Vec<FeatureName> = Vec::new();
        for name in &selection.features {
            match self.0.get_key_value(name.as_str()) {
                Some((known, _)) => start.push(known.clone()),
                None if self.is_empty() => {
                    return Err(SelectionError::NoFeatures {
                        package: package.clone(),
                        asked: name.clone(),
                    });
                }
                None => {
                    return Err(SelectionError::Unknown {
                        package: package.clone(),
                        asked: name.clone(),
                        declared: self.listed(),
                    });
                }
            }
        }
        if selection.all {
            start.extend(self.0.keys().cloned());
        }
        let mut on = self.closure(start);
        if !selection.no_default {
            on.extend(self.defaults());
        }
        Ok(on)
    }
}

/// `a`, `b` and `c`.
pub fn listed<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let quoted: Vec<String> = names.map(|name| format!("`{name}`")).collect();
    match quoted.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => quoted.concat(),
    }
}

impl<'de> Deserialize<'de> for Features {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = BTreeMap::<FeatureName, Vec<String>>::deserialize(deserializer)?;
        let declared = listed(raw.keys().map(FeatureName::as_str));
        let mut features = BTreeMap::new();
        for (name, entries) in &raw {
            let mut known = Vec::new();
            for entry in entries {
                match raw.get_key_value(entry.as_str()) {
                    Some((entry, _)) => known.push(entry.clone()),
                    None => {
                        return Err(de::Error::custom(format!(
                            "the feature `{name}` under [features] lists `{entry}`, which is not a \
                             feature of this package\n  \
                             its features are {declared}; list only features declared under [features]"
                        )));
                    }
                }
            }
            features.insert(name.clone(), known);
        }
        Ok(Self(features))
    }
}

/// What the command line asks for: `--features`, `--all-features` and
/// `--no-default-features`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// Each name once, in the order first given.
    pub features: Vec<String>,
    pub all: bool,
    pub no_default: bool,
}

impl Selection {
    /// `values` are the arguments of `--features`, each a list of names
    /// separated by commas or spaces.
    pub fn new<'a>(values: impl IntoIterator<Item = &'a str>, all: bool, no_default: bool) -> Self {
        let mut features: Vec<String> = Vec::new();
        let names = values.into_iter().flat_map(|value| value.split([',', ' ']));
        for name in names.map(str::trim).filter(|name| !name.is_empty()) {
            if !features.iter().any(|known| known == name) {
                features.push(name.to_owned());
            }
        }
        Self { features, all, no_default }
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum SelectionError {
    #[error(
        "package `{package}` has no feature `{asked}`\n  \
         its features are {declared}; correct the name given to --features, \
         or declare the feature under [features] in its {}",
        brand::MANIFEST_FILE
    )]
    Unknown { package: PackageName, asked: String, declared: String },
    #[error(
        "package `{package}` declares no features, so --features cannot switch on `{asked}`\n  \
         declare it under [features] in its {}, or leave out --features",
        brand::MANIFEST_FILE
    )]
    NoFeatures { package: PackageName, asked: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn features(toml: &str) -> Features {
        #[derive(Deserialize)]
        struct Wrapper {
            features: Features,
        }
        toml::from_str::<Wrapper>(&format!("[features]\n{toml}")).unwrap().features
    }

    fn names(set: &FeatureSet) -> Vec<&str> {
        set.iter().map(FeatureName::as_str).collect()
    }

    const HTTP: &str =
        "default = [\"tls\"]\ntls = []\ncompress = []\nfull = [\"tls\", \"compress\"]\n";

    fn select(selection: &Selection) -> Result<FeatureSet, SelectionError> {
        features(HTTP).select(&"http".parse().unwrap(), selection)
    }

    #[test]
    fn feature_names_follow_the_rules() {
        for valid in ["tls", "2d", "with_zlib", "a-b", &"a".repeat(64)] {
            assert!(valid.parse::<FeatureName>().is_ok(), "{valid}");
        }
        for (invalid, reason) in [
            ("", "it is empty"),
            ("TLS", "it must start with a lowercase letter or a digit"),
            ("-x", "it must start"),
            ("dep:zlib", "only lowercase ASCII letters"),
            ("zlib/tls", "only lowercase ASCII letters"),
            (&"a".repeat(65), "longer than 64"),
        ] {
            let error = invalid.parse::<FeatureName>().unwrap_err().to_string();
            assert!(error.contains(reason), "{invalid}: {error}");
        }
    }

    #[test]
    fn defaults_and_what_they_list_are_on_unless_switched_off() {
        let on = select(&Selection::default()).unwrap();
        assert_eq!(names(&on), ["default", "tls"]);
        let on = select(&Selection::new(["compress"], false, true)).unwrap();
        assert_eq!(names(&on), ["compress"]);
        let on = select(&Selection::new(["full"], false, true)).unwrap();
        assert_eq!(names(&on), ["compress", "full", "tls"]);
        let on = select(&Selection::new([], true, true)).unwrap();
        assert_eq!(names(&on), ["compress", "default", "full", "tls"]);
        assert!(select(&Selection::new([], false, true)).unwrap().is_empty());
        assert!(features("tls = []\n").defaults().is_empty());
    }

    #[test]
    fn feature_lists_are_split_at_commas_and_spaces_and_kept_once() {
        let selection = Selection::new(["tls,compress", " full  tls", ""], false, false);
        assert_eq!(selection.features, ["tls", "compress", "full"]);
    }

    #[test]
    fn a_feature_may_list_features_in_a_cycle() {
        let on = features("a = [\"b\"]\nb = [\"a\"]\nc = []\n")
            .select(&"x".parse().unwrap(), &Selection::new(["a"], false, false))
            .unwrap();
        assert_eq!(names(&on), ["a", "b"]);
    }

    #[test]
    fn an_unknown_feature_on_the_command_line_lists_the_declared_ones() {
        let error = select(&Selection::new(["tsl"], false, false)).unwrap_err().to_string();
        assert_eq!(
            error,
            "package `http` has no feature `tsl`\n  \
             its features are `compress`, `default`, `full` and `tls`; correct the name given to \
             --features, or declare the feature under [features] in its Fracht.toml"
        );
        let none = Features::default()
            .select(&"app".parse().unwrap(), &Selection::new(["tls"], false, false))
            .unwrap_err()
            .to_string();
        assert!(
            none.starts_with(
                "package `app` declares no features, so --features cannot switch on `tls`"
            ),
            "{none}"
        );
        let quiet = Selection::new([], true, true);
        assert!(Features::default().select(&"app".parse().unwrap(), &quiet).unwrap().is_empty());
    }

    #[test]
    fn a_list_names_only_declared_features() {
        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        struct Wrapper {
            features: Features,
        }
        for (toml, message) in [
            (
                "tls = []\nfull = [\"tls\", \"tsl\"]\n",
                "the feature `full` under [features] lists `tsl`, which is not a feature of this \
                 package\n  its features are `full` and `tls`; list only features declared under [features]",
            ),
            ("tls = [\"dep:openssl\"]\n", "lists `dep:openssl`, which is not a feature"),
            ("TLS = []\n", "invalid feature name `TLS`"),
            ("tls = \"x\"\n", "invalid type"),
        ] {
            let error =
                toml::from_str::<Wrapper>(&format!("[features]\n{toml}")).unwrap_err().to_string();
            assert!(error.contains(message), "{toml}: {error}");
        }
    }
}
