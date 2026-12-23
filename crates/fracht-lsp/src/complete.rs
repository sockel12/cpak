//! Completion of table names, keys and values from fixed sets.

use std::collections::HashSet;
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

const FEATURE: &str = "feature of this package";

pub fn complete(kind: FileKind, text: &str, offset: usize) -> Vec<Item> {
    match context::at(text, offset) {
        Context::Header { array, before, typed, last } => {
            let items = headers(kind, array, &before, last, &typed);
            unique_headers(text, array, items)
        }
        Context::Condition { typed, quote, closing } => {
            if let Some(word) = feature_value(&text[typed.start..offset]) {
                let after = &text[offset..typed.end];
                let rest = after.len() - after.trim_start_matches(is_feature_char).len();
                let replace = offset - word..offset + rest;
                return feature_items(text, &replace);
            }
            let mut conditions = schema::conditions();
            let declared = declared_features(text);
            conditions.extend(declared.iter().map(|name| format!("cfg(feature = \"{name}\")")));
            let items = conditions.into_iter().map(|condition| {
                let escaped =
                    if quote == '"' { condition.replace('"', "\\\"") } else { condition.clone() };
                Item {
                    insert: closing
                        .map_or(escaped.clone(), |closing| format!("{escaped}{closing}")),
                    label: condition,
                    kind: ItemKind::Value,
                    detail: "condition of [target.'cfg(…)']".to_owned(),
                    documentation: String::new(),
                    replace: typed.clone(),
                }
            });
            unique_headers(text, false, items.collect())
        }
        Context::Key { table, typed, mut present } => {
            let Some(doc) = schema::table(kind, &table).filter(|_| !table.is_empty()) else {
                return Vec::new();
            };
            let Keys::Fixed(keys) = doc.keys else { return Vec::new() };
            let line_start = text[..typed.start].rfind('\n').map_or(0, |at| at + 1);
            for header in context::headers(text, line_start) {
                if header.path.len() > table.len() && header.path.starts_with(&table) {
                    present.push(header.path[table.len()..].to_vec());
                }
            }
            let taken =
                |name: &str| present.iter().any(|keys| keys.first().is_some_and(|key| key == name));
            keys.iter()
                .filter(|key| !taken(key.name))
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
        Context::Value { table, typed, quoted, closing, .. }
            if kind == FileKind::Manifest && table == ["features"] =>
        {
            let line_start = text[..typed.start].rfind('\n').map_or(0, |at| at + 1);
            let line = context::keys_set(&text[line_start..typed.start], usize::MAX);
            let own = line.into_iter().next().and_then(|keys| keys.into_iter().next());
            let closing = closing.map(String::from).unwrap_or_default();
            let names =
                declared_features(text).into_iter().filter(|name| Some(name) != own.as_ref());
            let optional = optional_dependencies(text, line_start);
            names
                .chain(optional.into_iter().map(|name| format!("dep:{name}")))
                .map(|name| Item {
                    insert: if quoted {
                        format!("{name}{closing}")
                    } else {
                        spaced(text, &typed, &format!("\"{name}\""))
                    },
                    label: format!("\"{name}\""),
                    kind: ItemKind::Value,
                    detail: FEATURE.to_owned(),
                    documentation: String::new(),
                    replace: typed.clone(),
                })
                .collect()
        }
        Context::Value { table, key, typed, quoted, closing } => {
            let Some(doc) = schema::table(kind, &table) else { return Vec::new() };
            let Some(key) = doc.key(&key) else { return Vec::new() };
            let literals = key.values.literals().into_iter();
            let literals = literals.filter(|literal| !quoted || literal.starts_with('"'));
            literals
                .map(|literal| Item {
                    insert: if quoted {
                        let inner = literal.trim_matches('"');
                        closing.map_or(inner.to_owned(), |closing| format!("{inner}{closing}"))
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

fn is_feature_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

/// The length of the feature name typed at the end of `before`, if it is the
/// value of `feature = "…"` in a condition.
fn feature_value(before: &str) -> Option<usize> {
    let word = before.len() - before.trim_end_matches(is_feature_char).len();
    let rest = before[..before.len() - word].strip_suffix('"')?;
    let rest = rest.strip_suffix('\\').unwrap_or(rest);
    let rest = rest.trim_end().strip_suffix('=')?.trim_end().strip_suffix("feature")?;
    rest.chars().next_back().is_none_or(|c| !is_feature_char(c)).then_some(word)
}

/// The features the file declares under `[features]`, sorted.
fn declared_features(text: &str) -> Vec<String> {
    let mut names: Vec<String> = context::keys_set(text, usize::MAX)
        .into_iter()
        .filter_map(|keys| match keys.as_slice() {
            [table, name] if table == "features" => Some(name.clone()),
            _ => None,
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The optional dependencies, as far as the manifest without the line at
/// `except`, the one being typed, reads.
fn optional_dependencies(text: &str, except: usize) -> Vec<String> {
    let end = text[except..].find('\n').map_or(text.len(), |at| except + at + 1);
    let rest = format!("{}{}", &text[..except], &text[end..]);
    let Ok(root) = rest.parse::<toml::Table>() else { return Vec::new() };
    let Some(dependencies) = root.get("dependencies").and_then(toml::Value::as_table) else {
        return Vec::new();
    };
    let optional =
        |value: &toml::Value| value.get("optional").and_then(toml::Value::as_bool).unwrap_or(false);
    dependencies.iter().filter(|(_, value)| optional(value)).map(|(name, _)| name.clone()).collect()
}

fn feature_items(text: &str, replace: &Range<usize>) -> Vec<Item> {
    declared_features(text)
        .into_iter()
        .map(|name| Item {
            label: name.clone(),
            kind: ItemKind::Value,
            detail: FEATURE.to_owned(),
            documentation: String::new(),
            insert: name,
            replace: replace.clone(),
        })
        .collect()
}

/// A space after `=`, `{` or `,`, where completion was asked for right after typing it.
fn spaced(text: &str, typed: &Range<usize>, insert: &str) -> String {
    match text[..typed.start].chars().next_back() {
        Some('=' | '{' | ',') => format!(" {insert}"),
        _ => insert.to_owned(),
    }
}

/// Without the tables that the file defines already, by another header or
/// by a key, as a second definition is an error. Only an array of tables
/// may have several headers.
fn unique_headers(text: &str, array: bool, items: Vec<Item>) -> Vec<Item> {
    let Some(first) = items.first() else { return items };
    let line_start = text[..first.replace.start].rfind('\n').map_or(0, |at| at + 1);
    let line_end = text[line_start..].find('\n').map_or(text.len(), |at| line_start + at);
    let headers = context::headers(text, line_start);
    let keys = context::keys_set(text, line_start);
    let by_header: HashSet<&[String]> = headers
        .iter()
        .filter(|header| !array || !header.array)
        .map(|header| header.path.as_slice())
        .collect();
    let by_key: HashSet<&[String]> = keys.iter().map(Vec::as_slice).collect();
    let taken = |path: &[String]| {
        by_header.contains(path) || (0..=path.len()).any(|end| by_key.contains(&path[..end]))
    };
    items
        .into_iter()
        .filter(|item| {
            let line = format!(
                "{}{}{}",
                &text[line_start..item.replace.start],
                item.insert,
                &text[item.replace.end..line_end]
            );
            context::header(&line).is_none_or(|header| !taken(&header.path))
        })
        .collect()
}

/// The tables a header can open from the key at the cursor on: that key
/// alone if more keys follow it, else the key and every key a table below
/// it may have. A key of the user's choosing is filled in from the keys its
/// table describes, or for a target table with each condition once
/// `target.` is typed and with `cfg(unix)` before.
fn headers(
    kind: FileKind,
    array: bool,
    before: &[String],
    last: bool,
    replace: &Range<usize>,
) -> Vec<Item> {
    let conditions = if before.first().is_some_and(|first| first == "target") {
        schema::conditions()
    } else {
        vec!["cfg(unix)".to_owned()]
    };
    let mut items: Vec<Item> = Vec::new();
    let index = before.len();
    for doc in schema::tables(kind).filter(|doc| doc.array == array && doc.path.len() > index) {
        let leads_here = doc.path[..index]
            .iter()
            .zip(before)
            .all(|(described, written)| *described == "*" || described == written);
        if !leads_here {
            continue;
        }
        let end = if last { doc.path.len() } else { index + 1 };
        let mut names = vec![String::new()];
        for at in index..end {
            let choices: Vec<String> = match doc.path[at] {
                "*" if at == 1 && doc.path[0] == "target" => {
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
            let dot = if at == index { "" } else { "." };
            names = names
                .iter()
                .flat_map(|name| choices.iter().map(move |choice| format!("{name}{dot}{choice}")))
                .collect();
        }
        for name in names {
            if !items.iter().any(|item| item.label == name) {
                items.push(table_item(doc, name, replace));
            }
        }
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
        assert_eq!(
            labels(FileKind::Manifest, "[[|"),
            [
                "bundle.copy",
                "target.'cfg(unix)'.bundle.copy",
                "target.'cfg(unix)'.generate",
                "bin",
                "test",
                "generate"
            ]
        );
        let targets = labels(FileKind::Manifest, "[target.|");
        assert!(targets.contains(&"'cfg(os = \"macos\")'.build".to_owned()), "{targets:?}");

        let keys = labels(FileKind::Manifest, "[package]\nname = \"a\"\n|");
        assert_eq!(
            keys,
            [
                "version",
                "cxx-std",
                "c-std",
                "description",
                "license",
                "upstream-version",
                "library"
            ]
        );
        assert_eq!(
            labels(FileKind::Manifest, "[dependencies]\nfmt = { git = \"u\", |"),
            [
                "version",
                "registry",
                "path",
                "tag",
                "rev",
                "branch",
                "url",
                "sha256",
                "optional",
                "features",
                "default-features",
                "workspace"
            ]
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
    fn many_features_are_offered_in_a_condition_in_linear_time() {
        let mut text = String::from("[features]\n");
        for at in 0..30_000 {
            text.push_str(&format!("f{at} = []\n"));
        }
        text.push_str("[target.'cfg(unix)'.build]\n");
        let offset = text.len() - "unix)'.build]\n".len();
        let started = std::time::Instant::now();
        let items = complete(FileKind::Manifest, &text, offset);
        assert!(items.len() > 30_000, "{}", items.len());
        // About 1 s here; the quadratic search took 13 s.
        assert!(started.elapsed().as_secs() < 8, "{:?}", started.elapsed());
    }

    const FEATURES: &str = "[features]\ndefault = [\"tls\"]\ntls = []\nzip-std = []\n";

    #[test]
    fn declared_features_are_offered_in_conditions_and_feature_lists() {
        let inside = labels(
            FileKind::Manifest,
            &format!("{FEATURES}[target.'cfg(all(unix, feature = \"z|\"))'.build]\n"),
        );
        assert_eq!(inside, ["default", "tls", "zip-std"]);
        let escaped = labels(
            FileKind::Manifest,
            &format!("{FEATURES}[target.\"cfg(feature = \\\"t|\\\")\"]"),
        );
        assert_eq!(escaped, ["default", "tls", "zip-std"]);
        let conditions = labels(FileKind::Manifest, &format!("{FEATURES}[target.'|']\n"));
        assert!(conditions.contains(&"cfg(feature = \"zip-std\")".to_owned()), "{conditions:?}");
        assert!(conditions.contains(&"cfg(unix)".to_owned()), "{conditions:?}");

        assert_eq!(
            labels(FileKind::Manifest, &format!("{FEATURES}full = [\"tls\", |")),
            ["\"default\"", "\"tls\"", "\"zip-std\""]
        );
        assert_eq!(
            labels(FileKind::Manifest, "[features]\ntls = [\"|\"]\nzip = []\n"),
            ["\"zip\""]
        );
        let optional = "[dependencies]\nssl = { version = \"3\", optional = true }\nzip = \"1\"\n\
                        [dependencies.z]\nversion = \"1\"\noptional = true\n";
        assert_eq!(
            labels(FileKind::Manifest, &format!("{optional}[features]\ntls = [|\n")),
            ["\"dep:ssl\"", "\"dep:z\""]
        );
        let text = "[features]\ntls = []\nfull = [\"t\n";
        let items = complete(FileKind::Manifest, text, text.len() - 1);
        assert_eq!((items[0].insert.as_str(), &text[items[0].replace.clone()]), ("tls\"", "t"));
    }

    #[test]
    fn a_quoted_value_replaces_what_is_typed_inside_the_quotes() {
        let text = "[profile.release]\nlink = \"st\"\n";
        let offset = text.find("st\"").unwrap() + 2;
        let items = complete(FileKind::Manifest, text, offset);
        let item = items.iter().find(|item| item.label == "\"static\"").unwrap();
        assert_eq!((item.insert.as_str(), &text[item.replace.clone()]), ("static", "st"));
    }

    const VALID: &[(FileKind, &str)] = &[
        (
            FileKind::Manifest,
            "[package]\nname = \"hello\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\nlicense = \"MIT\"\n\n\
             [dependencies]\nzip = { path = \"../zip\", version = \"0.1\" }\nfmt = \"10\"\n\n\
             [dev-dependencies]\ngoogletest = \"1\"\n\n\
             [build]\nsystem = \"native\"\nflags = [\"-Wall\", \"-O2\"] # warnings\n\
             [build.test]\nflags = [\"-g\"]\n\
             [profile.release]\nopt-level = 3\ndebug = true\nlink = \"static\"\n\
             [features]\ndefault = [\"tls\"]\ntls = []\nfull = [\"tls\"]\n\
             [target.'cfg(unix)'.build]\nflags = [\"-pthread\"]\n\
             [target.'cfg(feature = \"tls\")'.build.test]\ndefines = [\"TLS\"]\n\
             [target.\"cfg(feature = \\\"tls\\\")\".build]\ndefines = [\"TLS_BUILD\"]\n\
             [target.\"cfg(os = \\\"macos\\\")\".exports]\nlink-flags = [\"-framework\", \"Cocoa\"]\n\
             [[bin]]\nname = \"tool\"\nsources = [\"tools/*.cpp\"]\n\
             [[test]]\nname = \"slow\"\nsources = [\"tests/slow/**\"]\n",
        ),
        (
            FileKind::Manifest,
            "[package]\nname = \"lib\"\nversion = \"1.0.0\"\n[dependencies.fmt]\ngit = \"https://e.example/f\"\n\
             tag = \"v1\"\n[build]\nsystem = \"cmake\"\n[build.cmake]\nminimum = \"3.5\"\n\
             options = { BUILD_TESTING = \"OFF\" }\n[profile.dev]\nopt-level = \"s\"\n\
             [source]\nurl = \"https://e.example/a.tar.gz\"\n",
        ),
        (
            FileKind::Settings,
            "[registries.company]\nindex = \"https://e.example/index\"\nauth = \"bearer\"\n\n\
             [mirrors]\n\"https://a.example/\" = \"https://b.example/\"\n[http]\ntimeout-seconds = 30\n",
        ),
        (FileKind::Credentials, "[registries.company]\ntoken = \"x\"\nusername = \"u\"\n"),
    ];

    /// The rule for every item offered in a file that parses: accepting it
    /// leaves a file that parses, wherever the cursor is on a line with text.
    #[test]
    fn accepting_an_item_in_a_valid_file_leaves_a_valid_file() {
        let mut offered = 0;
        for (kind, text) in VALID {
            assert!(text.parse::<toml::Table>().is_ok(), "{text}");
            for offset in (0..=text.len()).filter(|offset| text.is_char_boundary(*offset)) {
                let line_start = text[..offset].rfind('\n').map_or(0, |at| at + 1);
                let line_end = text[offset..].find('\n').map_or(text.len(), |at| offset + at);
                if text[line_start..line_end].trim().is_empty() {
                    continue;
                }
                for item in complete(*kind, text, offset) {
                    offered += 1;
                    let accepted = format!(
                        "{}{}{}",
                        &text[..item.replace.start],
                        item.insert,
                        &text[item.replace.end..]
                    );
                    if let Err(error) = accepted.parse::<toml::Table>() {
                        panic!(
                            "`{}` at {offset} ({:?}) breaks the file: {}\n{accepted}",
                            item.label,
                            &text[line_start..line_end],
                            error.message()
                        );
                    }
                }
            }
        }
        assert!(offered > 1000, "{offered} items were offered");
    }
}
