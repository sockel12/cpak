//! Changes to the text of a manifest that keep its comments and layout.

use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, value};

use crate::name::PackageName;

pub const DEPENDENCIES: &str = "dependencies";
pub const DEV_DEPENDENCIES: &str = "dev-dependencies";

/// A dependency as it is written into a manifest. Keys keep their order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewDependency {
    /// `name = "1.2"`
    Requirement(String),
    /// `name = { key = "value", ... }`
    Table(Vec<(&'static str, Value)>),
}

/// The value of a key in a dependency's table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Bool(bool),
    List(Vec<String>),
}

impl From<String> for Value {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

/// What `fracht add` says about a dependency's features.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeatureChoices {
    pub features: Vec<String>,
    pub no_default_features: bool,
    pub optional: bool,
}

impl NewDependency {
    /// The dependency with the keys that `choices` calls for; a requirement
    /// becomes a table if there are any.
    pub fn with(self, choices: &FeatureChoices) -> Self {
        let mut extra: Vec<(&'static str, Value)> = Vec::new();
        if choices.optional {
            extra.push(("optional", Value::Bool(true)));
        }
        if !choices.features.is_empty() {
            extra.push(("features", Value::List(choices.features.clone())));
        }
        if choices.no_default_features {
            extra.push(("default-features", Value::Bool(false)));
        }
        if extra.is_empty() {
            return self;
        }
        let mut pairs = match self {
            Self::Requirement(requirement) => vec![("version", Value::Text(requirement))],
            Self::Table(pairs) => pairs,
        };
        pairs.extend(extra);
        Self::Table(pairs)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error("{0}")]
    Syntax(#[from] toml_edit::TomlError),
    #[error("`{0}` is not a table")]
    NotATable(&'static str),
    #[error("`{0}` is not among the dependencies")]
    NotADependency(PackageName),
}

/// Adds or replaces a dependency in the named table.
pub fn add(
    manifest: &str,
    table: &'static str,
    name: &PackageName,
    dependency: &NewDependency,
) -> Result<String, EditError> {
    let mut document: DocumentMut = manifest.parse()?;
    let item = document.entry(table).or_insert(Item::Table(Table::new()));
    let entries = item.as_table_mut().ok_or(EditError::NotATable(table))?;
    entries[name.as_str()] = match dependency {
        NewDependency::Requirement(requirement) => value(requirement),
        NewDependency::Table(pairs) => {
            let mut inline = InlineTable::new();
            for (key, entry) in pairs {
                let entry: toml_edit::Value = match entry {
                    Value::Text(text) => text.as_str().into(),
                    Value::Bool(flag) => (*flag).into(),
                    Value::List(items) => {
                        items.iter().map(String::as_str).collect::<Array>().into()
                    }
                };
                inline.insert(*key, entry);
            }
            value(inline)
        }
    };
    Ok(document.to_string())
}

pub const FEATURES: &str = "features";

/// Adds `entry` to the list of the feature `feature` under [features],
/// creating either if it is missing.
pub fn add_feature_entry(manifest: &str, feature: &str, entry: &str) -> Result<String, EditError> {
    let mut document: DocumentMut = manifest.parse()?;
    let item = document.entry(FEATURES).or_insert(Item::Table(Table::new()));
    let features = item.as_table_mut().ok_or(EditError::NotATable(FEATURES))?;
    let list = features.entry(feature).or_insert(value(Array::new()));
    let list = list.as_array_mut().ok_or(EditError::NotATable(FEATURES))?;
    if !list.iter().any(|known| known.as_str() == Some(entry)) {
        list.push(entry);
    }
    Ok(document.to_string())
}

pub const PACKAGE: &str = "package";

/// Sets a string under [package]. A new key goes right after `after`, if
/// that key is there, and else to the end of the table.
pub fn set_package_value(
    manifest: &str,
    key: &str,
    text: &str,
    after: &str,
) -> Result<String, EditError> {
    let mut document: DocumentMut = manifest.parse()?;
    let item = document.entry(PACKAGE).or_insert(Item::Table(Table::new()));
    let package = item.as_table_mut().ok_or(EditError::NotATable(PACKAGE))?;
    let is_new = !package.contains_key(key);
    package[key] = value(text);
    if is_new && package.contains_key(after) {
        let order: Vec<String> = package.iter().map(|(name, _)| name.to_owned()).collect();
        let rank = |name: &str| {
            let place = if name == key { after } else { name };
            let index = order.iter().position(|known| known == place).unwrap_or(order.len());
            (index, name == key)
        };
        package.sort_values_by(|a, _, b, _| rank(a.get()).cmp(&rank(b.get())));
    }
    Ok(document.to_string())
}

/// The manifest without a dependency, and the features that listed it.
#[derive(Debug, PartialEq, Eq)]
pub struct Removal {
    pub text: String,
    /// The features that lost an entry, sorted.
    pub features: Vec<String>,
}

/// Removes a dependency from whichever table holds it, and the entries of
/// `[features]` that name it. A feature left empty stays.
pub fn remove(manifest: &str, name: &PackageName) -> Result<Removal, EditError> {
    let mut document: DocumentMut = manifest.parse()?;
    let mut removed = false;
    for table in [DEPENDENCIES, DEV_DEPENDENCIES] {
        if let Some(entries) = document.get_mut(table).and_then(Item::as_table_mut) {
            removed |= entries.remove(name.as_str()).is_some();
        }
    }
    if !removed {
        return Err(EditError::NotADependency(name.clone()));
    }
    let mut features = Vec::new();
    if let Some(table) = document.get_mut(FEATURES).and_then(Item::as_table_mut) {
        let prefix = format!("{name}/");
        let switch = format!("dep:{name}");
        for (feature, item) in table.iter_mut() {
            let Some(list) = item.as_array_mut() else { continue };
            let before = list.len();
            list.retain(|entry| {
                entry.as_str().is_none_or(|entry| entry != switch && !entry.starts_with(&prefix))
            });
            if list.len() != before {
                list.fmt();
                features.push(feature.get().to_owned());
            }
        }
    }
    features.sort();
    Ok(Removal { text: document.to_string(), features })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str =
        "[package]\nname = \"app\" # ours\n\n[dependencies]\n# logging\nspdlog = \"1.12\"\n";

    fn name(text: &str) -> PackageName {
        text.parse().unwrap()
    }

    #[test]
    fn adding_keeps_comments_and_creates_a_missing_table() {
        let with_fmt = add(
            MANIFEST,
            DEPENDENCIES,
            &name("fmt"),
            &NewDependency::Requirement("10.2.1".to_owned()),
        )
        .unwrap();
        assert_eq!(with_fmt, format!("{MANIFEST}fmt = \"10.2.1\"\n"));

        let dependency = NewDependency::Table(vec![
            ("path", "../mock".to_owned().into()),
            ("version", "^1".to_owned().into()),
        ]);
        let with_dev = add(&with_fmt, DEV_DEPENDENCIES, &name("mock"), &dependency).unwrap();
        assert!(
            with_dev.ends_with(
                "\n[dev-dependencies]\nmock = { path = \"../mock\", version = \"^1\" }\n"
            ),
            "{with_dev}"
        );
    }

    #[test]
    fn features_and_optional_turn_a_requirement_into_a_table() {
        let choices = FeatureChoices {
            features: vec!["tls".to_owned(), "zip".to_owned()],
            no_default_features: true,
            optional: true,
        };
        let dependency = NewDependency::Requirement("3".to_owned()).with(&choices);
        let added = add(MANIFEST, DEPENDENCIES, &name("ssl"), &dependency).unwrap();
        assert!(
            added.ends_with(
                "ssl = { version = \"3\", optional = true, features = [\"tls\", \"zip\"], default-features = false }\n"
            ),
            "{added}"
        );
        let plain = NewDependency::Requirement("3".to_owned());
        assert_eq!(plain.clone().with(&FeatureChoices::default()), plain);

        let switched = add_feature_entry(&added, "ssl", "dep:ssl").unwrap();
        assert!(switched.ends_with("\n[features]\nssl = [\"dep:ssl\"]\n"), "{switched}");
        assert_eq!(add_feature_entry(&switched, "ssl", "dep:ssl").unwrap(), switched);
        let more = add_feature_entry(&switched, "ssl", "zip/fast").unwrap();
        assert!(more.contains("ssl = [\"dep:ssl\", \"zip/fast\"]"), "{more}");
    }

    #[test]
    fn adding_again_replaces_the_requirement() {
        let updated = add(
            MANIFEST,
            DEPENDENCIES,
            &name("spdlog"),
            &NewDependency::Requirement("2".to_owned()),
        )
        .unwrap();
        assert!(updated.contains("# logging\nspdlog = \"2\"\n"), "{updated}");
    }

    #[test]
    fn package_value_is_set_next_to_its_neighbor() {
        let manifest = "[package]\nname = \"app\"\ncxx-std = \"17\" # oldest\nlicense = \"MIT\"\n\n[dependencies]\n";
        let set = set_package_value(manifest, "c-std", "gnu11", "cxx-std").unwrap();
        assert_eq!(
            set,
            "[package]\nname = \"app\"\ncxx-std = \"17\" # oldest\nc-std = \"gnu11\"\nlicense = \"MIT\"\n\n[dependencies]\n"
        );
        let again = set_package_value(&set, "c-std", "99", "cxx-std").unwrap();
        assert!(again.contains("c-std = \"99\"\nlicense"), "{again}");
        let at_end = set_package_value("[package]\nname = \"a\"\n", "c-std", "11", "cxx-std");
        assert_eq!(at_end.unwrap(), "[package]\nname = \"a\"\nc-std = \"11\"\n");
    }

    #[test]
    fn removing_deletes_the_entry_or_says_it_is_absent() {
        let removed = remove(MANIFEST, &name("spdlog")).unwrap().text;
        assert!(!removed.contains("spdlog") && removed.contains("[dependencies]"), "{removed}");
        assert!(matches!(remove(MANIFEST, &name("fmt")), Err(EditError::NotADependency(_))));
    }

    #[test]
    fn removing_also_drops_the_entries_of_the_features() {
        let manifest = "[features]\ntls = [\"dep:ssl\", \"zip/fast\", \"zipper/x\"]\nssl = [\"dep:ssl\"]\nother = [\"tls\"]\n\n[dependencies]\nssl = \"1\"\nzip = \"1\"\n[dev-dependencies]\nzipper = \"1\"\n";
        let without_ssl = remove(manifest, &name("ssl")).unwrap();
        assert_eq!(without_ssl.features, ["ssl", "tls"]);
        assert!(
            without_ssl.text.contains("tls = [\"zip/fast\", \"zipper/x\"]"),
            "{}",
            without_ssl.text
        );
        assert!(without_ssl.text.contains("ssl = []"), "{}", without_ssl.text);
        let without_zip = remove(&without_ssl.text, &name("zip")).unwrap();
        assert_eq!(without_zip.features, ["tls"]);
        assert!(without_zip.text.contains("tls = [\"zipper/x\"]"), "{}", without_zip.text);
    }
}
