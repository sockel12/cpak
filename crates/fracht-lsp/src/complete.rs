//! Completion of table names, keys and values from fixed sets.

use std::ops::Range;

use crate::context::{self, Context};
use crate::kind::FileKind;
use crate::schema::{self, Keys, TableDoc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Table,
    Key,
    Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub label: String,
    pub kind: ItemKind,
    pub detail: String,
    pub documentation: String,
    pub insert: String,
    pub replace: Range<usize>,
}

pub fn complete(kind: FileKind, text: &str, offset: usize) -> Vec<Item> {
    match context::at(text, offset) {
        Context::Header { array, typed } => headers(kind, array, &text[typed.clone()], &typed),
        Context::Key { table, typed, present } => {
            let Some(doc) = schema::table(kind, &table).filter(|_| !table.is_empty()) else {
                return Vec::new();
            };
            let Keys::Fixed(keys) = doc.keys else { return Vec::new() };
            let missing = keys.iter().filter(|key| !present.iter().any(|set| set == key.name));
            missing
                .map(|key| Item {
                    label: key.name.to_owned(),
                    kind: ItemKind::Key,
                    detail: doc.name(),
                    documentation: key.about.to_owned(),
                    insert: spaced(text, &typed, key.name),
                    replace: typed.clone(),
                })
                .collect()
        }
        Context::Value { table, key, typed, quoted } => {
            let Some(doc) = schema::table(kind, &table) else { return Vec::new() };
            let Some(key) = doc.key(&key) else { return Vec::new() };
            let literals = key.values.literals().into_iter();
            let literals = literals.filter(|literal| !quoted || literal.starts_with('"'));
            literals
                .map(|literal| Item {
                    insert: if quoted {
                        literal.trim_matches('"').to_owned()
                    } else {
                        spaced(text, &typed, &literal)
                    },
                    label: literal,
                    kind: ItemKind::Value,
                    detail: format!("{} in {}", key.name, doc.name()),
                    documentation: key.about.to_owned(),
                    replace: typed.clone(),
                })
                .collect()
        }
        Context::Nothing => Vec::new(),
    }
}

/// A space after `=`, `{` or `,`, where completion was asked for right after typing it.
fn spaced(text: &str, typed: &Range<usize>, insert: &str) -> String {
    match text[..typed.start].chars().next_back() {
        Some('=' | '{' | ',') => format!(" {insert}"),
        _ => insert.to_owned(),
    }
}

/// Every table a header can open. A key of the user's choosing is filled in
/// from the keys its table describes, or for a target table with each
/// condition once `target.` is typed and with `cfg(unix)` before.
fn headers(kind: FileKind, array: bool, typed: &str, replace: &Range<usize>) -> Vec<Item> {
    let conditions = if typed.starts_with("target.") {
        schema::conditions()
    } else {
        vec!["cfg(unix)".to_owned()]
    };
    let mut items = Vec::new();
    for doc in schema::tables(kind).filter(|doc| doc.array == array && !doc.path.is_empty()) {
        let mut names = vec![String::new()];
        for (at, key) in doc.path.iter().enumerate() {
            let choices: Vec<String> = match *key {
                "*" if doc.path[..at] == ["target"] => {
                    conditions.iter().map(|condition| format!("'{condition}'")).collect()
                }
                "*" => {
                    match schema::table(kind, &owned(&doc.path[..at])).map(|parent| &parent.keys) {
                        Some(Keys::Fixed(keys)) => {
                            keys.iter().map(|key| key.name.to_owned()).collect()
                        }
                        _ => Vec::new(),
                    }
                }
                key => vec![key.to_owned()],
            };
            let dot = if at == 0 { "" } else { "." };
            names = names
                .iter()
                .flat_map(|name| choices.iter().map(move |choice| format!("{name}{dot}{choice}")))
                .collect();
        }
        items.extend(names.into_iter().map(|name| table_item(doc, name, replace)));
    }
    items
}

fn owned(keys: &[&str]) -> Vec<String> {
    keys.iter().map(|key| (*key).to_owned()).collect()
}

fn table_item(doc: &TableDoc, name: String, replace: &Range<usize>) -> Item {
    Item {
        insert: name.clone(),
        label: name,
        kind: ItemKind::Table,
        detail: doc.name(),
        documentation: doc.about.to_owned(),
        replace: replace.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(kind: FileKind, text_with_cursor: &str) -> Vec<String> {
        let offset = text_with_cursor.find('|').unwrap_or(text_with_cursor.len());
        let text = text_with_cursor.replacen('|', "", 1);
        complete(kind, &text, offset).into_iter().map(|item| item.label).collect()
    }

    #[test]
    fn tables_keys_and_values_are_offered_where_they_belong() {
        let tables = labels(FileKind::Manifest, "[|");
        for table in ["package", "build.cmake", "profile.release", "target.'cfg(unix)'.exports"] {
            assert!(tables.contains(&table.to_owned()), "{table}: {tables:?}");
        }
        assert!(!tables.iter().any(|table| table.contains('*') || table == "bin"), "{tables:?}");
        assert_eq!(labels(FileKind::Manifest, "[[|"), ["bin", "test"]);
        let targets = labels(FileKind::Manifest, "[target.|");
        assert!(targets.contains(&"target.'cfg(os = \"macos\")'.build".to_owned()), "{targets:?}");

        let keys = labels(FileKind::Manifest, "[package]\nname = \"a\"\n|");
        assert_eq!(
            keys,
            ["version", "cxx-std", "c-std", "description", "license", "upstream-version"]
        );
        assert_eq!(
            labels(FileKind::Manifest, "[dependencies]\nfmt = { git = \"u\", |"),
            ["version", "registry", "path", "tag", "rev", "branch", "url", "sha256"]
        );
        assert!(labels(FileKind::Manifest, "[dependencies]\n|").is_empty());
        assert!(labels(FileKind::Manifest, "|").is_empty());

        assert_eq!(labels(FileKind::Manifest, "[build]\nsystem = |"), ["\"native\"", "\"cmake\""]);
        assert_eq!(
            labels(FileKind::Manifest, "[profile.dev]\nopt-level = |"),
            ["0", "1", "2", "3", "\"s\""]
        );
        assert_eq!(labels(FileKind::Manifest, "[profile.dev]\nopt-level = \"|"), ["\"s\""]);
        let std = labels(FileKind::Manifest, "[package]\nc-std = \"|");
        assert_eq!(std.first().map(String::as_str), Some("\"90\""));
        assert!(labels(FileKind::Manifest, "[build]\nflags = [\"|").is_empty());

        assert_eq!(
            labels(FileKind::Settings, "[http]\n|"),
            ["proxy", "ca-bundle", "timeout-seconds"]
        );
        assert_eq!(
            labels(FileKind::Credentials, "[registries.corp]\n|"),
            ["token", "username", "password", "index"]
        );
        assert_eq!(labels(FileKind::Settings, "[|"), ["registries", "mirrors", "http"]);
    }

    #[test]
    fn a_quoted_value_replaces_what_is_typed_inside_the_quotes() {
        let text = "[profile.release]\nlink = \"st\"\n";
        let offset = text.find("st\"").unwrap() + 2;
        let items = complete(FileKind::Manifest, text, offset);
        let item = items.iter().find(|item| item.label == "\"static\"").unwrap();
        assert_eq!((item.insert.as_str(), &text[item.replace.clone()]), ("static", "st"));
    }
}
