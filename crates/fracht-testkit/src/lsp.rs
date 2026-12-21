//! Messages of the Language Server Protocol, for driving `fracht lsp`.

use serde_json::{Value, json};

/// The message with its `Content-Length` header.
pub fn frame(message: &Value) -> Vec<u8> {
    let body = message.to_string();
    format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
}

/// All of `messages`, framed one after the other.
pub fn input(messages: &[Value]) -> Vec<u8> {
    messages.iter().flat_map(frame).collect()
}

/// The messages in what the server wrote.
pub fn messages(output: &[u8]) -> Vec<Value> {
    const HEADER: &[u8] = b"Content-Length: ";
    let mut found = Vec::new();
    let mut rest = output;
    while rest.starts_with(HEADER) {
        let after = &rest[HEADER.len()..];
        let end = after.windows(4).position(|window| window == b"\r\n\r\n").expect("end of header");
        let length: usize =
            std::str::from_utf8(&after[..end]).expect("length").parse().expect("length");
        let body = &after[end + 4..end + 4 + length];
        found.push(serde_json::from_slice(body).expect("JSON body"));
        rest = &after[end + 4 + length..];
    }
    assert!(rest.is_empty(), "unframed output: {:?}", String::from_utf8_lossy(rest));
    found
}

pub fn request(id: u64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

pub fn notification(method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "method": method, "params": params })
}

pub fn initialize(id: u64) -> Value {
    request(id, "initialize", json!({ "processId": null, "rootUri": null, "capabilities": {} }))
}

pub fn initialized() -> Value {
    notification("initialized", json!({}))
}

pub fn open(uri: &str, text: &str) -> Value {
    let document = json!({ "uri": uri, "languageId": "fracht-toml", "version": 1, "text": text });
    notification("textDocument/didOpen", json!({ "textDocument": document }))
}

/// Replaces the whole text.
pub fn change(uri: &str, version: i64, text: &str) -> Value {
    notification(
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": uri, "version": version },
            "contentChanges": [{ "text": text }],
        }),
    )
}

/// `[(line, character); 2]`: where a change starts and ends.
pub type Range = [(u32, u32); 2];

/// Changes with ranges, `(start, end, text)` as `((line, character), (line, character), text)`,
/// or without one where the range is `None`, in one notification.
pub fn edit(uri: &str, version: i64, changes: &[(Option<Range>, &str)]) -> Value {
    let changes: Vec<Value> = changes
        .iter()
        .map(|(range, text)| match range {
            Some([start, end]) => json!({
                "range": {
                    "start": { "line": start.0, "character": start.1 },
                    "end": { "line": end.0, "character": end.1 },
                },
                "text": text,
            }),
            None => json!({ "text": text }),
        })
        .collect();
    notification(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": uri, "version": version }, "contentChanges": changes }),
    )
}

pub fn close(uri: &str) -> Value {
    notification("textDocument/didClose", json!({ "textDocument": { "uri": uri } }))
}

pub fn save(uri: &str) -> Value {
    notification("textDocument/didSave", json!({ "textDocument": { "uri": uri } }))
}

pub fn at(id: u64, method: &str, uri: &str, line: u32, character: u32) -> Value {
    request(
        id,
        method,
        json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": character },
        }),
    )
}

pub fn in_document(id: u64, method: &str, uri: &str) -> Value {
    request(id, method, json!({ "textDocument": { "uri": uri } }))
}

pub fn shutdown(id: u64) -> Value {
    request(id, "shutdown", Value::Null)
}

pub fn exit() -> Value {
    notification("exit", Value::Null)
}

/// The answer to the request `id`.
pub fn answer(messages: &[Value], id: u64) -> &Value {
    messages.iter().find(|message| message["id"] == id).expect("an answer to the request")
}

/// The diagnostics last published for `uri`.
pub fn diagnostics<'a>(messages: &'a [Value], uri: &str) -> &'a Vec<Value> {
    messages
        .iter()
        .rev()
        .filter(|message| message["method"] == "textDocument/publishDiagnostics")
        .find(|message| message["params"]["uri"] == uri)
        .and_then(|message| message["params"]["diagnostics"].as_array())
        .expect("diagnostics for the document")
}

/// A `file:` URI for a path made of plain characters.
pub fn file_uri(path: &std::path::Path) -> String {
    format!("file://{}", path.display())
}

/// `text` after an editor applied the `textEdit` of a completion item,
/// with positions counted in UTF-16 as the protocol does by default.
pub fn accept(text: &str, item: &Value) -> String {
    let edit = &item["textEdit"];
    let offset = |position: &Value| {
        let line = position["line"].as_u64().expect("a line") as usize;
        let character = position["character"].as_u64().expect("a character") as usize;
        let start: usize = text.split_inclusive('\n').take(line).map(str::len).sum();
        let mut units = 0;
        let rest = &text[start..];
        let within = rest.char_indices().find(|(_, c)| {
            let reached = units >= character || *c == '\n';
            units += c.len_utf16();
            reached
        });
        start + within.map_or(rest.len(), |(at, _)| at)
    };
    let (start, end) = (offset(&edit["range"]["start"]), offset(&edit["range"]["end"]));
    let new_text = edit["newText"].as_str().expect("the new text");
    format!("{}{new_text}{}", &text[..start], &text[end..])
}
