//! The patches of a recipe: unified diffs as `git diff` and `diff -u` write
//! them, applied to the code that `[source]` names before it is written to
//! disk. A hunk applies only where it says and only to the lines it shows.

use std::collections::BTreeMap;
use std::fmt;

use crate::archive::{self, ArchiveError, Entry, Limit};
use crate::checksum::Sha256;

#[cfg(test)]
mod robustness_tests;
#[cfg(test)]
mod tests;

/// The most patches one recipe lists.
pub const MAX_PATCHES: usize = 1000;
/// The most hunks one patch holds.
pub const MAX_HUNKS: usize = 100_000;
/// The longest part of a line that an error shows.
const SHOWN_CHARS: usize = 160;

/// One patch file, parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Patch {
    name: String,
    files: Vec<FilePatch>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FilePatch {
    change: Change,
    /// From `new file mode` or `new mode`.
    executable: Option<bool>,
    hunks: Vec<Hunk>,
}

/// Paths are relative to the source tree, with the leading component stripped.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Change {
    Modify(String),
    Create(String),
    Delete(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Hunk {
    /// `@@ -l,c +l,c @@`, without the text after it.
    header: String,
    old_start: usize,
    old_count: usize,
    lines: Vec<Line>,
}

/// A line of a hunk with its line end, if it has one.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Line {
    Context(Vec<u8>),
    Removed(Vec<u8>),
    Added(Vec<u8>),
}

#[derive(Debug, thiserror::Error)]
pub enum PatchError {
    #[error(
        "patch `{patch}`, line {line}: {problem}\n  \
         fracht reads unified diffs as `git diff` and `diff -u` write them; make the patch again with one of them"
    )]
    Malformed { patch: String, line: usize, problem: Malformed },
    #[error(
        "patch `{patch}` changes no file: it has no `diff --git` line and no `---` and `+++` lines\n  \
         make it with `git diff` or `diff -u`"
    )]
    Empty { patch: String },
    #[error("patch `{patch}`, line {line}: {what}, which fracht does not apply\n  {}", what.advice())]
    Refused { patch: String, line: usize, what: Refused },
    #[error(
        "patch `{patch}`, line {line}: the file name `{path}` {why}\n  \
         a patch changes files inside the source only; fracht strips the first part of each name, \
         as `patch -p1` does, and refuses what remains if it is absolute or holds `.`, `..`, \
         an empty part, a backslash or a NUL"
    )]
    UnsafePath { patch: String, line: usize, path: String, why: &'static str },
    #[error("patch `{patch}` has more than {MAX_HUNKS} hunks\n  split it into several patches")]
    TooManyHunks { patch: String },
    #[error(
        "patch `{patch}` changes `{path}`, which the source does not have\n  \
         make the patch against the code that [source] names, below `strip-prefix`, \
         and with the patches before it in `patches` applied"
    )]
    NoSuchFile { patch: String, path: String },
    #[error(
        "patch `{patch}` creates `{path}`, which the source has already\n  \
         make the patch against the code that [source] names, with the patches before it applied"
    )]
    Exists { patch: String, path: String },
    #[error(
        "patch `{patch}` creates `{path}`, but the source has {what} `{other}`\n  \
         a file and a directory cannot have the same name; make the patch against the code that [source] names"
    )]
    Blocked { patch: String, path: String, what: &'static str, other: String },
    #[error(
        "patch `{patch}` does not apply to `{path}`: hunk {hunk}, `{header}`, differs at line {line}\n  \
         expected: {expected}\n  \
         found:    {found}\n  \
         fracht applies a hunk only at the line it names, with every context line and every removed \
         line as the patch has them; make the patch against the code that [source] names, \
         with the patches before it applied"
    )]
    Mismatch {
        patch: String,
        path: String,
        hunk: usize,
        header: String,
        line: usize,
        expected: String,
        found: String,
    },
    #[error(
        "patch `{patch}` does not apply to `{path}`: hunk {hunk}, `{header}`, starts after the \
         end of the file, which has {lines} lines\n  \
         fracht applies a hunk only at the line it names; make the patch against the code that \
         [source] names, with the patches before it applied"
    )]
    PastEnd { patch: String, path: String, hunk: usize, header: String, lines: usize },
    #[error(
        "patch `{patch}` does not apply to `{path}`: hunk {hunk}, `{header}`, starts before the \
         end of the hunk before it\n  \
         the hunks of a file must follow each other; make the patch again with `git diff` or `diff -u`"
    )]
    Order { patch: String, path: String, hunk: usize, header: String },
    #[error(
        "patch `{patch}` deletes `{path}`, but the file has lines that the patch does not remove\n  \
         make the patch against the code that [source] names, with the patches before it applied"
    )]
    NotEmptied { patch: String, path: String },
    #[error(
        "after patch `{patch}`, the source has both `{0}` and `{1}`, which are one file where case \
         does not count, as on macOS and Windows\n  \
         rename the file that the patch creates",
        names.0, names.1
    )]
    CaseConflict { patch: String, names: (String, String) },
    #[error("after patch `{patch}`, the source is larger than {limit}")]
    TooLarge { patch: String, limit: Limit },
    #[error(
        "the recipe lists {count} patches, more than the {MAX_PATCHES} fracht applies\n  \
         combine some of them"
    )]
    TooMany { count: usize },
}

/// What is wrong with the form of a patch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Malformed {
    NoPlusLine,
    NoHunk,
    HunkHeader,
    ShortHunk,
    HunkLine,
    Count,
    StrayNoNewline,
    NoComponent(String),
    NotUtf8,
    Quoting,
    GitLine,
    BothNull,
    Mode(String),
    Inconsistent(&'static str),
    NothingChanged,
}

impl fmt::Display for Malformed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoPlusLine => f.write_str("a `---` line is not followed by a `+++` line"),
            Self::NoHunk => f.write_str(
                "the `---` and `+++` lines are not followed by a hunk `@@ -l,c +l,c @@`",
            ),
            Self::HunkHeader => f.write_str("the hunk header is not of the form `@@ -l,c +l,c @@`"),
            Self::ShortHunk => {
                f.write_str("the patch ends before the lines its last hunk header counts")
            }
            Self::HunkLine => {
                f.write_str("a line of a hunk does not start with a space, `-`, `+` or `\\`")
            }
            Self::Count => f.write_str("the hunk has other lines than its header counts"),
            Self::StrayNoNewline => {
                f.write_str("`\\ No newline at end of file` follows no line of a hunk")
            }
            Self::NoComponent(path) => write!(
                f,
                "the file name `{path}` has no leading part to strip; fracht strips one, as `patch -p1` does"
            ),
            Self::NotUtf8 => f.write_str("a file name is not UTF-8"),
            Self::Quoting => {
                f.write_str("a quoted file name is not closed or has an unknown escape")
            }
            Self::GitLine => f.write_str("the file name cannot be read from the `diff --git` line"),
            Self::BothNull => f.write_str("both `---` and `+++` name /dev/null"),
            Self::Mode(mode) => write!(f, "`{mode}` is not a file mode such as 100644"),
            Self::Inconsistent(what) => f.write_str(what),
            Self::NothingChanged => f.write_str(
                "the `diff --git` section changes neither the content nor the mode of a file",
            ),
        }
    }
}

/// The forms of a git patch that fracht refuses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    Rename,
    Binary,
    Link,
    Submodule,
}

impl Refused {
    fn advice(&self) -> &'static str {
        match self {
            Self::Rename => {
                "make the patch with `git diff --no-renames`, which writes a rename as a deletion and a creation"
            }
            Self::Binary => "fracht applies changes of text files only",
            Self::Link => {
                "the source of a recipe holds no symbolic links; create a copy of the file instead"
            }
            Self::Submodule => {
                "a recipe's source holds no submodules; leave the change out of the patch"
            }
        }
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Rename => "the patch renames or copies a file",
            Self::Binary => "the patch changes a binary file",
            Self::Link => "the patch creates or changes a symbolic link",
            Self::Submodule => "the patch changes a git submodule",
        })
    }
}

/// The name of the directory that holds the code of `archive` below
/// `strip_prefix` with the patches of the given digests applied in order.
/// Unpatched code keeps the name it had before recipes had patches.
pub fn tree_name(archive: &Sha256, strip_prefix: Option<&str>, patches: &[Sha256]) -> String {
    let mut name = archive.to_string();
    if let Some(prefix) = strip_prefix {
        name.push('-');
        name.push_str(&key(prefix));
    }
    if !patches.is_empty() {
        let digests: Vec<&str> = patches.iter().map(Sha256::as_str).collect();
        name.push_str("-patched-");
        name.push_str(&key(&digests.join("\0")));
    }
    name
}

fn key(identity: &str) -> String {
    Sha256::of(format!("{identity}\0").as_bytes()).abbreviated(16).to_owned()
}

/// Refuses more patches than fracht applies.
pub fn check_count(count: usize) -> Result<(), PatchError> {
    if count > MAX_PATCHES { Err(PatchError::TooMany { count }) } else { Ok(()) }
}

impl Patch {
    /// Reads a patch; `name` is how errors call it. Text before the first
    /// file, such as the mail header of `git format-patch`, is skipped.
    pub fn parse(name: &str, text: &[u8]) -> Result<Self, PatchError> {
        let lines: Vec<&[u8]> = text.split_inclusive(|byte| *byte == b'\n').collect();
        let mut parser = Parser { name, lines: &lines, at: 0, hunks: 0 };
        let mut files = Vec::new();
        while parser.next_section() {
            files.push(parser.section()?);
        }
        if files.is_empty() {
            return Err(PatchError::Empty { patch: name.to_owned() });
        }
        Ok(Self { name: name.to_owned(), files })
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

struct Parser<'a> {
    name: &'a str,
    lines: &'a [&'a [u8]],
    at: usize,
    hunks: usize,
}

impl<'a> Parser<'a> {
    fn line(&self) -> &'a [u8] {
        self.lines.get(self.at).copied().unwrap_or_default()
    }

    fn line_number(&self) -> usize {
        self.at.saturating_add(1)
    }

    fn malformed(&self, problem: Malformed) -> PatchError {
        PatchError::Malformed { patch: self.name.to_owned(), line: self.line_number(), problem }
    }

    fn refused(&self, what: Refused) -> PatchError {
        PatchError::Refused { patch: self.name.to_owned(), line: self.line_number(), what }
    }

    /// Moves to the start of the next file, if there is one.
    fn next_section(&mut self) -> bool {
        while let Some(line) = self.lines.get(self.at) {
            if line.starts_with(b"diff --git ") {
                return true;
            }
            let next = self.lines.get(self.at.saturating_add(1));
            if line.starts_with(b"--- ") && next.is_some_and(|next| next.starts_with(b"+++ ")) {
                return true;
            }
            self.at += 1;
        }
        false
    }

    fn section(&mut self) -> Result<FilePatch, PatchError> {
        let mut git = None;
        let (mut created, mut deleted, mut executable) = (false, false, None);
        if let Some(rest) = self.line().strip_prefix(b"diff --git ") {
            git = Some((trimmed(rest), self.at));
            self.at += 1;
            while self.at < self.lines.len() {
                let line = trimmed(self.line());
                if line.starts_with(b"--- ") || line.starts_with(b"diff --git ") {
                    break;
                }
                if let Some(mode) = line.strip_prefix(b"new file mode ") {
                    created = true;
                    executable = Some(self.mode(mode)?);
                } else if let Some(mode) = line.strip_prefix(b"deleted file mode ") {
                    deleted = true;
                    self.mode(mode)?;
                } else if let Some(mode) = line.strip_prefix(b"new mode ") {
                    executable = Some(self.mode(mode)?);
                } else if let Some(mode) = line.strip_prefix(b"old mode ") {
                    self.mode(mode)?;
                } else if [
                    b"similarity index ".as_slice(),
                    b"dissimilarity index ",
                    b"rename from ",
                    b"rename to ",
                    b"copy from ",
                    b"copy to ",
                ]
                .iter()
                .any(|prefix| line.starts_with(prefix))
                {
                    return Err(self.refused(Refused::Rename));
                } else if line == b"GIT binary patch" || line.starts_with(b"Binary files ") {
                    return Err(self.refused(Refused::Binary));
                } else if !line.starts_with(b"index ") {
                    break;
                }
                self.at += 1;
            }
        }
        if !self.line().starts_with(b"--- ") {
            let Some((names, at)) = git else { return Err(self.malformed(Malformed::NoPlusLine)) };
            let path = self.git_path(names, at)?;
            let change = match (created, deleted, executable) {
                (true, _, _) => Change::Create(path),
                (_, true, _) => Change::Delete(path),
                (_, _, Some(_)) => Change::Modify(path),
                _ => return Err(self.malformed(Malformed::NothingChanged)),
            };
            return Ok(FilePatch { change, executable, hunks: Vec::new() });
        }
        let old = self.header_path(b"--- ")?;
        self.at += 1;
        if !self.line().starts_with(b"+++ ") {
            return Err(self.malformed(Malformed::NoPlusLine));
        }
        let new = self.header_path(b"+++ ")?;
        let at_names = self.line_number();
        self.at += 1;
        let hunks = self.hunks()?;
        if hunks.is_empty() {
            return Err(self.malformed(Malformed::NoHunk));
        }
        let inconsistent = |what| PatchError::Malformed {
            patch: self.name.to_owned(),
            line: at_names,
            problem: Malformed::Inconsistent(what),
        };
        let change = match (old, new) {
            (None, None) => {
                return Err(PatchError::Malformed {
                    patch: self.name.to_owned(),
                    line: at_names,
                    problem: Malformed::BothNull,
                });
            }
            (Some(_), _) if created => {
                return Err(inconsistent("`new file mode` is set, but `---` names a file"));
            }
            (_, Some(_)) if deleted => {
                return Err(inconsistent("`deleted file mode` is set, but `+++` names a file"));
            }
            (Some(old), Some(new)) if old == new => Change::Modify(old),
            (Some(_), Some(_)) => {
                return Err(PatchError::Refused {
                    patch: self.name.to_owned(),
                    line: at_names,
                    what: Refused::Rename,
                });
            }
            (None, Some(new)) => Change::Create(new),
            (Some(old), None) => Change::Delete(old),
        };
        Ok(FilePatch { change, executable, hunks })
    }

    /// Whether the mode of a regular file is executable.
    fn mode(&self, text: &[u8]) -> Result<bool, PatchError> {
        let shown = || String::from_utf8_lossy(text).into_owned();
        let digits = std::str::from_utf8(text).ok().filter(|digits| {
            !digits.is_empty()
                && digits.len() <= 7
                && digits.bytes().all(|b| (b'0'..=b'7').contains(&b))
        });
        let mode = digits
            .and_then(|digits| u32::from_str_radix(digits, 8).ok())
            .ok_or_else(|| self.malformed(Malformed::Mode(shown())))?;
        match mode & 0o170_000 {
            0o100_000 => Ok(mode & 0o111 != 0),
            0o120_000 => Err(self.refused(Refused::Link)),
            0o160_000 => Err(self.refused(Refused::Submodule)),
            _ => Err(self.malformed(Malformed::Mode(shown()))),
        }
    }

    /// The path of a `---` or `+++` line, `None` for /dev/null.
    fn header_path(&self, prefix: &[u8]) -> Result<Option<String>, PatchError> {
        let rest = trimmed(self.line()).get(prefix.len()..).unwrap_or_default();
        let raw = if rest.first() == Some(&b'"') {
            unquote(rest).ok_or_else(|| self.malformed(Malformed::Quoting))?.0
        } else {
            // `diff -u` puts a tab and the time of the file after its name.
            rest.split(|byte| *byte == b'\t').next().unwrap_or_default().to_vec()
        };
        if raw == b"/dev/null" {
            return Ok(None);
        }
        let text = String::from_utf8(raw).map_err(|_| self.malformed(Malformed::NotUtf8))?;
        self.stripped(&text).map(Some)
    }

    /// The path of a `diff --git` line without `---` and `+++`, where both names are the same.
    fn git_path(&self, names: &[u8], at: usize) -> Result<String, PatchError> {
        let failed = || PatchError::Malformed {
            patch: self.name.to_owned(),
            line: at.saturating_add(1),
            problem: Malformed::GitLine,
        };
        let (old, new) = if names.first() == Some(&b'"') {
            let (old, used) = unquote(names).ok_or_else(failed)?;
            let rest =
                names.get(used..).and_then(|rest| rest.strip_prefix(b" ")).ok_or_else(failed)?;
            let new = if rest.first() == Some(&b'"') {
                let (new, used) = unquote(rest).ok_or_else(failed)?;
                if used != rest.len() {
                    return Err(failed());
                }
                new
            } else {
                rest.to_vec()
            };
            (old, new)
        } else {
            let half = names.len().saturating_sub(1) / 2;
            if names.len().is_multiple_of(2) || names.get(half) != Some(&b' ') {
                return Err(failed());
            }
            let old = names.get(..half).unwrap_or_default().to_vec();
            let new = names.get(half.saturating_add(1)..).unwrap_or_default().to_vec();
            (old, new)
        };
        let text = |raw: Vec<u8>| String::from_utf8(raw).map_err(|_| failed());
        let (old, new) = (text(old)?, text(new)?);
        let strip = |name: &str| name.split_once('/').map(|(_, rest)| rest.to_owned());
        match (strip(&old), strip(&new)) {
            (Some(a), Some(b)) if a == b => self.checked(&old, a, at),
            _ => Err(failed()),
        }
    }

    /// Strips the first component, as `patch -p1` does, and checks what remains.
    fn stripped(&self, name: &str) -> Result<String, PatchError> {
        let unsafe_path = |why| PatchError::UnsafePath {
            patch: self.name.to_owned(),
            line: self.line_number(),
            path: name.escape_debug().to_string(),
            why,
        };
        if name.starts_with('/') {
            return Err(unsafe_path("is absolute"));
        }
        let Some((_, rest)) = name.split_once('/') else {
            return Err(self.malformed(Malformed::NoComponent(name.escape_debug().to_string())));
        };
        self.checked(name, rest.to_owned(), self.at)
    }

    fn checked(&self, name: &str, path: String, at: usize) -> Result<String, PatchError> {
        match unsafe_reason(&path) {
            None => Ok(path),
            Some(why) => Err(PatchError::UnsafePath {
                patch: self.name.to_owned(),
                line: at.saturating_add(1),
                path: name.escape_debug().to_string(),
                why,
            }),
        }
    }

    fn hunks(&mut self) -> Result<Vec<Hunk>, PatchError> {
        let mut hunks = Vec::new();
        while self.line().starts_with(b"@@ ") {
            self.hunks = self.hunks.saturating_add(1);
            if self.hunks > MAX_HUNKS {
                return Err(PatchError::TooManyHunks { patch: self.name.to_owned() });
            }
            hunks.push(self.hunk()?);
        }
        Ok(hunks)
    }

    fn hunk(&mut self) -> Result<Hunk, PatchError> {
        let (header, old_start, old_count, new_count) = hunk_header(trimmed(self.line()))
            .ok_or_else(|| self.malformed(Malformed::HunkHeader))?;
        if old_start == 0 && old_count != 0 {
            return Err(self.malformed(Malformed::HunkHeader));
        }
        self.at += 1;
        let (mut old_left, mut new_left) = (old_count, new_count);
        let mut lines: Vec<Line> = Vec::new();
        let counted = |left: usize| left.checked_sub(1);
        while old_left > 0 || new_left > 0 {
            let Some(&line) = self.lines.get(self.at) else {
                return Err(self.malformed(Malformed::ShortHunk));
            };
            let count = || self.malformed(Malformed::Count);
            match line.split_first() {
                Some((b' ', content)) => {
                    old_left = counted(old_left).ok_or_else(count)?;
                    new_left = counted(new_left).ok_or_else(count)?;
                    lines.push(Line::Context(content.to_vec()));
                }
                // An editor that strips trailing spaces leaves an empty context line empty.
                Some((b'\n', [])) => {
                    old_left = counted(old_left).ok_or_else(count)?;
                    new_left = counted(new_left).ok_or_else(count)?;
                    lines.push(Line::Context(b"\n".to_vec()));
                }
                Some((b'-', content)) => {
                    old_left = counted(old_left).ok_or_else(count)?;
                    lines.push(Line::Removed(content.to_vec()));
                }
                Some((b'+', content)) => {
                    new_left = counted(new_left).ok_or_else(count)?;
                    lines.push(Line::Added(content.to_vec()));
                }
                Some((b'\\', _)) => self.no_newline(&mut lines)?,
                _ => return Err(self.malformed(Malformed::HunkLine)),
            }
            self.at += 1;
        }
        if self.line().starts_with(b"\\") {
            self.no_newline(&mut lines)?;
            self.at += 1;
        }
        Ok(Hunk { header, old_start, old_count, lines })
    }

    /// `\ No newline at end of file`: the line before it has no line end.
    fn no_newline(&self, lines: &mut [Line]) -> Result<(), PatchError> {
        let Some(last) = lines.last_mut() else {
            return Err(self.malformed(Malformed::StrayNoNewline));
        };
        let (Line::Context(content) | Line::Removed(content) | Line::Added(content)) = last;
        if content.last() == Some(&b'\n') {
            content.pop();
        }
        Ok(())
    }
}

/// Why a path after stripping may not be written, if it may not.
fn unsafe_reason(path: &str) -> Option<&'static str> {
    if path.is_empty() {
        Some("names nothing once its first part is stripped")
    } else if path.contains('\0') {
        Some("holds a NUL")
    } else if path.contains('\\') {
        Some("holds a backslash")
    } else if path.split('/').any(|part| part.is_empty()) {
        Some("has an empty part")
    } else if path.split('/').any(|part| part == "." || part == "..") {
        Some("holds `.` or `..`")
    } else if !archive::is_safe(path) {
        Some("would leave the source")
    } else {
        None
    }
}

/// A line without its line end, `\n` or `\r\n`.
fn trimmed(line: &[u8]) -> &[u8] {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    line.strip_suffix(b"\r").unwrap_or(line)
}

/// A name in double quotes as git writes it, and the bytes it took.
fn unquote(text: &[u8]) -> Option<(Vec<u8>, usize)> {
    let mut out = Vec::new();
    let mut at = 1;
    if text.first() != Some(&b'"') {
        return None;
    }
    loop {
        match *text.get(at)? {
            b'"' => return Some((out, at.checked_add(1)?)),
            b'\\' => {
                let escaped = *text.get(at.checked_add(1)?)?;
                let simple = match escaped {
                    b'a' => Some(7),
                    b'b' => Some(8),
                    b't' => Some(b'\t'),
                    b'n' => Some(b'\n'),
                    b'v' => Some(11),
                    b'f' => Some(12),
                    b'r' => Some(b'\r'),
                    b'"' => Some(b'"'),
                    b'\\' => Some(b'\\'),
                    _ => None,
                };
                if let Some(byte) = simple {
                    out.push(byte);
                    at = at.checked_add(2)?;
                } else {
                    let digits = text.get(at.checked_add(1)?..at.checked_add(4)?)?;
                    if !digits.iter().all(|digit| (b'0'..=b'7').contains(digit)) {
                        return None;
                    }
                    let value = digits
                        .iter()
                        .fold(0u32, |value, digit| value * 8 + u32::from(digit - b'0'));
                    out.push(u8::try_from(value).ok()?);
                    at = at.checked_add(4)?;
                }
            }
            byte => {
                out.push(byte);
                at = at.checked_add(1)?;
            }
        }
    }
}

/// `@@ -l[,c] +l[,c] @@`: the header itself, the old start and count, and the new count.
fn hunk_header(line: &[u8]) -> Option<(String, usize, usize, usize)> {
    let rest = line.strip_prefix(b"@@ -")?;
    // The text after the second `@@` is free and may be in any encoding.
    let end = rest.windows(3).position(|window| window == b" @@")?;
    let ranges = std::str::from_utf8(rest.get(..end)?).ok()?;
    let header = format!("@@ -{ranges} @@");
    let (old, new) = ranges.split_once(' ')?;
    let new = new.strip_prefix('+')?;
    let (old_start, old_count) = range(old)?;
    let (_, new_count) = range(new)?;
    Some((header, old_start, old_count, new_count))
}

fn range(text: &str) -> Option<(usize, usize)> {
    let number = |digits: &str| {
        let plain = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
        plain.then(|| digits.parse().ok()).flatten()
    };
    match text.split_once(',') {
        Some((start, count)) => Some((number(start)?, number(count)?)),
        None => Some((number(text)?, 1)),
    }
}

/// Applies the patches in order to the files of a source tree, which must
/// stay within `limit`. The entries come back sorted by path.
pub fn apply(
    entries: Vec<Entry>,
    patches: &[Patch],
    limit: Limit,
) -> Result<Vec<Entry>, PatchError> {
    apply_within(entries, patches, limit.bytes(), limit)
}

type Tree = BTreeMap<String, (Vec<u8>, bool)>;

fn apply_within(
    entries: Vec<Entry>,
    patches: &[Patch],
    bytes: u64,
    limit: Limit,
) -> Result<Vec<Entry>, PatchError> {
    check_count(patches.len())?;
    if patches.is_empty() {
        return Ok(entries);
    }
    let mut total =
        entries.iter().fold(0u64, |total, entry| total.saturating_add(entry.contents.len() as u64));
    let mut tree: Tree =
        entries.into_iter().map(|entry| (entry.path, (entry.contents, entry.executable))).collect();
    for patch in patches {
        let mut created = false;
        for file in &patch.files {
            created |= matches!(file.change, Change::Create(_));
            apply_file(&mut tree, patch, file, &mut total)?;
            if total > bytes {
                return Err(PatchError::TooLarge { patch: patch.name.clone(), limit });
            }
        }
        if created {
            let mut names = archive::Names::default();
            for path in tree.keys() {
                match names.add(path) {
                    Ok(()) => {}
                    Err(ArchiveError::CaseConflict(one, other)) => {
                        let patch = patch.name.clone();
                        return Err(PatchError::CaseConflict { patch, names: (one, other) });
                    }
                    Err(_) => {}
                }
            }
        }
    }
    Ok(tree
        .into_iter()
        .map(|(path, (contents, executable))| Entry { path, contents, executable })
        .collect())
}

fn apply_file(
    tree: &mut Tree,
    patch: &Patch,
    file: &FilePatch,
    total: &mut u64,
) -> Result<(), PatchError> {
    let named = |path: &str| (patch.name.clone(), path.to_owned());
    match &file.change {
        Change::Modify(path) => {
            let Some((contents, executable)) = tree.get_mut(path) else {
                let (patch, path) = named(path);
                return Err(PatchError::NoSuchFile { patch, path });
            };
            let patched = patched(contents, &file.hunks)
                .map_err(|failure| failure.into_error(patch, path, &file.hunks))?;
            *total =
                total.saturating_sub(contents.len() as u64).saturating_add(patched.len() as u64);
            *contents = patched;
            if let Some(mode) = file.executable {
                *executable = mode;
            }
        }
        Change::Create(path) => {
            if tree.contains_key(path) {
                let (patch, path) = named(path);
                return Err(PatchError::Exists { patch, path });
            }
            let blocked = |what, other: &str| {
                let (patch, path) = named(path);
                PatchError::Blocked { patch, path, what, other: other.to_owned() }
            };
            let mut ancestors =
                path.match_indices('/').map(|(at, _)| path.get(..at).unwrap_or_default());
            if let Some(file) = ancestors.find(|ancestor| tree.contains_key(*ancestor)) {
                return Err(blocked("the file", file));
            }
            let dir = format!("{path}/");
            if let Some((below, _)) =
                tree.range(dir.clone()..).next().filter(|(below, _)| below.starts_with(&dir))
            {
                return Err(blocked("files below it, such as", below));
            }
            let created = patched(&[], &file.hunks)
                .map_err(|failure| failure.into_error(patch, path, &file.hunks))?;
            *total = total.saturating_add(created.len() as u64);
            tree.insert(path.clone(), (created, file.executable.unwrap_or(false)));
        }
        Change::Delete(path) => {
            let Some((contents, _)) = tree.get(path) else {
                let (patch, path) = named(path);
                return Err(PatchError::NoSuchFile { patch, path });
            };
            let left = patched(contents, &file.hunks)
                .map_err(|failure| failure.into_error(patch, path, &file.hunks))?;
            if !left.is_empty() {
                let (patch, path) = named(path);
                return Err(PatchError::NotEmptied { patch, path });
            }
            *total = total.saturating_sub(contents.len() as u64);
            tree.remove(path);
        }
    }
    Ok(())
}

/// Why a hunk did not apply, without the names of the patch and the file.
#[derive(Debug, PartialEq, Eq)]
enum Failure {
    Mismatch { hunk: usize, line: usize, expected: Vec<u8>, found: Option<Vec<u8>> },
    PastEnd { hunk: usize, lines: usize },
    Order { hunk: usize },
}

impl Failure {
    fn into_error(self, patch: &Patch, path: &str, hunks: &[Hunk]) -> PatchError {
        let (patch, path) = (patch.name.clone(), path.to_owned());
        let header =
            |hunk: usize| hunks.get(hunk).map(|hunk| hunk.header.clone()).unwrap_or_default();
        match self {
            Self::Mismatch { hunk, line, expected, found } => PatchError::Mismatch {
                patch,
                path,
                hunk: hunk.saturating_add(1),
                header: header(hunk),
                line,
                expected: shown(Some(&expected)),
                found: shown(found.as_deref()),
            },
            Self::PastEnd { hunk, lines } => PatchError::PastEnd {
                patch,
                path,
                hunk: hunk.saturating_add(1),
                header: header(hunk),
                lines,
            },
            Self::Order { hunk } => PatchError::Order {
                patch,
                path,
                hunk: hunk.saturating_add(1),
                header: header(hunk),
            },
        }
    }
}

/// A line as an error shows it: quoted, with its line end and other control characters escaped.
fn shown(line: Option<&[u8]>) -> String {
    let Some(line) = line else { return "the end of the file".to_owned() };
    let text = String::from_utf8_lossy(line);
    if text.chars().count() > SHOWN_CHARS {
        let start: String = text.chars().take(SHOWN_CHARS).collect();
        format!("{start:?} …")
    } else {
        format!("{text:?}")
    }
}

/// The contents with the hunks applied, each exactly at the line it names.
fn patched(contents: &[u8], hunks: &[Hunk]) -> Result<Vec<u8>, Failure> {
    let lines: Vec<&[u8]> = contents.split_inclusive(|byte| *byte == b'\n').collect();
    let mut out = Vec::with_capacity(contents.len());
    let mut cursor = 0;
    for (index, hunk) in hunks.iter().enumerate() {
        // `-l,0` inserts after line l.
        let start =
            if hunk.old_count == 0 { hunk.old_start } else { hunk.old_start.saturating_sub(1) };
        if start < cursor {
            return Err(Failure::Order { hunk: index });
        }
        let Some(before) = lines.get(cursor..start) else {
            return Err(Failure::PastEnd { hunk: index, lines: lines.len() });
        };
        before.iter().for_each(|line| out.extend_from_slice(line));
        let mut at = start;
        for line in &hunk.lines {
            match line {
                Line::Context(expected) | Line::Removed(expected) => {
                    let found = lines.get(at).copied();
                    if found != Some(expected.as_slice()) {
                        return Err(Failure::Mismatch {
                            hunk: index,
                            line: at.saturating_add(1),
                            expected: expected.clone(),
                            found: found.map(<[u8]>::to_vec),
                        });
                    }
                    if matches!(line, Line::Context(_)) {
                        out.extend_from_slice(expected);
                    }
                    at = at.saturating_add(1);
                }
                Line::Added(added) => out.extend_from_slice(added),
            }
        }
        cursor = at;
    }
    lines.get(cursor..).unwrap_or_default().iter().for_each(|line| out.extend_from_slice(line));
    Ok(out)
}
