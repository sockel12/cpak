//! What a key or table means, in a sentence or two, with a link to the
//! reference. Values of the settings files are never repeated, as
//! `credentials.toml` holds secrets; a dependency of a manifest is described
//! by what it names.

use std::ops::Range;

use fracht_core::manifest::{Dependency, DependencySource, GitReference};
use fracht_core::settings::DEFAULT_REGISTRY;

use crate::context::{self, Context};
use crate::kind::FileKind;
use crate::schema::{self, KeyDoc, Keys, TableDoc, Values};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hover {
    pub markdown: String,
    pub span: Range<usize>,
}

/// The name and version of the package in a `path` dependency's directory, if its manifest reads.
pub type ReadPackage<'a> = &'a dyn Fn(&str) -> Option<(String, String)>;

pub fn hover(kind: FileKind, text: &str, offset: usize, read: ReadPackage<'_>) -> Option<Hover> {
    let line_start = text[..offset.min(text.len())].rfind('\n').map_or(0, |at| at + 1);
    let line_end = text[line_start..].find('\n').map_or(text.len(), |at| line_start + at);
    let line = &text[line_start..line_end];
    if let Some(header) = context::header(line) {
        let at = offset - line_start;
        let index = header.spans.iter().position(|span| span.start <= at && at <= span.end)?;
        let span = header.spans[index].start + line_start..header.spans[index].end + line_start;
        if let (FileKind::Manifest, [section, name]) = (kind, &header.path[..=index])
            && let Some(markdown) = about_dependency(text, section, name, read)
        {
            return Some(Hover { markdown, span });
        }
        let doc = schema::table(kind, &header.path[..=index])?;
        return Some(Hover { markdown: about_table(doc), span });
    }
    let word = word_at(text, offset)?;
    let (table, key) = match context::at(text, word.end) {
        Context::Key { table, .. } => {
            let name = text[word.clone()].to_owned();
            if let (FileKind::Manifest, [section]) = (kind, &table[..])
                && let Some(markdown) = about_dependency(text, section, &name, read)
            {
                return Some(Hover { markdown, span: word });
            }
            (table, name)
        }
        Context::Value { table, key, .. } => (table, key),
        Context::Header { .. } | Context::Condition { .. } | Context::Nothing => return None,
    };
    let doc = schema::table(kind, &table)?;
    let key = doc.key(&key)?;
    Some(Hover { markdown: about_key(doc, key), span: word })
}

/// What a dependency is, if `section` holds dependencies and the file parses.
fn about_dependency(
    text: &str,
    section: &str,
    name: &str,
    read: ReadPackage<'_>,
) -> Option<String> {
    if !["dependencies", "dev-dependencies", "build-dependencies"].contains(&section) {
        return None;
    }
    let root = text.parse::<toml::Table>().ok()?;
    let value = root.get(section)?.as_table()?.get(name)?.clone();
    let dependency: Dependency = value.try_into().ok()?;
    let versions = |req: &Option<fracht_core::version::VersionReq>| {
        req.as_ref().map_or(String::new(), |req| format!(", versions `{req}`"))
    };
    let what = match &dependency.source {
        DependencySource::Registry { req, registry } => format!(
            "From the registry `{}`, versions `{req}`.",
            registry.as_ref().map_or(DEFAULT_REGISTRY, |registry| registry.as_str())
        ),
        DependencySource::Path { path, req } => {
            let found = match read(path) {
                Some((name, version)) => format!("\n\nThere: `{name}` {version}."),
                None => "\n\nNo package there can be read.".to_owned(),
            };
            format!("The package in the directory `{path}`{}.{found}", versions(req))
        }
        DependencySource::Git { url, reference, req } => {
            let reference = match reference {
                GitReference::Tag(tag) => format!("tag `{tag}`"),
                GitReference::Rev(rev) => format!("commit `{rev}`"),
                GitReference::Branch(branch) => format!("branch `{branch}`"),
            };
            format!("From the git repository `{url}`, {reference}{}.", versions(req))
        }
        DependencySource::Url { url, .. } => {
            format!("From the archive `{url}`, checked by its SHA-256.")
        }
    };
    let doc = schema::table(FileKind::Manifest, &[section.to_owned()])?;
    Some(format!("`{name}` in `[{section}]`\n\n{what}\n\n[Reference]({})", doc.url()))
}

fn word_at(text: &str, offset: usize) -> Option<Range<usize>> {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let start = text[..offset].trim_end_matches(is_word).len();
    let end = offset + (text[offset..].len() - text[offset..].trim_start_matches(is_word).len());
    (start < end).then_some(start..end)
}

fn about_key(table: &TableDoc, key: &KeyDoc) -> String {
    let mut text = format!("`{}` in `{}`\n\n{}", key.name, table.name(), key.about);
    if !matches!(key.values, Values::Any) {
        let values: Vec<String> =
            key.values.literals().iter().map(|value| format!("`{value}`")).collect();
        text.push_str(&format!("\n\nValues: {}", values.join(", ")));
    }
    text.push_str(&format!("\n\n[Reference]({})", table.url()));
    text
}

fn about_table(table: &TableDoc) -> String {
    let keys = match table.keys {
        Keys::Fixed(keys) => {
            let keys: Vec<String> = keys.iter().map(|key| format!("`{}`", key.name)).collect();
            format!("Keys: {}", keys.join(", "))
        }
        Keys::Free(what) => format!("Each key is {what}."),
    };
    format!("`{}`\n\n{}\n\n{keys}\n\n[Reference]({})", table.name(), table.about, table.url())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hover_at(kind: FileKind, text_with_cursor: &str) -> Option<(String, String)> {
        let offset = text_with_cursor.find('|').unwrap_or(text_with_cursor.len());
        let text = text_with_cursor.replacen('|', "", 1);
        let read = |path: &str| (path == "../zip").then(|| ("zip".to_owned(), "0.1.0".to_owned()));
        hover(kind, &text, offset, &read).map(|found| (found.markdown, text[found.span].to_owned()))
    }

    #[test]
    fn keys_and_tables_are_explained_with_a_link() {
        let (markdown, word) =
            hover_at(FileKind::Manifest, "[package]\ncxx-s|td = \"17\"\n").unwrap();
        assert_eq!(word, "cxx-std");
        assert!(
            markdown.starts_with("`cxx-std` in `[package]`\n\nThe oldest C++ standard"),
            "{markdown}"
        );
        assert!(markdown.contains("`\"gnu17\"`"), "{markdown}");
        assert!(
            markdown
                .ends_with("(https://sockel12.github.io/fracht/reference/manifest.html#package)")
        );

        let (markdown, word) =
            hover_at(FileKind::Manifest, "[build]\nsystem = \"cm|ake\"\n").unwrap();
        assert_eq!(word, "cmake");
        assert!(markdown.starts_with("`system` in `[build]`"), "{markdown}");

        let (markdown, word) =
            hover_at(FileKind::Manifest, "[target.'cfg(unix)'.bu|ild]\n").unwrap();
        assert_eq!(word, "build");
        assert!(markdown.starts_with("`[target.….build]`\n\nAdds to `[build]`"), "{markdown}");
        assert!(markdown.contains("manifest.html#what-can-be-conditional"), "{markdown}");

        let (markdown, _) =
            hover_at(FileKind::Manifest, "[dependencies]\nfmt = { pa|th = \"../fmt\" }\n").unwrap();
        assert!(markdown.contains("specifying-dependencies.html#forms"), "{markdown}");
        assert_eq!(hover_at(FileKind::Manifest, "[dependencies]\nf|mt = \"1\n"), None);
    }

    #[test]
    fn a_dependency_is_described_by_what_it_names() {
        let manifest = "[package]\nname = \"a\"\nversion = \"1.0.0\"\n[dependencies]\n\
                        zip = { path = \"../zip\" }\nfmt = \"10\"\nlz = { path = \"../lz\", version = \"1\" }\n\
                        [dev-dependencies.gt]\ngit = \"https://e.example/gt\"\ntag = \"v1\"\n";
        for (at, word, expected) in [
            ("z|ip", "zip", "The package in the directory `../zip`.\n\nThere: `zip` 0.1.0."),
            ("f|mt", "fmt", "From the registry `default`, versions `^10`."),
            ("l|z", "lz", "`../lz`, versions `^1`.\n\nNo package there can be read."),
            (
                "[dev-dependencies.g|t]",
                "gt",
                "From the git repository `https://e.example/gt`, tag `v1`.",
            ),
        ] {
            let marked = manifest.replacen(&at.replace('|', ""), at, 1);
            let (markdown, span) = hover_at(FileKind::Manifest, &marked).unwrap();
            assert_eq!(span, word);
            assert!(markdown.contains(expected), "{at}: {markdown}");
            assert!(markdown.ends_with("#dependencies-and-dev-dependencies)"), "{markdown}");
        }
    }

    #[test]
    fn a_credential_is_explained_without_its_value() {
        let text = "[registries.corp]\ntoken = \"SECRET|-TOKEN\"\n";
        let (markdown, _) = hover_at(FileKind::Credentials, text).unwrap();
        assert!(markdown.starts_with("`token` in `[registries.…]`"), "{markdown}");
        assert!(!markdown.contains("SECRET"), "{markdown}");
    }
}
