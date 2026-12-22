//! Changes to the text of a manifest that keep its comments and layout.

use toml_edit::{Array, Decor, DocumentMut, InlineTable, Item, Table, TableLike, value};

use crate::name::PackageName;

fn table_like<'a>(
    item: &'a mut Item,
    key: &'static str,
) -> Result<&'a mut dyn TableLike, EditError> {
    let found = item.type_name();
    item.as_table_like_mut().ok_or_else(|| EditError::Unexpected {
        key: key.to_owned(),
        expected: "a table",
        found,
        example: format!("`[{key}]` with one `name = value` line below it"),
    })
}

/// The document as text, with the line ending that `original` uses.
fn written(original: &str, document: &DocumentMut) -> String {
    let text = document.to_string();
    if original.contains("\r\n") { text.replace("\r\n", "\n").replace('\n', "\r\n") } else { text }
}

pub const DEPENDENCIES: &str = "dependencies";
pub const DEV_DEPENDENCIES: &str = "dev-dependencies";
pub const BUILD_DEPENDENCIES: &str = "build-dependencies";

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
    #[error(
        "the feature `{feature}` already exists under [features]\n  \
         adding `{entry}` would change what it does; to switch the dependency on, add `{entry}` by hand to a feature of your choice"
    )]
    FeatureExists { feature: String, entry: String },
    #[error("`{key}` must be {expected}, found {found}\n  write {example}")]
    Unexpected { key: String, expected: &'static str, found: &'static str, example: String },
    #[error("`{0}` is not among the dependencies")]
    NotADependency(PackageName),
}

/// The manifest after `add`, and whether the dependency was already there.
#[derive(Debug, PartialEq, Eq)]
pub struct Addition {
    pub text: String,
    pub existed: bool,
}

/// The keys that say where a dependency comes from.
const SOURCE_KEYS: [&str; 7] = ["path", "git", "tag", "rev", "branch", "url", "sha256"];

/// Adds a dependency to the named table. If it is there, only the keys that
/// `dependency` names change; a new source replaces the old one.
pub fn add(
    manifest: &str,
    table: &'static str,
    name: &PackageName,
    dependency: &NewDependency,
) -> Result<Addition, EditError> {
    let mut document: DocumentMut = manifest.parse()?;
    let item = document.entry(table).or_insert(Item::Table(Table::new()));
    let entries = table_like(item, table)?;
    let existed = entries.contains_key(name.as_str());
    match entries.get_mut(name.as_str()) {
        Some(existing) => update(existing, dependency, &format!("{table}.{name}"))?,
        None => {
            entries.insert(name.as_str(), fresh(dependency));
        }
    }
    tidy(item);
    Ok(Addition { text: written(manifest, &document), existed })
}

fn toml_value(entry: &Value) -> toml_edit::Value {
    match entry {
        Value::Text(text) => text.as_str().into(),
        Value::Bool(flag) => (*flag).into(),
        Value::List(items) => items.iter().map(String::as_str).collect::<Array>().into(),
    }
}

/// Gives an inline table the spacing of one that was written afresh.
fn tidy(item: &mut Item) {
    if let Some(inline) = item.as_inline_table_mut() {
        let decor = inline.decor().clone();
        inline.fmt();
        *inline.decor_mut() = decor;
    }
}

fn fresh(dependency: &NewDependency) -> Item {
    match dependency {
        NewDependency::Requirement(requirement) => value(requirement),
        NewDependency::Table(pairs) => {
            let mut inline = InlineTable::new();
            for (key, entry) in pairs {
                inline.insert(*key, toml_value(entry));
            }
            value(inline)
        }
    }
}

fn update(existing: &mut Item, dependency: &NewDependency, key: &str) -> Result<(), EditError> {
    let pairs = match dependency {
        NewDependency::Requirement(requirement) => {
            if let Some(old) = existing.as_value_mut().filter(|old| old.is_str()) {
                let decor = old.decor().clone();
                *old = requirement.as_str().into();
                *old.decor_mut() = decor;
                return Ok(());
            }
            &[("version", Value::Text(requirement.clone()))][..]
        }
        NewDependency::Table(pairs) => pairs,
    };
    if let Some(old) = existing.as_value_mut().filter(|old| old.is_str()) {
        let mut inline = InlineTable::new();
        let mut version = old.clone();
        *version.decor_mut() = Decor::default();
        inline.insert("version", version);
        let mut converted: toml_edit::Value = inline.into();
        *converted.decor_mut() = old.decor().clone();
        *old = converted;
    }
    let found = existing.type_name();
    let entry = existing.as_table_like_mut().ok_or_else(|| EditError::Unexpected {
        key: key.to_owned(),
        expected: "a requirement string or a table",
        found,
        example: format!("`{key} = \"1.2\"` or `{key} = {{ version = \"1.2\" }}`"),
    })?;
    if pairs.iter().any(|(key, _)| SOURCE_KEYS.contains(key) || *key == "registry") {
        for key in SOURCE_KEYS {
            if !pairs.iter().any(|(named, _)| *named == key) {
                entry.remove(key);
            }
        }
    }
    for (key, new) in pairs {
        let mut new = toml_value(new);
        match entry.get_mut(key) {
            Some(old) => {
                if let Some(old) = old.as_value() {
                    *new.decor_mut() = old.decor().clone();
                }
                *old = Item::Value(new);
            }
            None => {
                entry.insert(key, Item::Value(new));
            }
        }
    }
    tidy(existing);
    Ok(())
}

pub const FEATURES: &str = "features";

fn not_a_list(feature: &str, found: &'static str) -> EditError {
    EditError::Unexpected {
        key: format!("{FEATURES}.{feature}"),
        expected: "a list of strings",
        found,
        example: format!("`{feature} = [\"dep:name\", \"other-feature\"]`"),
    }
}

/// Creates the feature `feature` under [features] with `entry` as its only
/// entry. A feature that is there is left alone, and an error if it lacks `entry`.
pub fn add_feature_entry(manifest: &str, feature: &str, entry: &str) -> Result<String, EditError> {
    let mut document: DocumentMut = manifest.parse()?;
    let item = document.entry(FEATURES).or_insert(Item::Table(Table::new()));
    let features = table_like(item, FEATURES)?;
    match features.get(feature) {
        Some(list) => {
            let found = list.type_name();
            let list = list.as_array().ok_or_else(|| not_a_list(feature, found))?;
            if !list.iter().any(|known| known.as_str() == Some(entry)) {
                return Err(EditError::FeatureExists {
                    feature: feature.to_owned(),
                    entry: entry.to_owned(),
                });
            }
        }
        None => {
            features.insert(feature, value(Array::from_iter([entry])));
        }
    }
    Ok(written(manifest, &document))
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
    let found = item.type_name();
    let package = item.as_table_mut().ok_or_else(|| EditError::Unexpected {
        key: PACKAGE.to_owned(),
        expected: "a table",
        found,
        example: format!("`[{PACKAGE}]` with `name` and `version` below it"),
    })?;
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
    Ok(written(manifest, &document))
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
    for table in [DEPENDENCIES, DEV_DEPENDENCIES, BUILD_DEPENDENCIES] {
        if let Some(item) = document.get_mut(table) {
            removed |= table_like(item, table)?.remove(name.as_str()).is_some();
        }
    }
    if !removed {
        return Err(EditError::NotADependency(name.clone()));
    }
    let mut features = Vec::new();
    if let Some(item) = document.get_mut(FEATURES) {
        let prefix = format!("{name}/");
        let switch = format!("dep:{name}");
        for (feature, item) in table_like(item, FEATURES)?.iter_mut() {
            let found = item.type_name();
            let list = item.as_array_mut().ok_or_else(|| not_a_list(feature.get(), found))?;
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
    Ok(Removal { text: written(manifest, &document), features })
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
        .unwrap()
        .text;
        assert_eq!(with_fmt, format!("{MANIFEST}fmt = \"10.2.1\"\n"));

        let dependency = NewDependency::Table(vec![
            ("path", "../mock".to_owned().into()),
            ("version", "^1".to_owned().into()),
        ]);
        let with_dev = add(&with_fmt, DEV_DEPENDENCIES, &name("mock"), &dependency).unwrap().text;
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
        let added = add(MANIFEST, DEPENDENCIES, &name("ssl"), &dependency).unwrap().text;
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
        let error = add_feature_entry(&switched, "ssl", "other").unwrap_err();
        assert!(matches!(error, EditError::FeatureExists { .. }), "{error}");
        let error = add_feature_entry("[features]\nssl = []\n", "ssl", "dep:ssl").unwrap_err();
        assert_eq!(
            error.to_string(),
            "the feature `ssl` already exists under [features]\n  adding `dep:ssl` would change what it does; to switch the dependency on, add `dep:ssl` by hand to a feature of your choice"
        );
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
        assert!(updated.existed);
        assert!(updated.text.contains("# logging\nspdlog = \"2\"\n"), "{}", updated.text);
    }

    fn readd(manifest: &str, dependency: &NewDependency) -> Addition {
        add(manifest, DEPENDENCIES, &name("zip"), dependency).unwrap()
    }

    #[test]
    fn adding_again_keeps_the_other_keys_of_an_inline_table() {
        let manifest = "[dependencies]\nzip = { version = \"1\", registry = \"corp\", optional = true, features = [\"a\"] } # ours\n";
        let features = FeatureChoices { features: vec!["b".to_owned()], ..Default::default() };
        let dependency = NewDependency::Requirement("2".to_owned()).with(&features);
        let updated = readd(manifest, &dependency);
        assert_eq!(
            updated.text,
            "[dependencies]\nzip = { version = \"2\", registry = \"corp\", optional = true, features = [\"b\"] } # ours\n"
        );

        let plain = readd(manifest, &NewDependency::Requirement("3".to_owned()));
        assert!(plain.text.contains("version = \"3\", registry = \"corp\", optional = true"));

        let kept = readd("[dependencies]\nzip = \"1\" # old\n", &dependency);
        assert_eq!(
            kept.text,
            "[dependencies]\nzip = { version = \"2\", features = [\"b\"] } # old\n"
        );
    }

    #[test]
    fn adding_again_keeps_the_sub_table_form_and_swaps_the_source() {
        let manifest = "[dependencies.zip]\n# where\npath = \"../zip\"\noptional = true\n";
        let features = FeatureChoices { features: vec!["b".to_owned()], ..Default::default() };
        let dependency = NewDependency::Table(vec![("path", "../other".to_owned().into())]);
        let updated = readd(manifest, &dependency.with(&features));
        assert_eq!(
            updated.text,
            "[dependencies.zip]\n# where\npath = \"../other\"\noptional = true\nfeatures = [\"b\"]\n"
        );

        let git = NewDependency::Table(vec![
            ("git", "https://x/zip.git".to_owned().into()),
            ("tag", "v1".to_owned().into()),
        ]);
        let swapped = readd("[dependencies]\nzip = { path = \"../zip\", optional = true }\n", &git);
        assert_eq!(
            swapped.text,
            "[dependencies]\nzip = { optional = true, git = \"https://x/zip.git\", tag = \"v1\" }\n"
        );
    }

    #[test]
    fn crlf_files_stay_crlf() {
        let manifest = MANIFEST.replace('\n', "\r\n");
        let dependency = NewDependency::Requirement("10.2.1".to_owned());
        let added = add(&manifest, DEPENDENCIES, &name("fmt"), &dependency).unwrap().text;
        assert_eq!(added, format!("{manifest}fmt = \"10.2.1\"\r\n"));
        let removed = remove(&added, &name("fmt")).unwrap().text;
        assert_eq!(removed, manifest);
        let switched = add_feature_entry(&manifest, "fmt", "dep:fmt").unwrap();
        assert!(switched.ends_with("\r\n[features]\r\nfmt = [\"dep:fmt\"]\r\n"), "{switched:?}");
        let set = set_package_value(&manifest, "c-std", "11", "cxx-std").unwrap();
        assert!(!set.replace("\r\n", "").contains('\n'), "{set:?}");
    }

    #[test]
    fn adding_over_an_unexpected_form_says_what_to_write() {
        let error = add(
            "[dependencies]\nzip = 3\n",
            DEPENDENCIES,
            &name("zip"),
            &NewDependency::Requirement("1".to_owned()),
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "`dependencies.zip` must be a requirement string or a table, found integer\n  write `dependencies.zip = \"1.2\"` or `dependencies.zip = { version = \"1.2\" }`"
        );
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

    #[test]
    fn inline_tables_are_edited_like_tables() {
        let manifest =
            "dependencies = { zip = \"1\" }\nfeatures = { tls = [\"dep:zip\", \"ssl/x\"] }\n";
        let added =
            add(manifest, DEPENDENCIES, &name("fmt"), &NewDependency::Requirement("2".to_owned()))
                .unwrap();
        assert_eq!(
            added.text,
            "dependencies = { zip = \"1\", fmt = \"2\" }\nfeatures = { tls = [\"dep:zip\", \"ssl/x\"] }\n"
        );
        let removed = remove(&added.text, &name("zip")).unwrap();
        assert_eq!(removed.features, ["tls"]);
        assert!(removed.text.starts_with("dependencies = { fmt = \"2\" }\n"), "{}", removed.text);
        assert!(removed.text.contains("features = { tls = [\"ssl/x\"] }"), "{}", removed.text);
        let switched = add_feature_entry(&removed.text, "fmt", "dep:fmt").unwrap();
        assert!(switched.contains("fmt = [\"dep:fmt\"]"), "{switched}");
    }

    #[test]
    fn unexpected_forms_say_what_was_found_and_what_to_write() {
        let dependency = NewDependency::Requirement("1".to_owned());
        let error = add("dependencies = \"zip\"\n", DEPENDENCIES, &name("fmt"), &dependency);
        assert_eq!(
            error.unwrap_err().to_string(),
            "`dependencies` must be a table, found string\n  write `[dependencies]` with one `name = value` line below it"
        );
        let error = add_feature_entry("[features]\ntls = \"dep:ssl\"\n", "tls", "dep:ssl");
        assert_eq!(
            error.unwrap_err().to_string(),
            "`features.tls` must be a list of strings, found string\n  write `tls = [\"dep:name\", \"other-feature\"]`"
        );
        let error = remove("[features]\ntls = 3\n[dependencies]\nssl = \"1\"\n", &name("ssl"));
        assert!(error.unwrap_err().to_string().starts_with("`features.tls` must be a list"));
        let error = set_package_value("package = 3\n", "c-std", "11", "cxx-std");
        assert!(
            error.unwrap_err().to_string().starts_with("`package` must be a table, found integer")
        );
    }
}
