//! Where the cursor is in a file that may be half typed: in a table header,
//! at a key, or at a value, and in which table. It reads the cursor's line
//! and the header above it, so a mistake elsewhere in the file does not matter.

use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Context {
    /// After `[` or `[[`; `typed` is what follows it up to the cursor.
    Header {
        array: bool,
        typed: Range<usize>,
    },
    Key {
        table: Vec<String>,
        typed: Range<usize>,
        present: Vec<String>,
    },
    Value {
        table: Vec<String>,
        key: String,
        typed: Range<usize>,
        quoted: bool,
    },
    Nothing,
}

/// A header: its keys, whether it opens an element of an array of tables,
/// and the span of each key in the text it was read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub path: Vec<String>,
    pub array: bool,
    pub spans: Vec<Range<usize>>,
}

pub fn header(line: &str) -> Option<Header> {
    let indent = line.len() - line.trim_start().len();
    let trimmed = line.trim_start();
    let array = trimmed.starts_with("[[");
    let open = indent + if array { 2 } else { 1 };
    if !trimmed.starts_with('[') {
        return None;
    }
    let inner = &line[open..];
    let close = scan(inner).first_bracket_close?;
    let (path, spans) = dotted(&inner[..close])?;
    let spans = spans.into_iter().map(|span| span.start + open..span.end + open).collect();
    Some(Header { path, array, spans })
}

/// The keys of a dotted key, unquoted, with their spans; `None` if it is not one.
fn dotted(text: &str) -> Option<(Vec<String>, Vec<Range<usize>>)> {
    let mut keys = Vec::new();
    let mut spans = Vec::new();
    let mut start = 0;
    let mut quote = None;
    let mut parts = Vec::new();
    for (at, c) in text.char_indices() {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '.') => {
                parts.push(start..at);
                start = at + 1;
            }
            _ => {}
        }
    }
    if quote.is_some() {
        return None;
    }
    parts.push(start..text.len());
    for part in parts {
        let raw = &text[part.clone()];
        let lead = raw.len() - raw.trim_start().len();
        let word = raw.trim();
        let span = part.start + lead..part.start + lead + word.len();
        let key = if word.len() >= 2 && (word.starts_with('"') || word.starts_with('\'')) {
            word[1..word.len() - 1].to_owned()
        } else if !word.is_empty() && word.chars().all(is_bare) {
            word.to_owned()
        } else {
            return None;
        };
        keys.push(key);
        spans.push(span);
    }
    Some((keys, spans))
}

fn is_bare(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

fn is_value_char(c: char) -> bool {
    is_bare(c) || c == '.' || c == '+'
}

/// What a scan of text outside strings and comments found.
#[derive(Default)]
struct Scan {
    depth: i32,
    first_bracket_close: Option<usize>,
}

fn scan(text: &str) -> Scan {
    let mut result = Scan::default();
    let mut quote = None;
    let mut escaped = false;
    for (at, c) in text.char_indices() {
        match (quote, c) {
            (Some('"'), '\\') if !escaped => {
                escaped = true;
                continue;
            }
            (Some(open), c) if c == open && !escaped => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '#') => {
                let rest = &text[at..];
                let skip = rest.find('\n').unwrap_or(rest.len());
                return scan_after(result, &text[at + skip..], at + skip);
            }
            (None, '[' | '{') => result.depth += 1,
            (None, ']' | '}') => {
                if c == ']' && result.first_bracket_close.is_none() && result.depth == 0 {
                    result.first_bracket_close = Some(at);
                }
                result.depth -= 1;
            }
            _ => {}
        }
        escaped = false;
    }
    result
}

fn scan_after(before: Scan, rest: &str, offset: usize) -> Scan {
    let after = scan(rest);
    Scan {
        depth: before.depth + after.depth,
        first_bracket_close: before
            .first_bracket_close
            .or(after.first_bracket_close.map(|at| at + offset)),
    }
}

/// One level of brackets on the cursor's line: the line itself, an inline
/// table or an array.
struct Frame {
    path: Vec<String>,
    is_array: bool,
    key_start: usize,
    key: Option<Vec<String>>,
    present: Vec<String>,
}

impl Frame {
    fn new(path: Vec<String>, is_array: bool, key_start: usize) -> Self {
        Self { path, is_array, key_start, key: None, present: Vec::new() }
    }
}

pub fn at(text: &str, offset: usize) -> Context {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let line_start = text[..offset].rfind('\n').map_or(0, |at| at + 1);
    let before = &text[line_start..offset];
    let (table, region) = enclosing_table(text, line_start);
    if scan(&text[region.clone()]).depth > 0 {
        return Context::Nothing;
    }
    let trimmed = before.trim_start();
    if trimmed.starts_with('[') {
        let array = trimmed.starts_with("[[");
        let start = line_start + before.len() - trimmed.len() + if array { 2 } else { 1 };
        if scan(&text[start..offset]).first_bracket_close.is_some() {
            return Context::Nothing;
        }
        return Context::Header { array, typed: start..offset };
    }
    in_line(text, line_start, offset, table, region.start)
}

/// The keys of the table whose header is the last above `line_start`, and
/// the span from the end of that header to `line_start`.
fn enclosing_table(text: &str, line_start: usize) -> (Vec<String>, Range<usize>) {
    let mut found = (Vec::new(), 0);
    let mut start = 0;
    for line in text[..line_start].split_inclusive('\n') {
        if let Some(header) = header(line.trim_end_matches(['\n', '\r'])) {
            found = (header.path, start + line.len());
        }
        start += line.len();
    }
    (found.0, found.1..line_start)
}

fn in_line(
    text: &str,
    line_start: usize,
    offset: usize,
    table: Vec<String>,
    region: usize,
) -> Context {
    let line = &text[line_start..offset];
    let mut frames = vec![Frame::new(table.clone(), false, 0)];
    let mut quote: Option<(char, usize)> = None;
    let mut escaped = false;
    for (at, c) in line.char_indices() {
        if let Some((open, _)) = quote {
            if open == '"' && c == '\\' && !escaped {
                escaped = true;
                continue;
            }
            if c == open && !escaped {
                quote = None;
            }
            escaped = false;
            continue;
        }
        let Some(frame) = frames.last_mut() else { return Context::Nothing };
        match c {
            '"' | '\'' => quote = Some((c, at)),
            '#' => return Context::Nothing,
            '=' if !frame.is_array && frame.key.is_none() => {
                let Some((keys, _)) = dotted(&line[frame.key_start..at]) else {
                    return Context::Nothing;
                };
                if let Some(first) = keys.first() {
                    frame.present.push(first.clone());
                }
                frame.key = Some(keys);
            }
            '{' | '[' => {
                let Some(key) = frame.key.clone().or_else(|| frame.is_array.then(Vec::new)) else {
                    return Context::Nothing;
                };
                let mut path = frame.path.clone();
                path.extend(key);
                frames.push(Frame::new(path, c == '[', at + 1));
            }
            '}' | ']' => {
                frames.pop();
                if frames.is_empty() {
                    return Context::Nothing;
                }
            }
            ',' if !frame.is_array => {
                frame.key = None;
                frame.key_start = at + 1;
            }
            _ => {}
        }
    }
    let Some(frame) = frames.pop() else { return Context::Nothing };
    let typed = |quoted: bool| match quote {
        Some((_, at)) if quoted => line_start + at + 1..offset,
        _ => {
            let word = line.len() - line.trim_end_matches(is_value_char).len();
            offset - word..offset
        }
    };
    if frame.is_array {
        let (Some(key), mut path) = (frame.path.last().cloned(), frame.path) else {
            return Context::Nothing;
        };
        path.pop();
        return Context::Value {
            table: path,
            key,
            typed: typed(quote.is_some()),
            quoted: quote.is_some(),
        };
    }
    match frame.key {
        Some(mut keys) => {
            let Some(key) = keys.pop() else { return Context::Nothing };
            let mut path = frame.path;
            path.extend(keys);
            Context::Value {
                table: path,
                key,
                typed: typed(quote.is_some()),
                quoted: quote.is_some(),
            }
        }
        None => {
            if quote.is_some() {
                return Context::Nothing;
            }
            let written = &line[frame.key_start..];
            let word_start = written.trim_end_matches(is_bare).len();
            let mut path = frame.path;
            let prefix = written[..word_start].trim_start();
            if let Some(dotted_prefix) = prefix.strip_suffix('.') {
                let Some((keys, _)) = dotted(dotted_prefix) else { return Context::Nothing };
                path.extend(keys);
            } else if !prefix.trim().is_empty() {
                return Context::Nothing;
            }
            let mut present = frame.present;
            if frames.is_empty() {
                present.extend(keys_of_table(text, region, line_start));
            }
            Context::Key {
                table: path,
                typed: offset - (written.len() - word_start)..offset,
                present,
            }
        }
    }
}

/// The keys set in the table around the cursor's line, above and below it.
fn keys_of_table(text: &str, region_start: usize, line_start: usize) -> Vec<String> {
    let below = &text[line_start..];
    let below = below.split_once('\n').map_or("", |(_, rest)| rest);
    let below = below.lines().take_while(|line| !line.trim_start().starts_with('['));
    let above = text[..line_start].get(region_start..).unwrap_or("").lines();
    let keys = above.chain(below).filter_map(|line| {
        let (key, _) = line.split_once('=')?;
        dotted(key).and_then(|(keys, _)| keys.into_iter().next())
    });
    keys.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(text_with_cursor: &str) -> (Context, String) {
        let offset = text_with_cursor.find('|').unwrap_or(text_with_cursor.len());
        let text = text_with_cursor.replacen('|', "", 1);
        (at(&text, offset), text)
    }

    fn path(keys: &[&str]) -> Vec<String> {
        keys.iter().map(|key| (*key).to_owned()).collect()
    }

    #[test]
    fn headers_are_read_with_their_quoted_keys() {
        let header = header("[target.'cfg(os = \"linux\")'.build] # comment").unwrap();
        assert_eq!(header.path, path(&["target", "cfg(os = \"linux\")", "build"]));
        assert_eq!(header.spans[1], 8..27);
        assert!(!header.array);
        assert_eq!(super::header("[[bin]]").unwrap().path, path(&["bin"]));
        assert_eq!(super::header("[build"), None);
        assert_eq!(super::header("[a b]"), None);
    }

    #[test]
    fn the_cursor_is_found_in_a_header_at_a_key_or_at_a_value() {
        let (found, text) = context("[package]\nname = \"a\"\n[bu|");
        let Context::Header { array: false, typed } = found else { panic!("{found:?}") };
        assert_eq!(&text[typed], "bu");
        let (found, _) = context("[[|");
        assert!(matches!(found, Context::Header { array: true, .. }), "{found:?}");

        let (found, text) = context("[package]\nname = \"a\"\ncxx|\nversion = \"1.0.0\"\n");
        let Context::Key { table, typed, present } = found else { panic!("{found:?}") };
        assert_eq!((table, &text[typed]), (path(&["package"]), "cxx"));
        assert_eq!(present, path(&["name", "version"]));

        let (found, text) = context("[build]\nsystem = \"cm|\"\n");
        let Context::Value { table, key, typed, quoted: true } = found else { panic!("{found:?}") };
        assert_eq!((table, key.as_str(), &text[typed]), (path(&["build"]), "system", "cm"));

        let (found, _) = context("[profile.release]\nopt-level = |");
        assert!(
            matches!(&found, Context::Value { key, quoted: false, .. } if key == "opt-level"),
            "{found:?}"
        );

        let (found, text) = context("[dependencies]\nfmt = { version = \"1\", pa|");
        let Context::Key { table, typed, present } = found else { panic!("{found:?}") };
        assert_eq!((table, &text[typed]), (path(&["dependencies", "fmt"]), "pa"));
        assert_eq!(present, path(&["version"]));

        let (found, _) = context("[dependencies]\nfmt = { git = \"x\", tag = \"|");
        assert!(
            matches!(&found, Context::Value { table, key, .. } if *table == path(&["dependencies", "fmt"]) && key == "tag"),
            "{found:?}"
        );

        let (found, _) = context("[build]\ncmake.sou|");
        let Context::Key { table, .. } = found else { panic!("{found:?}") };
        assert_eq!(table, path(&["build", "cmake"]));

        let (found, _) = context("[target.'cfg(unix)'.build]\nflags = [\"-x\", \"|");
        assert!(
            matches!(&found, Context::Value { key, quoted: true, .. } if key == "flags"),
            "{found:?}"
        );
    }

    #[test]
    fn nothing_is_offered_inside_a_value_of_several_lines_or_a_comment() {
        assert_eq!(context("[build]\nflags = [\n  \"a\",\n  |").0, Context::Nothing);
        assert_eq!(context("[build]\n# sys|").0, Context::Nothing);
        assert_eq!(context("[build] |").0, Context::Nothing);
        assert!(matches!(context("[build]\nflags = [\n]\nsys|").0, Context::Key { .. }));
        assert!(
            matches!(context("name = \"a\" # [x]\nver|").0, Context::Key { table, .. } if table.is_empty())
        );
    }
}
