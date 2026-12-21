//! Reads what a compiler or clang-tidy printed: the diagnostics of GCC and
//! Clang, `file:line:column: severity: message [option]` with the lines that
//! belong to them, and everything else as plain text. A file or line is taken
//! only from a diagnostic's own first line, never guessed.

use std::path::Path;

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Severity {
    Error,
    Warning,
    Note,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Place {
    pub file: String,
    pub line: u32,
    /// GCC before 4.5 gives none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub message: String,
    pub place: Option<Place>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub message: String,
    /// The warning flag or clang-tidy check in brackets at the end of the first line.
    pub option: Option<String>,
    pub place: Place,
    pub notes: Vec<Note>,
    /// Every line printed for it: the context before it, its source and caret
    /// lines, and its notes.
    pub rendered: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Diagnostic(Diagnostic),
    Text(String),
}

/// `output` without terminal escape sequences, as [`read`] expects it.
/// Relative paths are taken as relative to `cwd`. The rendered diagnostics
/// and texts together are `output`, in order.
pub fn read(output: &str, cwd: &Path) -> Vec<Item> {
    let mut reader = Reader {
        cwd,
        items: Vec::new(),
        current: None,
        pending: Pending::default(),
        after_nested_note: false,
    };
    for line in output.split_inclusive('\n') {
        reader.line(line);
    }
    reader.finish()
}

/// Removes the color and hyperlink sequences that compilers write when
/// asked to or when they think they write to a terminal.
pub fn without_escapes(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            plain.push(c);
            continue;
        }
        match chars.next() {
            // CSI: parameters, then one final byte from @ to ~.
            // An escape never reaches over the end of its line.
            Some('[') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        plain.push(c);
                        break;
                    }
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            // OSC, such as a hyperlink: ends with BEL or ESC \.
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\x07' {
                        break;
                    }
                    if c == '\n' {
                        plain.push(c);
                        break;
                    }
                    if c == '\x1b' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    plain
}

#[derive(Default)]
struct Pending {
    text: String,
    notes: Vec<Note>,
    /// GCC 9 and newer may show the source of a `required from` line below it.
    after_instantiation: bool,
}

struct Reader<'a> {
    cwd: &'a Path,
    items: Vec<Item>,
    current: Option<Diagnostic>,
    /// Context lines that introduce the next diagnostic, or a note of the current one.
    pending: Pending,
    /// The last line was a nested note of GCC 16 and later, whose place may follow on its own line.
    after_nested_note: bool,
}

enum Line<'a> {
    Header {
        place: Place,
        severity: Severity,
        text: &'a str,
    },
    /// GCC's `file:line:column:   required from here`, before the diagnostic it explains.
    Instantiation {
        place: Place,
        text: &'a str,
    },
    Context,
    /// A message of a tool about itself or the whole run, with no place.
    Tool,
    Other,
}

impl Reader<'_> {
    fn line(&mut self, raw: &str) {
        let line = raw.trim_end_matches(['\n', '\r']);
        let after_nested_note = std::mem::take(&mut self.after_nested_note);
        let classified = classify(line, self.cwd);
        self.pending.after_instantiation &= matches!(classified, Line::Other);
        match classified {
            Line::Header { place, severity: Severity::Note, text } if self.current.is_some() => {
                let pending = std::mem::take(&mut self.pending);
                if let Some(current) = &mut self.current {
                    current.rendered.push_str(&pending.text);
                    current.rendered.push_str(raw);
                    current.notes.extend(pending.notes);
                    current
                        .notes
                        .push(Note { message: text.trim().to_owned(), place: Some(place) });
                }
            }
            Line::Header { place, severity, text } => {
                self.close();
                let Pending { text: mut rendered, notes, .. } = std::mem::take(&mut self.pending);
                rendered.push_str(raw);
                let (message, option) = split_option(text.trim());
                self.current = Some(Diagnostic {
                    severity,
                    message: message.to_owned(),
                    option: option.map(str::to_owned),
                    place,
                    notes,
                    rendered,
                });
            }
            // The diagnostic before stays open: GCC also puts include context before a note.
            Line::Instantiation { place, text } => {
                self.pending.text.push_str(raw);
                self.pending.after_instantiation = true;
                self.pending
                    .notes
                    .push(Note { message: text.trim().to_owned(), place: Some(place) });
            }
            Line::Context => self.pending.text.push_str(raw),
            Line::Tool => {
                self.close();
                self.flush_pending();
                self.text(raw);
            }
            Line::Other if self.pending.after_instantiation && is_source_excerpt(line) => {
                self.pending.text.push_str(raw);
            }
            Line::Other => match &mut self.current {
                Some(current) if self.pending.text.is_empty() => {
                    current.rendered.push_str(raw);
                    if let Some(message) = nested_note(line) {
                        current.notes.push(Note { message: message.to_owned(), place: None });
                        self.after_nested_note = true;
                    } else if after_nested_note {
                        let unplaced = current.notes.last_mut().filter(|note| note.place.is_none());
                        if let (Some(note), Some(place)) = (unplaced, place_line(line, self.cwd)) {
                            note.place = Some(place);
                        }
                    }
                }
                _ => {
                    self.close();
                    self.flush_pending();
                    self.text(raw);
                }
            },
        }
    }

    fn close(&mut self) {
        if let Some(diagnostic) = self.current.take() {
            self.items.push(Item::Diagnostic(diagnostic));
        }
    }

    /// Context that introduced no diagnostic is text after all.
    fn flush_pending(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        if !pending.text.is_empty() {
            self.text(&pending.text);
        }
    }

    fn text(&mut self, raw: &str) {
        if let Some(Item::Text(text)) = self.items.last_mut() {
            text.push_str(raw);
        } else {
            self.items.push(Item::Text(raw.to_owned()));
        }
    }

    fn finish(mut self) -> Vec<Item> {
        self.close();
        self.flush_pending();
        self.items
    }
}

const SEVERITIES: [(&str, Severity); 4] = [
    ("fatal error: ", Severity::Error),
    ("error: ", Severity::Error),
    ("warning: ", Severity::Warning),
    ("note: ", Severity::Note),
];

fn classify<'a>(line: &'a str, cwd: &Path) -> Line<'a> {
    if is_context(line) {
        return Line::Context;
    }
    if let Some(line) = located(line, cwd) {
        return line;
    }
    if is_tool_message(line) {
        return Line::Tool;
    }
    Line::Other
}

/// GCC's and Clang's lines that say where the next diagnostic comes from.
fn is_context(line: &str) -> bool {
    if line.starts_with("In file included from ") {
        return true;
    }
    let trimmed = line.trim_start();
    if trimmed.len() < line.len() && trimmed.starts_with("from ") {
        return line.ends_with(',') || line.ends_with(':');
    }
    // `file: In function 'int main()':`, `file: At global scope:`
    let starts_with_space = line.starts_with(char::is_whitespace);
    !starts_with_space
        && line.ends_with(':')
        && [": In ", ": At "].iter().any(|scope| line.find(scope).is_some_and(|at| at > 0))
}

/// `file:line[:column]:` followed by a severity or GCC's indented
/// instantiation context. The leftmost such place counts, so that a
/// directory named `a:1` stays part of the path.
fn located<'a>(line: &'a str, cwd: &Path) -> Option<Line<'a>> {
    if line.starts_with(char::is_whitespace) || line.starts_with('<') {
        return None;
    }
    for (at, _) in line.match_indices(':').filter(|(at, _)| *at > 0) {
        let Some((number, rest)) = numbered(&line[at + 1..]) else { continue };
        let (column, rest) = match numbered(rest) {
            Some((column, rest)) => (Some(column), rest),
            None => (None, rest),
        };
        // The path is built only for a place that counts: a long line of
        // `1:2:3:…` would otherwise copy its whole prefix at every colon.
        let place = || {
            let file = cwd.join(&line[..at]).to_string_lossy().into_owned();
            Place { file, line: number, column }
        };
        if let Some(text) = rest.strip_prefix(' ') {
            for (word, severity) in SEVERITIES {
                if let Some(text) = text.strip_prefix(word) {
                    return Some(Line::Header { place: place(), severity, text });
                }
            }
        }
        if rest.starts_with("  ") && !rest.trim().is_empty() {
            return Some(Line::Instantiation { place: place(), text: rest });
        }
    }
    None
}

/// GCC's source line or caret line with its `NN |` gutter, as GCC 9 and newer print them.
fn is_source_excerpt(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.len() < line.len()
        && trimmed.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start().starts_with('|')
}

/// GCC 16's nested notes, such as `    • candidate 1: 'int pick(int)'`. With
/// `-fdiagnostics-text-art-charset=ascii` the bullet is `*`, which cannot be
/// told apart from a line of a comment, so only `•` counts.
fn nested_note(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let message = trimmed.strip_prefix("• ").filter(|_| trimmed.len() < line.len())?;
    Some(message.trim()).filter(|message| !message.is_empty())
}

/// The indented `file:line:column:` alone on the line after a nested note.
fn place_line(line: &str, cwd: &Path) -> Option<Place> {
    let trimmed = line.trim_start();
    if trimmed.len() == line.len() {
        return None;
    }
    let path_and_numbers = trimmed.strip_suffix(':')?;
    let (rest, last) = path_and_numbers.rsplit_once(':')?;
    let last: u32 = last.parse().ok()?;
    let (file, line, column) = match rest.rsplit_once(':') {
        Some((file, number)) if number.parse::<u32>().is_ok() => {
            (file, number.parse().ok()?, Some(last))
        }
        _ => (rest, last, None),
    };
    if file.is_empty() {
        return None;
    }
    Some(Place { file: cwd.join(file).to_string_lossy().into_owned(), line, column })
}

/// A number and the `:` after it, and what follows.
fn numbered(text: &str) -> Option<(u32, &str)> {
    let digits = text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let rest = text[digits..].strip_prefix(':')?;
    Some((text[..digits].parse().ok()?, rest))
}

/// `g++: error: …`, `cc1plus: warning: …`, `error: …`, Clang's count of
/// what it reported, and GCC's note that warnings were errors.
fn is_tool_message(line: &str) -> bool {
    let after_program = match line.split_once(": ") {
        Some((program, rest)) if !program.is_empty() && !program.contains(char::is_whitespace) => {
            rest
        }
        _ => "",
    };
    let has_severity =
        |text: &str| SEVERITIES.iter().any(|(word, _)| text.starts_with(word.trim_end()));
    has_severity(line)
        || has_severity(after_program)
        || line.ends_with(": all warnings being treated as errors")
        || is_count(line)
}

/// `1 warning generated.`, `2 warnings and 1 error generated.`
fn is_count(line: &str) -> bool {
    let Some(counts) = line.strip_suffix(" generated.") else { return false };
    counts.split(" and ").all(|count| {
        let Some((number, what)) = count.split_once(' ') else { return false };
        number.parse::<u32>().is_ok() && ["warning", "warnings", "error", "errors"].contains(&what)
    })
}

/// `unused variable 'x' [-Wunused-variable]` into the message and the
/// option. A bracket with spaces, such as GCC 4.8's `[enabled by default]`,
/// stays part of the message.
fn split_option(text: &str) -> (&str, Option<&str>) {
    let Some(open) = text.strip_suffix(']').and_then(|text| text.rfind(" [")) else {
        return (text, None);
    };
    let option = &text[open + 2..text.len() - 1];
    let valid = option.contains('-')
        && option.chars().all(|c| c.is_ascii_alphanumeric() || "-_=.,+#".contains(c));
    if valid { (&text[..open], Some(option)) } else { (text, None) }
}

#[cfg(test)]
mod tests;
