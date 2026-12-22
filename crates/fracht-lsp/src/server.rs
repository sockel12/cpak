//! The session with the editor: one message at a time, in the order they
//! come. Every answer is computed from the editor's text of the document;
//! the disk is read only for the package checks on open and save and to
//! find the manifest a `path` dependency points to.

use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use fracht_core::brand;
use fracht_core::manifest::Manifest;
use fracht_ops::fsx;
use serde_json::{Value, json};

use crate::complete::{self, ItemKind};
use crate::diagnose::{self, Located, Problem};
use crate::hover;
use crate::kind::{self, FileKind};
use crate::package;
use crate::protocol::{self, FramingError};
use crate::symbols::{self, Symbol, SymbolKind, Target};
use crate::text::{Encoding, Lines, Position};
use crate::uri;

/// How a session ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// `exit` after `shutdown`, as the protocol wants it.
    Exit,
    ExitWithoutShutdown,
    /// The client closed the connection or stopped reading without `exit`.
    ClientGone,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Starting,
    Running,
    ShutDown,
}

struct Document {
    path: PathBuf,
    kind: FileKind,
    text: String,
    version: Option<i64>,
    on_disk: Vec<Located>,
}

pub struct Server<W> {
    output: W,
    home: Option<PathBuf>,
    encoding: Encoding,
    state: State,
    documents: BTreeMap<String, Document>,
}

enum Flow {
    Continue,
    End(Ending),
}

/// Serves until the client ends the session. `home` is the fracht home
/// directory, whose `config.toml` and `credentials.toml` are served.
pub fn serve(
    mut input: impl BufRead,
    output: impl Write,
    home: Option<PathBuf>,
) -> Result<Ending, FramingError> {
    let home = home.map(|home| home.canonicalize().unwrap_or(home));
    let mut server = Server {
        output,
        home,
        encoding: Encoding::Utf16,
        state: State::Starting,
        documents: BTreeMap::new(),
    };
    loop {
        let Some(body) = protocol::read(&mut input)? else { return Ok(Ending::ClientGone) };
        let flow = match serde_json::from_slice::<Value>(&body) {
            Ok(message) => server.handle(&message),
            Err(error) => {
                let message = format!("the message is not JSON: {error}");
                server.send(&protocol::error(&Value::Null, protocol::PARSE_ERROR, &message))
            }
        };
        match flow {
            Ok(Flow::Continue) => {}
            Ok(Flow::End(ending)) => return Ok(ending),
            Err(_) => return Ok(Ending::ClientGone),
        }
    }
}

impl<W: Write> Server<W> {
    fn send(&mut self, message: &Value) -> io::Result<Flow> {
        protocol::write(&mut self.output, message)?;
        Ok(Flow::Continue)
    }

    fn handle(&mut self, message: &Value) -> io::Result<Flow> {
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            return Ok(Flow::Continue);
        };
        let params = message.get("params").unwrap_or(&Value::Null);
        match message.get("id") {
            Some(id) => self.request(id, method, params),
            None => self.notification(method, params),
        }
    }

    fn request(&mut self, id: &Value, method: &str, params: &Value) -> io::Result<Flow> {
        let refused = match (self.state, method) {
            (State::Starting, "initialize") => None,
            (State::Starting, _) => {
                Some((protocol::SERVER_NOT_INITIALIZED, "the server is not initialized"))
            }
            (State::Running, "initialize") => {
                Some((protocol::INVALID_REQUEST, "the server is already initialized"))
            }
            (State::ShutDown, _) => Some((protocol::INVALID_REQUEST, "the server is shut down")),
            (State::Running, _) => None,
        };
        if let Some((code, message)) = refused {
            return self.send(&protocol::error(id, code, message));
        }
        let result = match method {
            "initialize" => Some(self.initialize(params)),
            "shutdown" => {
                self.state = State::ShutDown;
                Some(Value::Null)
            }
            "textDocument/completion" => self.at_position(params, |server, document, offset| {
                server.completion(document, offset)
            }),
            "textDocument/hover" => {
                self.at_position(params, |server, document, offset| server.hover(document, offset))
            }
            "textDocument/definition" => self.at_position(params, |server, document, offset| {
                server.definition(document, offset)
            }),
            "textDocument/documentSymbol" => {
                self.in_document(params, |server, document| server.symbols(document))
            }
            "textDocument/documentLink" => {
                self.in_document(params, |server, document| server.links(document))
            }
            _ => {
                return self.send(&protocol::error(
                    id,
                    protocol::METHOD_NOT_FOUND,
                    &format!("unknown method `{method}`"),
                ));
            }
        };
        match result {
            Some(result) => self.send(&protocol::response(id, result)),
            None => self.send(&protocol::error(
                id,
                protocol::INVALID_PARAMS,
                &format!("invalid parameters for `{method}`"),
            )),
        }
    }

    fn notification(&mut self, method: &str, params: &Value) -> io::Result<Flow> {
        match (self.state, method) {
            (State::ShutDown, "exit") => return Ok(Flow::End(Ending::Exit)),
            (_, "exit") => return Ok(Flow::End(Ending::ExitWithoutShutdown)),
            (State::Running, _) => {}
            _ => return Ok(Flow::Continue),
        }
        let Some(uri) = document_uri(params) else { return Ok(Flow::Continue) };
        match method {
            "textDocument/didOpen" => {
                let Some(path) = uri::to_path(&uri) else { return Ok(Flow::Continue) };
                let Some(kind) = self.kind_of(&path) else { return Ok(Flow::Continue) };
                let document = &params["textDocument"];
                let text = document["text"].as_str().unwrap_or_default().to_owned();
                let version = document["version"].as_i64();
                let on_disk = Vec::new();
                self.documents.insert(uri.clone(), Document { path, kind, text, version, on_disk });
                self.check_on_disk(&uri);
                self.publish(&uri)
            }
            "textDocument/didChange" => {
                let encoding = self.encoding;
                let Some(document) = self.documents.get_mut(&uri) else {
                    return Ok(Flow::Continue);
                };
                for change in params["contentChanges"].as_array().into_iter().flatten() {
                    apply(&mut document.text, change, encoding);
                }
                document.version = params["textDocument"]["version"].as_i64();
                self.publish(&uri)
            }
            "textDocument/didSave" => {
                self.check_on_disk(&uri);
                self.publish(&uri)
            }
            "textDocument/didClose" => {
                if self.documents.remove(&uri).is_none() {
                    return Ok(Flow::Continue);
                }
                let params = json!({ "uri": uri, "diagnostics": [] });
                self.send(&protocol::notification("textDocument/publishDiagnostics", params))
            }
            _ => Ok(Flow::Continue),
        }
    }

    fn initialize(&mut self, params: &Value) -> Value {
        let offered = &params["capabilities"]["general"]["positionEncodings"];
        let utf8 = offered.as_array().into_iter().flatten().any(|encoding| encoding == "utf-8");
        self.encoding = if utf8 { Encoding::Utf8 } else { Encoding::Utf16 };
        self.state = State::Running;
        json!({
            "capabilities": {
                "positionEncoding": self.encoding.name(),
                "textDocumentSync": { "openClose": true, "change": 2, "save": { "includeText": false } },
                "completionProvider": { "triggerCharacters": ["[", ".", "\"", "=", "{", ","] },
                "hoverProvider": true,
                "documentSymbolProvider": true,
                "definitionProvider": true,
                "documentLinkProvider": { "resolveProvider": false },
            },
            "serverInfo": { "name": brand::TOOL_NAME, "version": brand::version() },
        })
    }

    fn kind_of(&self, path: &Path) -> Option<FileKind> {
        let home = self.home.as_deref();
        kind::kind_of(path, home).or_else(|| kind::kind_of(&path.canonicalize().ok()?, home))
    }

    fn check_on_disk(&mut self, uri: &str) {
        let Some(document) = self.documents.get_mut(uri) else { return };
        if document.kind == FileKind::Manifest {
            let mut found: Vec<Located> = package::check(&document.path).into_iter().collect();
            found.extend(package::check_path_dependencies(&document.path));
            document.on_disk = found;
        }
    }

    /// The problem of the text if it has one, as `fracht build` stops
    /// there; otherwise those found on disk, placed in the current text.
    fn publish(&mut self, uri: &str) -> io::Result<Flow> {
        let Some(document) = self.documents.get(uri) else { return Ok(Flow::Continue) };
        let text = &document.text;
        let problems: Vec<Problem> = match diagnose::check_file(document.kind, text, &document.path)
        {
            Some(problem) => vec![problem],
            None => document
                .on_disk
                .iter()
                .map(|found| diagnose::placed(text, found.message.clone(), &found.places))
                .collect(),
        };
        let lines = Lines::new(text);
        let diagnostics: Vec<Value> = problems
            .iter()
            .map(|problem| {
                json!({
                    "range": range(&lines, &problem.span, self.encoding),
                    "severity": 1,
                    "source": brand::TOOL_NAME,
                    "message": problem.message,
                })
            })
            .collect();
        let mut params = json!({ "uri": uri, "diagnostics": diagnostics });
        if let Some(version) = document.version {
            params["version"] = json!(version);
        }
        self.send(&protocol::notification("textDocument/publishDiagnostics", params))
    }

    fn in_document(
        &self,
        params: &Value,
        answer: impl Fn(&Self, &Document) -> Value,
    ) -> Option<Value> {
        let uri = document_uri(params)?;
        Some(self.documents.get(&uri).map_or(Value::Null, |document| answer(self, document)))
    }

    fn at_position(
        &self,
        params: &Value,
        answer: impl Fn(&Self, &Document, usize) -> Value,
    ) -> Option<Value> {
        let uri = document_uri(params)?;
        let position = &params["position"];
        let line = u32::try_from(position["line"].as_u64()?).ok()?;
        let character = u32::try_from(position["character"].as_u64()?).ok()?;
        let Some(document) = self.documents.get(&uri) else { return Some(Value::Null) };
        let offset = Lines::new(&document.text).offset(Position { line, character }, self.encoding);
        Some(answer(self, document, offset))
    }

    fn completion(&self, document: &Document, offset: usize) -> Value {
        let lines = Lines::new(&document.text);
        let items = complete::complete(document.kind, &document.text, offset);
        let items: Vec<Value> = items
            .into_iter()
            .map(|item| {
                let kind = match item.kind {
                    ItemKind::Table => 9,
                    ItemKind::Key => 10,
                    ItemKind::Value => 12,
                };
                json!({
                    "label": item.label,
                    "kind": kind,
                    "detail": item.detail,
                    "documentation": { "kind": "markdown", "value": item.documentation },
                    "filterText": item.insert.trim_start(),
                    "textEdit": { "range": range(&lines, &item.replace, self.encoding), "newText": item.insert },
                })
            })
            .collect();
        json!(items)
    }

    fn hover(&self, document: &Document, offset: usize) -> Value {
        let read = |dir: &str| {
            let text =
                fsx::read_small_text(&manifest_of(&document.path, dir)?, fsx::Small::MANIFEST)
                    .ok()?;
            let package = Manifest::parse(&text).ok()?.package;
            Some((package.name.to_string(), package.version.to_string()))
        };
        let Some(found) = hover::hover(document.kind, &document.text, offset, &read) else {
            return Value::Null;
        };
        let lines = Lines::new(&document.text);
        json!({
            "contents": { "kind": "markdown", "value": found.markdown },
            "range": range(&lines, &found.span, self.encoding),
        })
    }

    fn definition(&self, document: &Document, offset: usize) -> Value {
        let links = symbols::links(document.kind, &document.text);
        let link = links.iter().find(|link| link.span.start <= offset && offset <= link.span.end);
        let Some(Target::Package(dir)) = link.map(|link| &link.target) else { return Value::Null };
        match manifest_of(&document.path, dir) {
            Some(path) => json!({
                "uri": uri::from_path(&path),
                "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
            }),
            None => Value::Null,
        }
    }

    fn links(&self, document: &Document) -> Value {
        let lines = Lines::new(&document.text);
        let links = symbols::links(document.kind, &document.text).into_iter().filter_map(|link| {
            let target = match &link.target {
                Target::Package(dir) => uri::from_path(&manifest_of(&document.path, dir)?),
                Target::Web(url) => url.clone(),
            };
            Some(json!({ "range": range(&lines, &link.span, self.encoding), "target": target }))
        });
        json!(links.collect::<Vec<_>>())
    }

    fn symbols(&self, document: &Document) -> Value {
        let lines = Lines::new(&document.text);
        json!(
            symbols::symbols(&document.text)
                .iter()
                .map(|symbol| self.symbol(&lines, symbol))
                .collect::<Vec<_>>()
        )
    }

    fn symbol(&self, lines: &Lines<'_>, symbol: &Symbol) -> Value {
        let kind = match symbol.kind {
            SymbolKind::Table => 3,
            SymbolKind::Array => 18,
            SymbolKind::Element => 19,
            SymbolKind::Key => 7,
        };
        let children: Vec<Value> =
            symbol.children.iter().map(|child| self.symbol(lines, child)).collect();
        json!({
            "name": symbol.name,
            "kind": kind,
            "range": range(lines, &symbol.span, self.encoding),
            "selectionRange": range(lines, &symbol.selection, self.encoding),
            "children": children,
        })
    }
}

/// The manifest of the package in `dir`, relative to the manifest at `from`, if it exists.
fn manifest_of(from: &Path, dir: &str) -> Option<PathBuf> {
    let manifest = from.parent()?.join(dir).join(brand::MANIFEST_FILE);
    manifest.canonicalize().ok().filter(|path| path.is_file())
}

fn document_uri(params: &Value) -> Option<String> {
    params.get("textDocument")?.get("uri")?.as_str().map(str::to_owned)
}

fn range(lines: &Lines<'_>, span: &std::ops::Range<usize>, encoding: Encoding) -> Value {
    let (start, end) = lines.range(span, encoding);
    json!({
        "start": { "line": start.line, "character": start.character },
        "end": { "line": end.line, "character": end.character },
    })
}

/// A change with a range replaces that range; one without replaces the text.
fn apply(text: &mut String, change: &Value, encoding: Encoding) {
    let Some(new) = change["text"].as_str() else { return };
    let position = |at: &Value| {
        let line = u32::try_from(at["line"].as_u64()?).ok()?;
        let character = u32::try_from(at["character"].as_u64()?).ok()?;
        Some(Position { line, character })
    };
    let range = &change["range"];
    match (position(&range["start"]), position(&range["end"])) {
        (Some(start), Some(end)) => {
            let lines = Lines::new(text);
            let start = lines.offset(start, encoding);
            let end = lines.offset(end, encoding).max(start);
            text.replace_range(start..end, new);
        }
        _ => new.clone_into(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(start: (u32, u32), end: (u32, u32), text: &str) -> Value {
        json!({
            "range": {
                "start": { "line": start.0, "character": start.1 },
                "end": { "line": end.0, "character": end.1 },
            },
            "text": text,
        })
    }

    fn applied(text: &str, changes: &[Value], encoding: Encoding) -> String {
        let mut text = text.to_owned();
        for change in changes {
            apply(&mut text, change, encoding);
        }
        text
    }

    fn utf16(text: &str, changes: &[Value]) -> String {
        applied(text, changes, Encoding::Utf16)
    }

    #[test]
    fn a_range_is_replaced_inside_a_line() {
        assert_eq!(utf16("name = \"a\"\n", &[edit((0, 8), (0, 9), "bc")]), "name = \"bc\"\n");
        assert_eq!(utf16("ab\n", &[edit((0, 1), (0, 1), "x")]), "axb\n");
        assert_eq!(utf16("abc\n", &[edit((0, 1), (0, 2), "")]), "ac\n");
    }

    #[test]
    fn characters_count_in_utf16_units_unless_utf8_was_agreed() {
        let text = "a = \"ä😀x\"\n";
        let change = edit((0, 8), (0, 9), "y");
        assert_eq!(utf16(text, &[change]), "a = \"ä😀y\"\n");
        let change = edit((0, 11), (0, 12), "y");
        assert_eq!(applied(text, &[change], Encoding::Utf8), "a = \"ä😀y\"\n");
        assert_eq!(utf16("😀\n", &[edit((0, 2), (0, 2), "z")]), "😀z\n");
    }

    #[test]
    fn an_edit_may_span_lines() {
        let text = "[a]\nx = 1\n[b]\ny = 2\n";
        assert_eq!(utf16(text, &[edit((0, 2), (3, 1), "")]), "[a = 2\n");
        assert_eq!(utf16(text, &[edit((1, 0), (2, 0), "")]), "[a]\n[b]\ny = 2\n");
        assert_eq!(utf16("a\nb\n", &[edit((0, 1), (0, 1), "\nz")]), "a\nz\nb\n");
    }

    #[test]
    fn carriage_returns_stay_where_they_are() {
        let text = "a = 1\r\nb = 2\r\n";
        assert_eq!(utf16(text, &[edit((0, 5), (0, 5), "0")]), "a = 10\r\nb = 2\r\n");
        assert_eq!(utf16(text, &[edit((1, 4), (1, 5), "3")]), "a = 1\r\nb = 3\r\n");
        assert_eq!(utf16(text, &[edit((0, 5), (1, 0), "")]), "a = 1b = 2\r\n");
        assert_eq!(utf16(text, &[edit((0, 99), (0, 99), "0")]), "a = 10\r\nb = 2\r\n");
        assert_eq!(utf16(text, &[edit((1, 5), (2, 0), "\r\nc")]), "a = 1\r\nb = 2\r\nc");
    }

    #[test]
    fn an_edit_at_the_very_end_appends() {
        assert_eq!(utf16("a\n", &[edit((1, 0), (1, 0), "b\n")]), "a\nb\n");
        assert_eq!(utf16("a", &[edit((0, 1), (0, 1), "b")]), "ab");
        assert_eq!(utf16("a\n", &[edit((5, 5), (9, 9), "b")]), "a\nb");
        assert_eq!(utf16("", &[edit((0, 0), (0, 0), "x")]), "x");
    }

    #[test]
    fn changes_in_one_notification_apply_in_order() {
        let changes =
            [edit((0, 0), (0, 1), "abc"), edit((0, 3), (0, 3), "!"), edit((0, 0), (0, 0), ">")];
        assert_eq!(utf16("x\n", &changes), ">abc!\n");
    }

    #[test]
    fn a_change_without_a_range_replaces_the_text_after_incremental_ones() {
        let changes = [
            edit((0, 0), (0, 1), "abc"),
            json!({ "text": "[package]\n" }),
            edit((0, 1), (0, 8), "x"),
        ];
        assert_eq!(utf16("x\n", &changes), "[x]\n");
    }
}
