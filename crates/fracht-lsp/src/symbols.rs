//! The outline of a file, and the links in it: `path` dependencies to the
//! other package's manifest, and web addresses.

use std::borrow::Cow;
use std::ops::Range;

use toml::Spanned;
use toml::de::{DeTable, DeValue};

use crate::kind::FileKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolKind {
    Table,
    Array,
    Element,
    Key,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    pub span: Range<usize>,
    pub selection: Range<usize>,
    pub children: Vec<Symbol>,
}

/// Tables and keys, without values. Whatever of a half-typed file parses is shown.
pub fn symbols(text: &str) -> Vec<Symbol> {
    let (root, _) = DeTable::parse_recoverable(text);
    of_table(root.get_ref())
}

fn of_table(table: &DeTable<'_>) -> Vec<Symbol> {
    table.iter().map(|(key, value)| of_entry(key, value)).collect()
}

fn of_entry(key: &Spanned<Cow<'_, str>>, value: &Spanned<DeValue<'_>>) -> Symbol {
    let name = key.get_ref().to_string();
    let selection = key.span();
    let (kind, children) = match value.get_ref() {
        DeValue::Table(table) => (SymbolKind::Table, of_table(table)),
        DeValue::Array(array)
            if !array.is_empty() && array.iter().all(|item| item.get_ref().is_table()) =>
        {
            let elements = array.iter().enumerate().filter_map(|(index, item)| {
                let table = item.get_ref().as_table()?;
                let name = table
                    .iter()
                    .find(|(key, _)| key.get_ref() == "name")
                    .and_then(|(_, name)| name.get_ref().as_str())
                    .map_or_else(|| format!("#{}", index + 1), str::to_owned);
                let children = of_table(table);
                let span = covering(item.span(), &children);
                Some(Symbol {
                    name,
                    kind: SymbolKind::Element,
                    span,
                    selection: item.span(),
                    children,
                })
            });
            (SymbolKind::Array, elements.collect())
        }
        _ => (SymbolKind::Key, Vec::new()),
    };
    let own = selection.start.min(value.span().start)..selection.end.max(value.span().end);
    Symbol { name, kind, span: covering(own, &children), selection, children }
}

fn covering(span: Range<usize>, children: &[Symbol]) -> Range<usize> {
    children
        .iter()
        .fold(span, |span, child| span.start.min(child.span.start)..span.end.max(child.span.end))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// The directory of a `path` dependency, as written.
    Package(String),
    Web(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub span: Range<usize>,
    pub target: Target,
}

pub fn links(kind: FileKind, text: &str) -> Vec<Link> {
    let (root, _) = DeTable::parse_recoverable(text);
    let root = root.get_ref();
    let mut links = Vec::new();
    match kind {
        FileKind::Manifest => {
            for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
                for (_, dependency) in entries(root, section) {
                    let Some(table) = dependency.get_ref().as_table() else { continue };
                    for (key, value) in table {
                        let Some(text) = value.get_ref().as_str() else { continue };
                        let target = match key.get_ref().as_ref() {
                            "path" => Some(Target::Package(text.to_owned())),
                            "git" | "url" => web(text),
                            _ => None,
                        };
                        links.extend(target.map(|target| Link { span: value.span(), target }));
                    }
                }
            }
            links.extend(
                entries(root, "source")
                    .filter(|(key, _)| key.get_ref() == "url")
                    .filter_map(web_link),
            );
        }
        FileKind::Settings => {
            for (_, registry) in entries(root, "registries") {
                let Some(table) = registry.get_ref().as_table() else { continue };
                links.extend(
                    table.iter().filter(|(key, _)| key.get_ref() == "index").filter_map(web_link),
                );
            }
        }
        FileKind::Credentials => {}
    }
    links.sort_by_key(|link| link.span.start);
    links
}

type Entry<'a, 'i> = (&'a Spanned<Cow<'i, str>>, &'a Spanned<DeValue<'i>>);

fn entries<'a, 'i>(root: &'a DeTable<'i>, name: &str) -> impl Iterator<Item = Entry<'a, 'i>> {
    let table = root
        .iter()
        .find(|(key, _)| key.get_ref() == name)
        .and_then(|(_, value)| value.get_ref().as_table());
    table.into_iter().flat_map(|table| table.iter())
}

fn web_link((_, value): Entry<'_, '_>) -> Option<Link> {
    let target = web(value.get_ref().as_str()?)?;
    Some(Link { span: value.span(), target })
}

fn web(text: &str) -> Option<Target> {
    (text.starts_with("https://") || text.starts_with("http://"))
        .then(|| Target::Web(text.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outline_has_tables_keys_and_programs_but_no_values() {
        let text = "[package]\nname = \"app\"\n[build.cmake]\nminimum = \"3.5\"\n\
                    [[bin]]\nname = \"tool\"\nsources = [\"t/**\"]\n[[bin]]\nsources = []\n";
        let outline = symbols(text);
        let names: Vec<&str> = outline.iter().map(|symbol| symbol.name.as_str()).collect();
        assert_eq!(names, ["package", "build", "bin"]);
        assert_eq!(&text[outline[0].span.clone()], "[package]\nname = \"app\"");
        assert_eq!(&text[outline[0].selection.clone()], "package");
        let cmake = &outline[1].children[0];
        assert_eq!((cmake.name.as_str(), cmake.children[0].name.as_str()), ("cmake", "minimum"));
        let bins: Vec<&str> = outline[2].children.iter().map(|bin| bin.name.as_str()).collect();
        assert_eq!(bins, ["tool", "#2"]);
        assert_eq!(outline[2].children[0].kind, SymbolKind::Element);
        for symbol in &outline {
            assert!(
                symbol.span.start <= symbol.selection.start
                    && symbol.selection.end <= symbol.span.end
            );
        }
        let half_typed = symbols("[package]\nname = \"app\"\nver\n[build]\n");
        assert_eq!(half_typed.first().map(|symbol| symbol.name.as_str()), Some("package"));
    }

    #[test]
    fn path_dependencies_and_web_addresses_are_links() {
        let text = "[package]\nname = \"a\"\n[dependencies]\nlib = { path = \"../lib\" }\nfmt = \"10\"\n\
                    [dev-dependencies.g]\ngit = \"https://example.com/g.git\"\ntag = \"v1\"\n\
                    [dependencies.s]\ngit = \"git@example.com:s.git\"\nbranch = \"main\"\n";
        let found = links(FileKind::Manifest, text);
        let targets: Vec<(&str, &Target)> =
            found.iter().map(|link| (&text[link.span.clone()], &link.target)).collect();
        assert_eq!(
            targets,
            [
                ("\"../lib\"", &Target::Package("../lib".to_owned())),
                (
                    "\"https://example.com/g.git\"",
                    &Target::Web("https://example.com/g.git".to_owned())
                ),
            ]
        );
        let settings = "[registries.a]\nindex = \"https://r.example/index/\"\n[registries.b]\nindex = \"/srv/r\"\n";
        assert_eq!(links(FileKind::Settings, settings).len(), 1);
        assert!(
            links(FileKind::Credentials, "[registries.a]\nindex = \"https://r.example/\"\n")
                .is_empty()
        );
    }
}
