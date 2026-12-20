//! Changes to the text of a manifest that keep its comments and layout.

use toml_edit::{DocumentMut, InlineTable, Item, Table, value};

use crate::name::PackageName;

pub const DEPENDENCIES: &str = "dependencies";
pub const DEV_DEPENDENCIES: &str = "dev-dependencies";

/// A dependency as it is written into a manifest. Keys keep their order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewDependency {
    /// `name = "1.2"`
    Requirement(String),
    /// `name = { key = "value", ... }`
    Table(Vec<(&'static str, String)>),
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
            for (key, text) in pairs {
                inline.insert(*key, text.as_str().into());
            }
            value(inline)
        }
    };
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

/// Removes a dependency from whichever table holds it.
pub fn remove(manifest: &str, name: &PackageName) -> Result<String, EditError> {
    let mut document: DocumentMut = manifest.parse()?;
    let mut removed = false;
    for table in [DEPENDENCIES, DEV_DEPENDENCIES] {
        if let Some(entries) = document.get_mut(table).and_then(Item::as_table_mut) {
            removed |= entries.remove(name.as_str()).is_some();
        }
    }
    if removed { Ok(document.to_string()) } else { Err(EditError::NotADependency(name.clone())) }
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
            ("path", "../mock".to_owned()),
            ("version", "^1".to_owned()),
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
        let removed = remove(MANIFEST, &name("spdlog")).unwrap();
        assert!(!removed.contains("spdlog") && removed.contains("[dependencies]"), "{removed}");
        assert!(matches!(remove(MANIFEST, &name("fmt")), Err(EditError::NotADependency(_))));
    }
}
