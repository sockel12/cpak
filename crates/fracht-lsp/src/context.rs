//! Where the cursor is in a file that may be half typed: in a table header,
//! at a key, or at a value, and in which table. It reads the cursor's line
//! and the header above it, so a mistake elsewhere in the file does not matter.
//! What is `typed` covers the whole word at the cursor, also what follows it,
//! so that a completion replaces the word rather than leaving its tail behind.

use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Context {
    /// At a key of a header after `[` or `[[`. `before` are the keys in
    /// front of it, and `last` tells whether no key follows it.
    Header {
        array: bool,
        before: Vec<String>,
        typed: Range<usize>,
        last: bool,
    },
    /// Inside the quotes of the key after `[target.`; `closing` is the
    /// quote to add, if the key has none yet.
    Condition {
        typed: Range<usize>,
        quote: char,
        closing: Option<char>,
    },
    /// `present` are the keys set in the table, as dotted keys.
    Key {
        table: Vec<String>,
        typed: Range<usize>,
        present: Vec<Vec<String>>,
    },
    Value {
        table: Vec<String>,
        key: String,
        typed: Range<usize>,
        quoted: bool,
        closing: Option<char>,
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
    let mut escaped = false;
    let mut parts = Vec::new();
    for (at, c) in text.char_indices() {
        match (quote, c) {
            (Some('"'), _) if escaped => escaped = false,
            (Some('"'), '\\') => escaped = true,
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
        let key = if word.len() >= 2 && word.starts_with('"') {
            basic_string(word)?
        } else if word.len() >= 2 && word.starts_with('\'') {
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

/// The text of a double-quoted key, with its escapes resolved as TOML does.
fn basic_string(quoted: &str) -> Option<String> {
    let table: toml::Table = format!("key = {quoted}").parse().ok()?;
    table.get("key")?.as_str().map(str::to_owned)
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
    present: Vec<Vec<String>>,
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
        return in_header(text, array, start, offset).unwrap_or(Context::Nothing);
    }
    in_line(text, line_start, offset, table, region.start)
}

/// A key of a header: its span without the spaces around it, and the
/// span between the dots or brackets around it.
struct Segment {
    span: Range<usize>,
    around: Range<usize>,
    quote: Option<char>,
    closed: bool,
}

/// The keys of a header from `start`, up to its `]`, a comment or the end of the line.
fn segments(text: &str, start: usize) -> Vec<Segment> {
    let mut found = Vec::new();
    let mut from = start;
    let mut end = text.len();
    let mut quote = None;
    let mut escaped = false;
    for (at, c) in text[start..].char_indices() {
        let at = start + at;
        if c == '\n' {
            end = at;
            break;
        }
        if let Some(open) = quote {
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
        match c {
            '"' | '\'' => quote = Some(c),
            '.' => {
                found.push(segment(text, from..at));
                from = at + 1;
            }
            ']' | '#' => {
                end = at;
                break;
            }
            _ => {}
        }
    }
    found.push(segment(text, from..end.max(from)));
    found
}

fn segment(text: &str, around: Range<usize>) -> Segment {
    let raw = &text[around.clone()];
    let lead = raw.len() - raw.trim_start().len();
    let word = raw.trim();
    let span = around.start + lead..around.start + lead + word.len();
    let quote = word.chars().next().filter(|c| matches!(c, '"' | '\''));
    let closed = quote.is_some_and(|quote| word.len() >= 2 && word.ends_with(quote));
    Segment { span, around, quote, closed }
}

fn in_header(text: &str, array: bool, start: usize, offset: usize) -> Option<Context> {
    let segments = segments(text, start);
    let index = segments
        .iter()
        .position(|segment| segment.around.start <= offset && offset <= segment.around.end)?;
    let segment = &segments[index];
    let before = segments[..index]
        .iter()
        .map(|segment| dotted(&text[segment.span.clone()]).map(|(mut keys, _)| keys.remove(0)))
        .collect::<Option<Vec<String>>>()?;
    if let Some(quote) = segment.quote {
        let inside = segment.span.start < offset && (!segment.closed || offset < segment.span.end);
        if !inside || array || before != ["target"] {
            return None;
        }
        let end = if segment.closed { segment.span.end - 1 } else { segment.span.end };
        let closing = (!segment.closed).then_some(quote);
        return Some(Context::Condition { typed: segment.span.start + 1..end, quote, closing });
    }
    let word = &text[segment.span.clone()];
    let at_word = segment.span.start <= offset && offset <= segment.span.end;
    if !at_word || !word.chars().all(is_bare) {
        return None;
    }
    let last = index + 1 == segments.len();
    Some(Context::Header { array, before, typed: segment.span.clone(), last })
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
                frame.present.push(keys.clone());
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
    let after = &text[offset..];
    let after = &after[..after.find(['\n', '\r']).unwrap_or(after.len())];
    let (table, key) = if frame.is_array {
        let mut path = frame.path;
        let Some(key) = path.pop() else { return Context::Nothing };
        (path, key)
    } else if let Some(mut keys) = frame.key {
        let Some(key) = keys.pop() else { return Context::Nothing };
        let mut path = frame.path;
        path.extend(keys);
        (path, key)
    } else {
        return at_key(text, line, line_start, offset, (frame, frames.is_empty()), quote, region);
    };
    let (typed, closing) = match quote {
        Some((quote, at)) => {
            let Some(end) = closing_quote(after, quote) else {
                let word = after.len() - after.trim_start_matches(is_value_char).len();
                return Context::Value {
                    table,
                    key,
                    typed: line_start + at + 1..offset + word,
                    quoted: true,
                    closing: Some(quote),
                };
            };
            (line_start + at + 1..offset + end, None)
        }
        None => {
            let start = offset - (line.len() - line.trim_end_matches(is_value_char).len());
            let opener = if frame.is_array { ['[', ','] } else { ['=', '='] };
            let follows = text[line_start..start].trim_end().ends_with(opener);
            let word = after.len() - after.trim_start_matches(is_value_char).len();
            if !follows || !ends_a_value(&after[word..]) {
                return Context::Nothing;
            }
            (start..offset + word, None)
        }
    };
    Context::Value { table, key, typed, quoted: quote.is_some(), closing }
}

fn at_key(
    text: &str,
    line: &str,
    line_start: usize,
    offset: usize,
    (frame, top): (Frame, bool),
    quote: Option<(char, usize)>,
    region: usize,
) -> Context {
    if quote.is_some() {
        return Context::Nothing;
    }
    let written = &line[frame.key_start..];
    let word_start = written.trim_end_matches(is_bare).len();
    let mut path = frame.path;
    let prefix = written[..word_start].trim_start();
    let mut dotted_prefix = Vec::new();
    if let Some(keys) = prefix.strip_suffix('.') {
        let Some((keys, _)) = dotted(keys) else { return Context::Nothing };
        dotted_prefix = keys;
    } else if !prefix.trim().is_empty() {
        return Context::Nothing;
    }
    let after = &text[offset..];
    let after = &after[..after.find(['\n', '\r']).unwrap_or(after.len())];
    let word = after.len() - after.trim_start_matches(is_bare).len();
    let rest = after[word..].trim_start();
    if !(rest.is_empty() || rest.starts_with(['=', '.', '#', ',', '}'])) {
        return Context::Nothing;
    }
    let mut present = frame.present;
    if top {
        present.extend(keys_of_table(text, region, line_start));
    } else {
        present.extend(later_keys(&after[word..]));
    }
    let present = present
        .into_iter()
        .filter(|keys| keys.len() > dotted_prefix.len() && keys.starts_with(&dotted_prefix))
        .map(|keys| keys[dotted_prefix.len()..].to_vec())
        .collect();
    path.extend(dotted_prefix);
    Context::Key {
        table: path,
        typed: offset - (written.len() - word_start)..offset + word,
        present,
    }
}

/// Where the string that is open at the start of `after` closes.
fn closing_quote(after: &str, quote: char) -> Option<usize> {
    let mut escaped = false;
    for (at, c) in after.char_indices() {
        if quote == '"' && c == '\\' && !escaped {
            escaped = true;
            continue;
        }
        if c == quote && !escaped {
            return Some(at);
        }
        escaped = false;
    }
    None
}

/// Whether nothing of a value follows: the line, the array or the inline table ends.
fn ends_a_value(rest: &str) -> bool {
    let rest = rest.trim_start();
    rest.is_empty() || rest.starts_with([',', ']', '}', '#'])
}

/// The keys an inline table sets after the cursor's entry.
fn later_keys(rest: &str) -> Vec<Vec<String>> {
    let mut keys = Vec::new();
    let mut depth = 0;
    let mut key_start = None;
    let mut quote = None;
    for (at, c) in rest.char_indices() {
        if let Some(open) = quote {
            if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '{' | '[' => depth += 1,
            '}' | ']' if depth == 0 => break,
            '}' | ']' => depth -= 1,
            ',' if depth == 0 => key_start = Some(at + 1),
            '=' if depth == 0 => {
                if let Some((found, _)) =
                    key_start.take().and_then(|start| dotted(&rest[start..at]))
                {
                    keys.push(found);
                }
            }
            '#' => break,
            _ => {}
        }
    }
    keys
}

/// The keys set in the table around the cursor's line, above and below it.
fn keys_of_table(text: &str, region_start: usize, line_start: usize) -> Vec<Vec<String>> {
    let below = &text[line_start..];
    let below = below.split_once('\n').map_or("", |(_, rest)| rest);
    let below = below.lines().take_while(|line| !line.trim_start().starts_with('['));
    let above = text[..line_start].get(region_start..).unwrap_or("").lines();
    let keys = above.chain(below).filter_map(|line| {
        let (key, _) = line.split_once('=')?;
        dotted(key).map(|(keys, _)| keys)
    });
    keys.collect()
}

/// The full paths of the keys set by `key = value` lines, each below the
/// header above it, apart from the line that starts at `except`.
pub fn keys_set(text: &str, except: usize) -> Vec<Vec<String>> {
    let mut table = Vec::new();
    let mut start = 0;
    let mut found = Vec::new();
    for line in text.split_inclusive('\n') {
        let line_start = start;
        start += line.len();
        if let Some(header) = header(line.trim_end_matches(['\n', '\r'])) {
            table = header.path;
            continue;
        }
        let key = line.split_once('=').and_then(|(key, _)| dotted(key));
        if let (Some((keys, _)), false) = (key, line_start == except) {
            found.push(table.iter().cloned().chain(keys).collect());
        }
    }
    found
}

/// The paths of the headers of `text`, apart from the line that starts at `except`.
pub fn headers(text: &str, except: usize) -> Vec<Header> {
    let mut start = 0;
    let mut found = Vec::new();
    for line in text.split_inclusive('\n') {
        if start != except {
            found.extend(header(line.trim_end_matches(['\n', '\r'])));
        }
        start += line.len();
    }
    found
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
        let escaped = super::header("[target.\"cfg(os = \\\"linux\\\")\".build]").unwrap();
        assert_eq!(escaped.path, path(&["target", "cfg(os = \"linux\")", "build"]));
        assert_eq!(escaped.spans[1], 8..29);
        let dotted = super::header("[target.\"cfg(a.b = \\\"x.y\\\")\".build]").unwrap();
        assert_eq!(dotted.path, path(&["target", "cfg(a.b = \"x.y\")", "build"]));
    }

    #[test]
    fn the_cursor_is_found_in_a_header_at_a_key_or_at_a_value() {
        let (found, text) = context("[package]\nname = \"a\"\n[bu|");
        let Context::Header { array: false, typed, last: true, .. } = found else {
            panic!("{found:?}")
        };
        assert_eq!(&text[typed], "bu");
        let (found, _) = context("[[|");
        assert!(matches!(found, Context::Header { array: true, .. }), "{found:?}");

        let (found, text) = context("[package]\nname = \"a\"\ncxx|\nversion = \"1.0.0\"\n");
        let Context::Key { table, typed, present } = found else { panic!("{found:?}") };
        assert_eq!((table, &text[typed]), (path(&["package"]), "cxx"));
        assert_eq!(present, [path(&["name"]), path(&["version"])]);

        let (found, text) = context("[build]\nsystem = \"cm|\"\n");
        let Context::Value { table, key, typed, quoted: true, closing: None } = found else {
            panic!("{found:?}")
        };
        assert_eq!((table, key.as_str(), &text[typed]), (path(&["build"]), "system", "cm"));

        let (found, _) = context("[profile.release]\nopt-level = |");
        assert!(
            matches!(&found, Context::Value { key, quoted: false, .. } if key == "opt-level"),
            "{found:?}"
        );

        let (found, text) = context("[dependencies]\nfmt = { version = \"1\", pa|");
        let Context::Key { table, typed, present } = found else { panic!("{found:?}") };
        assert_eq!((table, &text[typed]), (path(&["dependencies", "fmt"]), "pa"));
        assert_eq!(present, [path(&["version"])]);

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
    fn the_whole_word_at_the_cursor_is_typed_also_what_follows_it() {
        let (found, text) = context("[target.'cfg(|)'.dependencies]\n");
        let Context::Condition { typed, quote: '\'', closing: None } = found else {
            panic!("{found:?}")
        };
        assert_eq!(&text[typed], "cfg()");
        let (found, text) = context("[target.'cfg(un|\n");
        let Context::Condition { typed, closing: Some('\''), .. } = found else {
            panic!("{found:?}")
        };
        assert_eq!(&text[typed], "cfg(un");

        let (found, text) = context("[bu|.cmake]\n");
        let Context::Header { before, typed, last: false, .. } = found else { panic!("{found:?}") };
        assert_eq!((before.len(), &text[typed]), (0, "bu"));
        let (found, text) = context("[target.'cfg(unix)'.bu|ild]\n");
        let Context::Header { before, typed, last: true, .. } = found else { panic!("{found:?}") };
        assert_eq!((before, &text[typed]), (path(&["target", "cfg(unix)"]), "build"));

        let (found, text) = context("[package]\ncx|x-st = \"17\"\n");
        let Context::Key { typed, .. } = found else { panic!("{found:?}") };
        assert_eq!(&text[typed], "cxx-st");
        let (found, text) = context("[package]\ncxx-std = \"1|7\"\n");
        let Context::Value { typed, closing: None, .. } = found else { panic!("{found:?}") };
        assert_eq!(&text[typed], "17");
        let (found, text) = context("[profile.dev]\nopt-level = |2 # fast\n");
        let Context::Value { typed, quoted: false, .. } = found else { panic!("{found:?}") };
        assert_eq!(&text[typed], "2");

        let (found, _) = context("[dependencies]\nfmt = { pa|, version = \"1\", git.x = \"u\" }\n");
        let Context::Key { present, .. } = found else { panic!("{found:?}") };
        assert_eq!(present, [path(&["version"]), path(&["git", "x"])]);
    }

    #[test]
    fn nothing_is_offered_where_accepting_it_would_break_the_line() {
        for text in [
            "[package]\ncxx-std = |\"17\"\n",
            "[package]\ncxx-std = \"17\"|\n",
            "[package]\ncxx-std =| \"17\"\n",
            "[package]\n|[build]\n",
            "[package]\nname |= \"a\"\n",
            "[package |]\n",
            "[\"pack|age\"]\n",
            "[[target.'cfg(|)']]\n",
        ] {
            assert_eq!(context(text).0, Context::Nothing, "{text}");
        }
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
