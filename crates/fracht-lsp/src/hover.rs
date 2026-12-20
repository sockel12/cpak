//! What a key or table means, in a sentence or two, with a link to the
//! reference. Values are never repeated, as `credentials.toml` holds secrets.

use std::ops::Range;

use crate::context::{self, Context};
use crate::kind::FileKind;
use crate::schema::{self, KeyDoc, Keys, TableDoc, Values};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hover {
    pub markdown: String,
    pub span: Range<usize>,
}

pub fn hover(kind: FileKind, text: &str, offset: usize) -> Option<Hover> {
    let line_start = text[..offset.min(text.len())].rfind('\n').map_or(0, |at| at + 1);
    let line_end = text[line_start..].find('\n').map_or(text.len(), |at| line_start + at);
    let line = &text[line_start..line_end];
    if let Some(header) = context::header(line) {
        let at = offset - line_start;
        let index = header.spans.iter().position(|span| span.start <= at && at <= span.end)?;
        let doc = schema::table(kind, &header.path[..=index])?;
        let span = header.spans[index].start + line_start..header.spans[index].end + line_start;
        return Some(Hover { markdown: about_table(doc), span });
    }
    let word = word_at(text, offset)?;
    let (table, key) = match context::at(text, word.end) {
        Context::Key { table, .. } => (table, text[word.clone()].to_owned()),
        Context::Value { table, key, .. } => (table, key),
        Context::Header { .. } | Context::Nothing => return None,
    };
    let doc = schema::table(kind, &table)?;
    let key = doc.key(&key)?;
    Some(Hover { markdown: about_key(doc, key), span: word })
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
        hover(kind, &text, offset).map(|found| (found.markdown, text[found.span].to_owned()))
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
        assert_eq!(hover_at(FileKind::Manifest, "[dependencies]\nf|mt = \"1\"\n"), None);
    }

    #[test]
    fn a_credential_is_explained_without_its_value() {
        let text = "[registries.corp]\ntoken = \"SECRET|-TOKEN\"\n";
        let (markdown, _) = hover_at(FileKind::Credentials, text).unwrap();
        assert!(markdown.starts_with("`token` in `[registries.…]`"), "{markdown}");
        assert!(!markdown.contains("SECRET"), "{markdown}");
    }
}
