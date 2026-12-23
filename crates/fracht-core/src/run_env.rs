//! Variables that packages declare for the programs fracht starts
//! (`[run.env]`) and for the start script of a bundle (`[bundle.env]`),
//! and how the declarations of a dependency graph come together.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt;

use serde::Deserialize;

use crate::name::PackageName;
use crate::placeholder::{Part, PlaceholderError, parts};
use crate::script_env::SEARCH_PATHS;

/// The name of an environment variable, in the form a shell can assign:
/// letters, digits and `_`, not starting with a digit.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(try_from = "String")]
pub struct VariableName(String);

impl VariableName {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for VariableName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A text that is not the name of an environment variable.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "`{name}` is not the name of an environment variable; \
     use letters, digits and `_`, not starting with a digit, such as `MY_DATA_DIR`"
)]
pub struct InvalidVariableName {
    name: String,
}

impl TryFrom<String> for VariableName {
    type Error = InvalidVariableName;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        let mut chars = name.chars();
        let first = chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
        if !first || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(InvalidVariableName { name });
        }
        Ok(Self(name))
    }
}

/// A value under `[run.env]`, with `${package-dir}` for the directory of
/// the package that declares it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct RunValue {
    text: String,
    parts: Vec<Part>,
}

impl RunValue {
    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn expand(&self, package_dir: &str) -> String {
        let mut expanded = String::new();
        for part in &self.parts {
            match part {
                Part::Text(text) => expanded.push_str(text),
                Part::Placeholder(_) => expanded.push_str(package_dir),
            }
        }
        expanded
    }
}

impl TryFrom<String> for RunValue {
    type Error = PlaceholderError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let advice = "the only placeholder under [run.env] is `${package-dir}`, the directory \
                      of the package that declares it; write `$$` for a `$` of its own";
        let parts = parts(&text, &["package-dir"], advice)?;
        Ok(Self { text, parts })
    }
}

/// A value under `[bundle.env]`, with `${bundle-dir}` for the directory the
/// bundle is in when its start script runs.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct BundleValue {
    text: String,
    parts: Vec<Part>,
}

/// A piece of a [`BundleValue`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BundlePiece<'a> {
    Text(&'a str),
    BundleDir,
}

impl BundleValue {
    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn pieces(&self) -> impl Iterator<Item = BundlePiece<'_>> {
        self.parts.iter().map(|part| match part {
            Part::Text(text) => BundlePiece::Text(text),
            Part::Placeholder(_) => BundlePiece::BundleDir,
        })
    }
}

impl TryFrom<String> for BundleValue {
    type Error = PlaceholderError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let advice = "the only placeholder under [bundle.env] is `${bundle-dir}`, the directory \
                      of the bundle wherever it is; write `$$` for a `$` of its own";
        let parts = parts(&text, &["bundle-dir"], advice)?;
        Ok(Self { text, parts })
    }
}

/// `[run]`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunTable {
    /// Variables for the programs and test programs that fracht starts.
    #[serde(default)]
    pub env: BTreeMap<VariableName, RunValue>,
}

/// One package of a dependency graph with what it declares under one table.
#[derive(Clone, Debug)]
pub struct Declared<'a, T> {
    pub package: &'a str,
    pub values: BTreeMap<VariableName, T>,
    /// Indices of the packages it depends on directly.
    pub dependencies: Vec<usize>,
}

/// The value a variable gets, and the package it comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Merged<T> {
    pub value: T,
    pub package: String,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "packages `{first}` and `{second}` both set `{name}` under {table}, to different values, \
     and neither depends on the other\n  \
     `{first}` sets {first_value:?}, `{second}` sets {second_value:?}; \
     set `{name}` under {table} of a package that depends on both, whose value wins"
)]
pub struct MergeError {
    pub table: &'static str,
    pub name: VariableName,
    pub first: String,
    pub first_value: String,
    pub second: String,
    pub second_value: String,
}

/// What the packages of a graph declare together: a package's value wins
/// over those of the packages it depends on, directly or not. Two packages
/// of which neither depends on the other may set a variable only to the
/// same value. `shown` gives a value as the error shows it.
pub fn merge<T: Clone + PartialEq>(
    packages: &[Declared<'_, T>],
    table: &'static str,
    shown: impl Fn(&T) -> String,
) -> Result<BTreeMap<VariableName, Merged<T>>, MergeError> {
    let below: Vec<BTreeSet<usize>> =
        (0..packages.len()).map(|index| dependencies_of(packages, index)).collect();
    let mut declarers: BTreeMap<&VariableName, Vec<usize>> = BTreeMap::new();
    for (index, package) in packages.iter().enumerate() {
        for name in package.values.keys() {
            declarers.entry(name).or_default().push(index);
        }
    }
    let mut merged = BTreeMap::new();
    for (name, indices) in declarers {
        let overridden = |index: &usize| {
            indices.iter().any(|other| other != index && below[*other].contains(index))
        };
        let winners: Vec<usize> = indices.iter().copied().filter(|i| !overridden(i)).collect();
        let Some((&first, rest)) = winners.split_first() else { continue };
        let value = |index: usize| packages[index].values.get(name);
        if let Some(&second) = rest.iter().find(|&&other| value(other) != value(first)) {
            let shown_value = |index| value(index).map(&shown).unwrap_or_default();
            return Err(MergeError {
                table,
                name: name.clone(),
                first: packages[first].package.to_owned(),
                first_value: shown_value(first),
                second: packages[second].package.to_owned(),
                second_value: shown_value(second),
            });
        }
        if let Some(value) = value(first) {
            let package = packages[first].package.to_owned();
            merged.insert(name.clone(), Merged { value: value.clone(), package });
        }
    }
    Ok(merged)
}

/// What `package` declares in `env`, its `[run.env]`, with `package_dir`
/// for its placeholder, as if no other package declared anything.
pub fn own(
    package: &PackageName,
    env: &BTreeMap<VariableName, RunValue>,
    package_dir: &str,
) -> BTreeMap<VariableName, Merged<String>> {
    let merged = |value: &RunValue| Merged {
        value: value.expand(package_dir),
        package: package.to_string(),
    };
    env.iter().map(|(name, value)| (name.clone(), merged(value))).collect()
}

/// Every package that `start` depends on, directly or not.
fn dependencies_of<T>(packages: &[Declared<'_, T>], start: usize) -> BTreeSet<usize> {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<usize> = packages[start].dependencies.clone();
    while let Some(index) = stack.pop() {
        if index < packages.len() && seen.insert(index) {
            stack.extend(packages[index].dependencies.iter().copied());
        }
    }
    seen
}

/// The variables a program is started with besides fracht's own
/// environment, sorted by name: `generated`, what a package manager's run
/// scripts make of fracht's environment as a shell sourcing them would,
/// with `declared` over it, except the variables of `declared` that
/// `is_set` in fracht's own environment.
pub fn program_environment(
    declared: &BTreeMap<VariableName, Merged<String>>,
    generated: &[(OsString, OsString)],
    is_set: impl Fn(&str) -> bool,
) -> Vec<(OsString, OsString)> {
    let mut variables: BTreeMap<OsString, OsString> = generated.iter().cloned().collect();
    for (name, merged) in declared.iter().filter(|(name, _)| !is_set(name.as_str())) {
        variables.insert(name.as_str().into(), merged.value.clone().into());
    }
    variables.into_iter().collect()
}

/// Where a variable that a program gets comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// `[run.env]` of this package.
    Declared(String),
    Generated,
}

/// The variables that a program gets from `declared` and `generated` that
/// `bundled` does not set, sorted by name, without the search paths of
/// programs and libraries: a bundle finds its libraries itself.
pub fn not_bundled(
    declared: &BTreeMap<VariableName, Merged<String>>,
    generated: &[(OsString, OsString)],
    bundled: &BTreeSet<&str>,
) -> Vec<(String, Origin)> {
    let mut missing: BTreeMap<String, Origin> = generated
        .iter()
        .map(|(name, _)| (name.to_string_lossy().into_owned(), Origin::Generated))
        .collect();
    for (name, merged) in declared {
        missing.insert(name.to_string(), Origin::Declared(merged.package.clone()));
    }
    let is_search_path = |name: &str| SEARCH_PATHS.contains(&name) || name.starts_with("DYLD_");
    missing.retain(|name, _| !is_search_path(name) && !bundled.contains(name.as_str()));
    missing.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &str) -> VariableName {
        VariableName::try_from(text.to_owned()).unwrap()
    }

    #[test]
    fn variable_names_have_the_form_a_shell_assigns() {
        for good in ["A", "_x", "QT_PLUGIN_PATH", "a1_"] {
            assert_eq!(name(good).as_str(), good);
        }
        for bad in ["", "1A", "A-B", "A B", "A=B", "Ä", "$A"] {
            let error = VariableName::try_from(bad.to_owned()).unwrap_err().to_string();
            assert!(error.contains("is not the name of an environment variable"), "{error}");
        }
    }

    #[test]
    fn a_package_alone_declares_its_values_with_its_directory() {
        let value = RunValue::try_from("${package-dir}/plugins".to_owned()).unwrap();
        let env = BTreeMap::from([(name("QT_PLUGIN_PATH"), value)]);
        let app: PackageName = "app".parse().unwrap();
        let expected = Merged { value: "/p/plugins".to_owned(), package: "app".to_owned() };
        assert_eq!(own(&app, &env, "/p"), BTreeMap::from([(name("QT_PLUGIN_PATH"), expected)]));
    }

    #[test]
    fn values_know_their_own_placeholder_only() {
        let value = RunValue::try_from("${package-dir}/modules:$$HOME".to_owned()).unwrap();
        assert_eq!(value.expand("/p"), "/p/modules:$HOME");
        assert_eq!(value.as_str(), "${package-dir}/modules:$$HOME");
        let error = RunValue::try_from("${bundle-dir}/x".to_owned()).unwrap_err().to_string();
        assert!(
            error.starts_with(
                "unknown placeholder `${bundle-dir}` in \"${bundle-dir}/x\"; \
                 the only placeholder under [run.env] is `${package-dir}`"
            ),
            "{error}"
        );
        let error = RunValue::try_from("${HOME}".to_owned()).unwrap_err().to_string();
        assert!(error.starts_with("unknown placeholder `${HOME}`"), "{error}");

        let value = BundleValue::try_from("${bundle-dir}/share's".to_owned()).unwrap();
        let pieces: Vec<BundlePiece<'_>> = value.pieces().collect();
        assert_eq!(pieces, [BundlePiece::BundleDir, BundlePiece::Text("/share's")]);
        let error = BundleValue::try_from("${package-dir}".to_owned()).unwrap_err().to_string();
        assert!(error.contains("the only placeholder under [bundle.env] is `${bundle-dir}`"));
    }

    fn declared<'a>(
        package: &'a str,
        values: &[(&str, &str)],
        dependencies: &[usize],
    ) -> Declared<'a, String> {
        Declared {
            package,
            values: values.iter().map(|(n, v)| (name(n), (*v).to_owned())).collect(),
            dependencies: dependencies.to_vec(),
        }
    }

    fn merged(packages: &[Declared<'_, String>]) -> Result<Vec<(String, String, String)>, String> {
        let merged = merge(packages, "[run.env]", Clone::clone).map_err(|e| e.to_string())?;
        Ok(merged
            .into_iter()
            .map(|(name, merged)| (name.to_string(), merged.value, merged.package))
            .collect())
    }

    #[test]
    fn a_package_wins_over_what_it_depends_on_and_unrelated_ones_must_agree() {
        // app -> mid -> low, app -> other
        let graph = |app: &[(&'static str, &'static str)],
                     other: &[(&'static str, &'static str)]| {
            vec![
                declared("app", app, &[1, 3]),
                declared("mid", &[("A", "mid"), ("B", "mid")], &[2]),
                declared("low", &[("A", "low"), ("C", "low")], &[]),
                declared("other", other, &[]),
            ]
        };
        let owned = |rows: &[(&str, &str, &str)]| -> Vec<(String, String, String)> {
            rows.iter().map(|(a, b, c)| ((*a).into(), (*b).into(), (*c).into())).collect()
        };
        assert_eq!(
            merged(&graph(&[("B", "app")], &[("D", "other")])).unwrap(),
            owned(&[
                ("A", "mid", "mid"),
                ("B", "app", "app"),
                ("C", "low", "low"),
                ("D", "other", "other")
            ])
        );
        assert_eq!(
            merged(&graph(&[], &[("C", "low")])).unwrap()[2],
            ("C".to_owned(), "low".to_owned(), "low".to_owned()),
            "the same value from unrelated packages is no conflict"
        );
        let error = merged(&graph(&[], &[("A", "other")])).unwrap_err();
        assert_eq!(
            error,
            "packages `mid` and `other` both set `A` under [run.env], to different values, \
             and neither depends on the other\n  \
             `mid` sets \"mid\", `other` sets \"other\"; \
             set `A` under [run.env] of a package that depends on both, whose value wins"
        );
        assert_eq!(merged(&graph(&[("A", "app")], &[("A", "other")])).unwrap()[0].1, "app");
    }

    #[test]
    fn generated_values_stand_and_declared_ones_only_where_the_shell_has_none() {
        let declared: BTreeMap<VariableName, Merged<String>> = [
            (name("OUR_DIR"), Merged { value: "/p/our".to_owned(), package: "app".to_owned() }),
            (name("SHARED"), Merged { value: "/p/shared".to_owned(), package: "low".to_owned() }),
            (name("MINE"), Merged { value: "/p/mine".to_owned(), package: "app".to_owned() }),
        ]
        .into();
        let generated = [("LD_LIBRARY_PATH", "/c/lib"), ("SHARED", "/c/x"), ("MINE", "/c/m")]
            .map(|(n, v)| (OsString::from(n), OsString::from(v)));
        let environment = program_environment(&declared, &generated, |name| name == "MINE");
        let shown: Vec<(&str, &str)> =
            environment.iter().map(|(n, v)| (n.to_str().unwrap(), v.to_str().unwrap())).collect();
        assert_eq!(
            shown,
            [
                ("LD_LIBRARY_PATH", "/c/lib"),
                ("MINE", "/c/m"),
                ("OUR_DIR", "/p/our"),
                ("SHARED", "/p/shared")
            ]
        );

        let bundled: BTreeSet<&str> = ["OUR_DIR"].into();
        let generated = [
            ("LD_LIBRARY_PATH", "/c/lib"),
            ("PATH", "/c/bin"),
            ("DYLD_FALLBACK_FRAMEWORK_PATH", "/c/f"),
            ("QT_PLUGIN_PATH", "/c/plugins"),
        ]
        .map(|(n, v)| (OsString::from(n), OsString::from(v)));
        assert_eq!(
            not_bundled(&declared, &generated, &bundled),
            [
                ("MINE".to_owned(), Origin::Declared("app".to_owned())),
                ("QT_PLUGIN_PATH".to_owned(), Origin::Generated),
                ("SHARED".to_owned(), Origin::Declared("low".to_owned())),
            ]
        );
    }
}
