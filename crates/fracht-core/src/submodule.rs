//! The submodules of a git dependency: which repositories at which commits
//! fill which directories of its tree. The commit of the dependency fixes
//! them all, since each submodule is a gitlink in its tree.
//!
//! `.gitmodules` comes from the dependency, so everything in it is checked
//! here before fracht hands it to git or writes a file by it.

use std::collections::BTreeMap;
use std::fmt;

use crate::commit::CommitId;

/// How deeply submodules may nest below a dependency.
pub const MAX_DEPTH: usize = 16;
/// How many submodules a dependency may bring, nested ones included.
pub const MAX_COUNT: usize = 1024;

pub const GITMODULES: &str = ".gitmodules";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SubmoduleError {
    #[error("`git ls-tree` printed `{0}`, which fracht cannot read")]
    Listing(String),
    #[error("{GITMODULES}, line {line}: {message}")]
    Syntax { line: usize, message: &'static str },
    #[error("{GITMODULES} is not a regular file in the tree; fracht reads it only as one")]
    GitmodulesNotAFile,
    #[error(
        "the tree has a submodule at `{0}`, but no {GITMODULES} that says where it comes from\n  \
         git cannot fetch it either; add it to {GITMODULES} in the dependency's repository"
    )]
    NoGitmodules(String),
    #[error(
        "the tree has a submodule at `{0}`, which {GITMODULES} does not name\n  \
         git cannot fetch it either; add it to {GITMODULES} in the dependency's repository"
    )]
    Undeclared(String),
    #[error("{GITMODULES} names no `url` for the submodule at `{0}`")]
    NoUrl(String),
    #[error("{GITMODULES} names two submodules at `{0}`")]
    TwoEntries(String),
    #[error("the submodule path `{path}` {reason}, so fracht does not write it")]
    Path { path: String, reason: PathProblem },
    #[error("the submodule at `{path}` has the URL `{url}`, {reason}")]
    Url { path: String, url: String, reason: UrlProblem },
    #[error(
        "the submodule at `{path}` lies below the symbolic link `{link}`; fracht writes no \
         file through a link"
    )]
    BelowLink { path: String, link: String },
    #[error("the submodule at `{path}` overlaps `{other}` of the tree")]
    Overlap { path: String, other: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathProblem {
    Empty,
    Absolute,
    Dots,
    GitDir,
    Character,
}

impl fmt::Display for PathProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "is empty or has an empty component",
            Self::Absolute => "is absolute",
            Self::Dots => "has a `.` or `..` component",
            Self::GitDir => "names `.git` or lies inside it",
            Self::Character => "has a backslash or a control character",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlProblem {
    Empty,
    Option,
    Control,
    Helper(String),
    Scheme(String),
    Host,
    RelativePath,
    LocalFromNetwork,
    Escapes,
    RelativeToRelative,
}

impl fmt::Display for UrlProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("which is empty"),
            Self::Option => f.write_str("which git would read as an option"),
            Self::Control => f.write_str("which has a control character"),
            Self::Helper(helper) => write!(
                f,
                "which names the remote helper `{helper}`, which may run any command, instead \
                 of a repository"
            ),
            Self::Scheme(scheme) => write!(
                f,
                "whose scheme `{scheme}` is none of https, http, ssh and git; git would hand \
                 it to a remote helper"
            ),
            Self::Host => {
                f.write_str("whose host starts with `-`, which ssh would read as an option")
            }
            Self::RelativePath => f.write_str(
                "a relative path that does not start with `./` or `../`, which git would take \
                 from the current directory",
            ),
            Self::LocalFromNetwork => f.write_str(
                "a local path or file:// URL, which a dependency fetched over the network may \
                 not name: it would read the repositories of this machine",
            ),
            Self::Escapes => {
                f.write_str("whose `..` climb above the host or the root of the dependency's URL")
            }
            Self::RelativeToRelative => f.write_str(
                "relative to the dependency's URL, which is a relative path; give the \
                 dependency an absolute path or a URL",
            ),
        }
    }
}

/// A path inside the tree of a dependency, where a submodule's files go.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SubmodulePath(String);

impl SubmodulePath {
    pub fn parse(path: &str) -> Result<Self, SubmoduleError> {
        let problem = |reason| Err(SubmoduleError::Path { path: path.to_owned(), reason });
        if path.chars().any(|c| c == '\\' || c.is_control()) {
            return problem(PathProblem::Character);
        }
        if path.starts_with('/') {
            return problem(PathProblem::Absolute);
        }
        for part in path.split('/') {
            match part {
                "" => return problem(PathProblem::Empty),
                "." | ".." => return problem(PathProblem::Dots),
                // Windows and macOS also open `.GIT`, `.git.` and `.git ` as `.git`.
                _ if part.trim_end_matches(['.', ' ']).eq_ignore_ascii_case(".git") => {
                    return problem(PathProblem::GitDir);
                }
                _ => {}
            }
        }
        Ok(Self(path.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SubmodulePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What `git ls-tree -r -z <commit>` says about a tree.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Tree {
    /// Path and commit of each submodule, sorted by path.
    pub gitlinks: Vec<(String, CommitId)>,
    /// The blob id of `.gitmodules` at the top of the tree.
    pub gitmodules: Option<String>,
    links: Vec<String>,
    others: Vec<String>,
}

impl Tree {
    pub fn parse(listing: &[u8]) -> Result<Self, SubmoduleError> {
        let mut tree = Self::default();
        for record in listing.split(|&byte| byte == 0).filter(|record| !record.is_empty()) {
            let text = String::from_utf8_lossy(record);
            let unreadable = || SubmoduleError::Listing(text.clone().into_owned());
            let (meta, path) = text.split_once('\t').ok_or_else(unreadable)?;
            let mut fields = meta.split(' ');
            let (Some(mode), Some(kind), Some(object), None) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                return Err(unreadable());
            };
            match (mode, kind) {
                ("160000", "commit") => {
                    if std::str::from_utf8(record).is_err() {
                        return Err(unreadable());
                    }
                    let commit = object.parse().map_err(|_| unreadable())?;
                    tree.gitlinks.push((path.to_owned(), commit));
                }
                (_, "blob") if path == GITMODULES => {
                    if !matches!(mode, "100644" | "100755") {
                        return Err(SubmoduleError::GitmodulesNotAFile);
                    }
                    // Handed to `git cat-file`, so it must not read as an option.
                    object.parse::<CommitId>().map_err(|_| unreadable())?;
                    tree.gitmodules = Some(object.to_owned());
                }
                ("120000", "blob") => tree.links.push(path.to_owned()),
                (_, "blob") => tree.others.push(path.to_owned()),
                _ => return Err(unreadable()),
            }
        }
        tree.gitlinks.sort();
        Ok(tree)
    }
}

/// A submodule as `.gitmodules` declares it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Declared {
    pub name: String,
    pub path: Option<String>,
    pub url: Option<String>,
}

/// The `[submodule "<name>"]` sections of a `.gitmodules` file, which is in
/// the syntax of git's configuration files. Other sections and keys are
/// ignored, as git ignores them there; the last value of a key wins.
pub fn parse_gitmodules(text: &str) -> Result<Vec<Declared>, SubmoduleError> {
    let mut declared: BTreeMap<String, Declared> = BTreeMap::new();
    let mut section: Option<String> = None;
    for (line, key, value) in config_entries(text)? {
        match key {
            Item::Section(name, subsection) => {
                section = (name == "submodule").then_some(subsection).flatten();
            }
            Item::Key(key) => {
                let Some(name) = &section else { continue };
                let entry = declared
                    .entry(name.clone())
                    .or_insert_with(|| Declared { name: name.clone(), ..Declared::default() });
                let value = value.ok_or(SubmoduleError::Syntax {
                    line,
                    message: "`path` and `url` need a value",
                });
                match key.as_str() {
                    "path" => entry.path = Some(value?),
                    "url" => entry.url = Some(value?),
                    _ => {}
                }
            }
        }
    }
    Ok(declared.into_values().collect())
}

enum Item {
    Section(String, Option<String>),
    Key(String),
}

/// Each section header and key with its line and value, in order.
fn config_entries(text: &str) -> Result<Vec<(usize, Item, Option<String>)>, SubmoduleError> {
    let mut items = Vec::new();
    let mut chars = text.chars().peekable();
    let mut line = 1;
    let error = |line, message| SubmoduleError::Syntax { line, message };
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some_and(|c| {
            if c == '\n' {
                line += 1;
            }
            true
        }) {}
        let Some(c) = chars.next() else { break };
        match c {
            '#' | ';' => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        line += 1;
                        break;
                    }
                }
            }
            '[' => {
                let mut name = String::new();
                let mut subsection = None;
                loop {
                    match chars.next() {
                        Some(']') => break,
                        Some('"') if subsection.is_none() => {
                            if !name.ends_with(' ') {
                                return Err(error(line, "a section header has a stray `\"`"));
                            }
                            let mut sub = String::new();
                            loop {
                                match chars.next() {
                                    Some('"') => break,
                                    Some('\\') => match chars.next() {
                                        Some('\n') | None => {
                                            return Err(error(
                                                line,
                                                "a section name is not closed",
                                            ));
                                        }
                                        Some(c) => sub.push(c),
                                    },
                                    Some('\n') | None => {
                                        return Err(error(line, "a section name is not closed"));
                                    }
                                    Some(c) => sub.push(c),
                                }
                            }
                            if chars.next() != Some(']') {
                                return Err(error(line, "a section header does not end with `]`"));
                            }
                            subsection = Some(sub);
                            break;
                        }
                        Some(c) if c.is_ascii_alphanumeric() || "-. ".contains(c) => name.push(c),
                        _ => {
                            return Err(error(
                                line,
                                "a section header is not closed or has a stray character",
                            ));
                        }
                    }
                }
                let name = name.trim().to_ascii_lowercase();
                let (name, subsection) = match subsection {
                    Some(sub) => (name, Some(sub)),
                    // The old form `[section.subsection]`.
                    None => match name.split_once('.') {
                        Some((name, sub)) => (name.to_owned(), Some(sub.to_owned())),
                        None => (name, None),
                    },
                };
                if name.contains(' ') || name.is_empty() {
                    return Err(error(line, "a section header has a stray character"));
                }
                items.push((line, Item::Section(name, subsection), None));
            }
            c if c.is_ascii_alphabetic() => {
                let mut key = String::from(c.to_ascii_lowercase());
                while let Some(c) = chars.next_if(|c| c.is_ascii_alphanumeric() || *c == '-') {
                    key.push(c.to_ascii_lowercase());
                }
                while chars.next_if(|c| *c == ' ' || *c == '\t').is_some() {}
                let at = line;
                let value = if chars.next_if_eq(&'=').is_some() {
                    Some(config_value(&mut chars, &mut line)?)
                } else {
                    match chars.peek() {
                        None | Some('\n' | '#' | ';') => None,
                        Some(_) => {
                            return Err(error(
                                line,
                                "a key is followed by neither `=` nor the end of the line",
                            ));
                        }
                    }
                };
                items.push((at, Item::Key(key), value));
            }
            _ => return Err(error(line, "a line starts with neither a key nor `[`")),
        }
    }
    Ok(items)
}

/// The value after `=`, up to the end of the line or a comment outside quotes.
fn config_value(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    line: &mut usize,
) -> Result<String, SubmoduleError> {
    let mut value = String::new();
    // Where trailing whitespace outside quotes starts, to cut it off.
    let mut kept = 0;
    let mut quoted = false;
    while chars.next_if(|c| *c == ' ' || *c == '\t').is_some() {}
    loop {
        match chars.peek().copied() {
            None => break,
            Some('\n') if !quoted => break,
            Some('#' | ';') if !quoted => break,
            Some(_) => {}
        }
        let Some(c) = chars.next() else { break };
        match c {
            '"' => {
                quoted = !quoted;
                kept = value.len();
            }
            '\\' => {
                let escaped = match chars.next() {
                    Some('\n') => {
                        *line += 1;
                        continue;
                    }
                    Some('n') => '\n',
                    Some('t') => '\t',
                    Some('b') => '\u{8}',
                    Some(c @ ('"' | '\\')) => c,
                    _ => {
                        return Err(SubmoduleError::Syntax {
                            line: *line,
                            message: "a value has an unknown escape",
                        });
                    }
                };
                value.push(escaped);
                kept = value.len();
            }
            '\n' => {
                return Err(SubmoduleError::Syntax {
                    line: *line,
                    message: "a quote is not closed",
                });
            }
            c => {
                value.push(c);
                if quoted || !c.is_whitespace() {
                    kept = value.len();
                }
            }
        }
    }
    if quoted {
        return Err(SubmoduleError::Syntax { line: *line, message: "a quote is not closed" });
    }
    value.truncate(kept);
    Ok(value)
}

/// A submodule to fetch: the repository at `url`, at `commit`, into `path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submodule {
    pub path: SubmodulePath,
    pub url: String,
    pub commit: CommitId,
}

/// The submodules of a tree whose repository is at `parent_url`, sorted by
/// path. A `.gitmodules` entry without a gitlink is left out, as git leaves it.
pub fn submodules(
    parent_url: &str,
    tree: &Tree,
    gitmodules: Option<&str>,
) -> Result<Vec<Submodule>, SubmoduleError> {
    if tree.gitlinks.is_empty() {
        return Ok(Vec::new());
    }
    let declared = match gitmodules {
        Some(text) => parse_gitmodules(text)?,
        None => Vec::new(),
    };
    let mut submodules = Vec::new();
    for (path, commit) in &tree.gitlinks {
        let path = SubmodulePath::parse(path)?;
        check_place(&path, tree)?;
        if gitmodules.is_none() {
            return Err(SubmoduleError::NoGitmodules(path.0));
        }
        let mut matching = declared.iter().filter(|entry| {
            entry.path.as_deref().map(|p| p.trim_end_matches('/')) == Some(path.as_str())
        });
        let entry = matching.next().ok_or_else(|| SubmoduleError::Undeclared(path.0.clone()))?;
        if matching.next().is_some() {
            return Err(SubmoduleError::TwoEntries(path.0));
        }
        let written = entry.url.as_deref().ok_or_else(|| SubmoduleError::NoUrl(path.0.clone()))?;
        let url_error =
            |reason| SubmoduleError::Url { path: path.0.clone(), url: written.to_owned(), reason };
        let url = resolve_url(parent_url, written).map_err(url_error)?;
        check_url(&url, is_local(parent_url)).map_err(url_error)?;
        submodules.push(Submodule { path, url, commit: commit.clone() });
    }
    Ok(submodules)
}

fn check_place(path: &SubmodulePath, tree: &Tree) -> Result<(), SubmoduleError> {
    let below = |dir: &str| path.0.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'));
    if let Some(link) = tree.links.iter().find(|link| below(link)) {
        return Err(SubmoduleError::BelowLink { path: path.0.clone(), link: link.clone() });
    }
    let inside = |other: &str| {
        other == path.0 || other.strip_prefix(&path.0).is_some_and(|rest| rest.starts_with('/'))
    };
    let gitlinks = tree.gitlinks.iter().map(|(other, _)| other).filter(|other| **other != path.0);
    let others = tree.links.iter().chain(&tree.others).chain(gitlinks);
    let mut overlapping = others.filter(|other| inside(other) || below(other));
    // A tree with two entries of one name lists the gitlink's own path twice.
    let duplicates = tree.gitlinks.iter().filter(|(other, _)| *other == path.0).count();
    if let Some(other) = overlapping.next() {
        return Err(SubmoduleError::Overlap { path: path.0.clone(), other: other.clone() });
    }
    if duplicates > 1 {
        return Err(SubmoduleError::Overlap { path: path.0.clone(), other: path.0.clone() });
    }
    Ok(())
}

/// Whether git reads `url` as a path or `file://` URL of this machine.
pub fn is_local(url: &str) -> bool {
    if let Some((scheme, _)) = url.split_once("://") {
        return scheme.eq_ignore_ascii_case("file");
    }
    // As git's `url_is_local_not_ssh`: `host:path` is ssh unless a `/` comes first.
    match (url.find(':'), url.find('/')) {
        (None, _) => true,
        (Some(colon), Some(slash)) => slash < colon,
        (Some(_), None) => false,
    }
}

/// A URL that starts with `./` or `../` is relative to the parent's URL, as
/// git takes it: `./x` below it, `../x` next to it. Others stay as they are.
pub fn resolve_url(parent: &str, url: &str) -> Result<String, UrlProblem> {
    let relative = url == "." || url == ".." || url.starts_with("./") || url.starts_with("../");
    if !relative {
        return Ok(url.to_owned());
    }
    let parent = parent.trim_end_matches('/');
    let (base, path) = if let Some(at) = parent.find("://") {
        let after = &parent[at + 3..];
        let host_end = after.find('/').map_or(parent.len(), |slash| at + 3 + slash);
        (&parent[..host_end], parent[host_end..].trim_start_matches('/'))
    } else if is_local(parent) {
        if !parent.starts_with('/') {
            return Err(UrlProblem::RelativeToRelative);
        }
        ("", parent.trim_start_matches('/'))
    } else {
        // `host:path` or `host:/path`.
        let colon = parent.find(':').unwrap_or(parent.len());
        let rooted = parent[colon + 1..].starts_with('/');
        let base_end = if rooted { colon + 2 } else { colon + 1 };
        (
            &parent[..base_end.min(parent.len())],
            parent[base_end.min(parent.len())..].trim_start_matches('/'),
        )
    };
    let mut parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    for part in url.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop().ok_or(UrlProblem::Escapes)?;
            }
            part => parts.push(part),
        }
    }
    if parts.is_empty() {
        return Err(UrlProblem::Escapes);
    }
    let joined = parts.join("/");
    Ok(if base.is_empty() {
        format!("/{joined}")
    } else if base.ends_with(':') || (base.ends_with('/') && !base.ends_with("://")) {
        format!("{base}{joined}")
    } else {
        format!("{base}/{joined}")
    })
}

/// Refuses what git would read as an option or run as a command, and local
/// repositories where the parent is not local itself: git refuses those
/// for submodules too since CVE-2022-39253.
pub fn check_url(url: &str, parent_is_local: bool) -> Result<(), UrlProblem> {
    if url.is_empty() {
        return Err(UrlProblem::Empty);
    }
    if url.starts_with('-') {
        return Err(UrlProblem::Option);
    }
    if url.chars().any(char::is_control) {
        return Err(UrlProblem::Control);
    }
    let scheme_end = url
        .char_indices()
        .find(|&(at, c)| {
            !(c.is_ascii_alphabetic() || (at > 0 && (c.is_ascii_digit() || "+-.".contains(c))))
        })
        .map_or(url.len(), |(at, _)| at);
    if scheme_end > 0 && url[scheme_end..].starts_with("::") {
        return Err(UrlProblem::Helper(url[..scheme_end].to_owned()));
    }
    let local = if let Some((scheme, rest)) = url.split_once("://") {
        let scheme = scheme.to_ascii_lowercase();
        if !matches!(
            scheme.as_str(),
            "https" | "http" | "ssh" | "git" | "git+ssh" | "ssh+git" | "file"
        ) {
            return Err(UrlProblem::Scheme(scheme));
        }
        let authority = rest.split('/').next().unwrap_or_default();
        let host = authority.rsplit('@').next().unwrap_or_default();
        if authority.starts_with('-') || host.starts_with('-') {
            return Err(UrlProblem::Host);
        }
        scheme == "file"
    } else if is_local(url) {
        if !url.starts_with('/') {
            return Err(UrlProblem::RelativePath);
        }
        true
    } else {
        let host = url.split(':').next().unwrap_or_default();
        if host.rsplit('@').next().unwrap_or_default().starts_with('-') {
            return Err(UrlProblem::Host);
        }
        false
    };
    if local && !parent_is_local {
        return Err(UrlProblem::LocalFromNetwork);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "1111111111111111111111111111111111111111";
    const B: &str = "2222222222222222222222222222222222222222";

    fn tree(lines: &[&str]) -> Tree {
        let listing: Vec<u8> =
            lines.iter().flat_map(|line| format!("{line}\0").into_bytes()).collect();
        Tree::parse(&listing).unwrap()
    }

    #[test]
    fn a_listing_gives_gitlinks_and_gitmodules() {
        let tree = tree(&[
            "100644 blob 3333333333333333333333333333333333333333\t.gitmodules",
            &format!("160000 commit {B}\tvendor/z"),
            "100755 blob 4444444444444444444444444444444444444444\trun.sh",
            &format!("160000 commit {A}\tlib a"),
            "100644 blob 5555555555555555555555555555555555555555\tsrc/.gitmodules",
        ]);
        assert_eq!(tree.gitmodules.as_deref(), Some("3333333333333333333333333333333333333333"));
        assert_eq!(
            tree.gitlinks,
            [("lib a".to_owned(), A.parse().unwrap()), ("vendor/z".to_owned(), B.parse().unwrap())]
        );
        assert_eq!(Tree::parse(b"").unwrap(), Tree::default());
        for bad in ["junk", "160000 commit HEAD\tx", "040000 tree 1\tx"] {
            assert!(
                matches!(Tree::parse(bad.as_bytes()), Err(SubmoduleError::Listing(_))),
                "{bad}"
            );
        }
        let link = "120000 blob 3333333333333333333333333333333333333333\t.gitmodules";
        assert_eq!(Tree::parse(link.as_bytes()), Err(SubmoduleError::GitmodulesNotAFile));
    }

    #[test]
    fn gitmodules_reads_as_git_reads_its_config() {
        let text = "# comment\n\
            [submodule \"lib\"]\n\
            \tpath = libs/lib\n\
            \tURL = https://example.com/lib.git ; trailing comment\n\
            \tupdate = none\n\
            \tshallow\n\
            [core]\n\
            \tpath = ignored\n\
            [submodule \"we \\\"ird\\\\\"] path = \"two  words\"  # c\n\
            \turl = ../x\\\n.git\n\
            [submodule.old]\n\
            path = old\n\
            path = older\n\
            url = \"a#b\"\n";
        assert_eq!(
            parse_gitmodules(text).unwrap(),
            [
                Declared {
                    name: "lib".to_owned(),
                    path: Some("libs/lib".to_owned()),
                    url: Some("https://example.com/lib.git".to_owned()),
                },
                Declared {
                    name: "old".to_owned(),
                    path: Some("older".to_owned()),
                    url: Some("a#b".to_owned()),
                },
                Declared {
                    name: "we \"ird\\".to_owned(),
                    path: Some("two  words".to_owned()),
                    url: Some("../x.git".to_owned()),
                },
            ]
        );
        for (bad, line) in [
            ("[submodule \"x\"\n", 1),
            ("\n[submodule \"x]\n", 2),
            ("[submodule \"x\"]\npath = \"open\n", 2),
            ("[submodule \"x\"]\npath = a\\q\n", 2),
            ("[submodule \"x\"]\n\npath\n", 3),
            ("= x\n", 1),
            ("[submodule \"x\"]\npath x\n", 2),
        ] {
            match parse_gitmodules(bad) {
                Err(SubmoduleError::Syntax { line: at, .. }) => assert_eq!(at, line, "{bad:?}"),
                other => panic!("{bad:?}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_submodule_path_stays_inside_the_tree() {
        for good in ["lib", "third party/lib", ".github/x", "a/.gitx", "a/git"] {
            assert_eq!(SubmodulePath::parse(good).unwrap().as_str(), good);
        }
        for (bad, reason) in [
            ("", PathProblem::Empty),
            ("a//b", PathProblem::Empty),
            ("a/", PathProblem::Empty),
            ("/etc", PathProblem::Absolute),
            ("..", PathProblem::Dots),
            ("a/../../b", PathProblem::Dots),
            ("./a", PathProblem::Dots),
            (".git", PathProblem::GitDir),
            (".git/hooks", PathProblem::GitDir),
            ("a/.GIT", PathProblem::GitDir),
            (".git. ", PathProblem::GitDir),
            ("a\\..\\b", PathProblem::Character),
            ("a\nb", PathProblem::Character),
        ] {
            let error = SubmoduleError::Path { path: bad.to_owned(), reason };
            assert_eq!(SubmodulePath::parse(bad), Err(error), "{bad:?}");
        }
    }

    #[test]
    fn relative_urls_resolve_against_the_parent_as_git_does() {
        let resolved = |parent: &str, url: &str| resolve_url(parent, url);
        let ok = |text: &str| Ok(text.to_owned());
        assert_eq!(
            resolved("https://h.example/g/repo.git", "../other.git"),
            ok("https://h.example/g/other.git")
        );
        assert_eq!(
            resolved("https://h.example/g/repo.git/", "./x"),
            ok("https://h.example/g/repo.git/x")
        );
        assert_eq!(resolved("https://h.example/g/repo.git", "../../x"), ok("https://h.example/x"));
        assert_eq!(
            resolved("https://h.example/g/repo.git", "../../../x"),
            Err(UrlProblem::Escapes)
        );
        assert_eq!(resolved("https://h.example/g/repo.git", "../../.."), Err(UrlProblem::Escapes));
        assert_eq!(
            resolved("https://h.example/g/repo.git", "../a/../../../x"),
            Err(UrlProblem::Escapes)
        );
        assert_eq!(
            resolved("https://h.example/g/repo.git", "../a/./b/../c"),
            ok("https://h.example/g/a/c")
        );
        assert_eq!(
            resolved("git@h.example:group/repo.git", "../other.git"),
            ok("git@h.example:group/other.git")
        );
        assert_eq!(resolved("git@h.example:group/repo.git", "../../x"), ok("git@h.example:x"));
        assert_eq!(
            resolved("git@h.example:group/repo.git", "../../../x"),
            Err(UrlProblem::Escapes)
        );
        assert_eq!(resolved("h.example:/srv/repo.git", "../x"), ok("h.example:/srv/x"));
        assert_eq!(resolved("/srv/git/repo", "../x"), ok("/srv/git/x"));
        assert_eq!(resolved("/srv/git/repo", "../../../x"), ok("/x"));
        assert_eq!(resolved("/srv/git/repo", "../../../../x"), Err(UrlProblem::Escapes));
        assert_eq!(resolved("file:///srv/git/repo", "./sub"), ok("file:///srv/git/repo/sub"));
        assert_eq!(resolved("repo", "../x"), Err(UrlProblem::RelativeToRelative));
        assert_eq!(resolved("anything", "https://h.example/x"), ok("https://h.example/x"));
    }

    #[test]
    fn urls_that_run_commands_or_read_this_machine_are_refused() {
        for good in [
            "https://h.example/x.git",
            "HTTP://h.example/x",
            "ssh://git@h.example/x",
            "git://h.example/x",
            "git@h.example:x.git",
        ] {
            assert_eq!(check_url(good, false), Ok(()), "{good}");
        }
        for (bad, problem) in [
            ("", UrlProblem::Empty),
            ("--upload-pack=touch x", UrlProblem::Option),
            ("https://h.example/x\n", UrlProblem::Control),
            ("ext::sh -c touch% x", UrlProblem::Helper("ext".to_owned())),
            ("fd::3", UrlProblem::Helper("fd".to_owned())),
            ("foo://h.example/x", UrlProblem::Scheme("foo".to_owned())),
            ("ssh://-oProxyCommand=touch%20x/y", UrlProblem::Host),
            ("ssh://u@-oProxyCommand=x/y", UrlProblem::Host),
            ("u@-oProxyCommand=x:y", UrlProblem::Host),
            ("lib.git", UrlProblem::RelativePath),
            ("/home/u/.ssh", UrlProblem::LocalFromNetwork),
            ("file:///etc", UrlProblem::LocalFromNetwork),
            ("FILE:///etc", UrlProblem::LocalFromNetwork),
        ] {
            assert_eq!(check_url(bad, false), Err(problem), "{bad:?}");
        }
        assert_eq!(check_url("/srv/git/x", true), Ok(()));
        assert_eq!(check_url("file:///srv/git/x", true), Ok(()));
        assert_eq!(check_url("ext::sh", true), Err(UrlProblem::Helper("ext".to_owned())));
    }

    #[test]
    fn gitlinks_are_matched_to_gitmodules_by_path() {
        let gitmodules = "[submodule \"a\"]\npath = a\nurl = ../a.git\n\
                          [submodule \"unused\"]\npath = gone\nurl = https://h.example/gone\n";
        let listed = tree(&[&format!("160000 commit {A}\ta")]);
        let parent = "https://h.example/g/repo.git";
        assert_eq!(
            submodules(parent, &listed, Some(gitmodules)).unwrap(),
            [Submodule {
                path: SubmodulePath::parse("a").unwrap(),
                url: "https://h.example/g/a.git".to_owned(),
                commit: A.parse().unwrap(),
            }]
        );
        assert_eq!(submodules(parent, &Tree::default(), Some("[")), Ok(Vec::new()));
        assert_eq!(
            submodules(parent, &listed, None),
            Err(SubmoduleError::NoGitmodules("a".to_owned()))
        );
        let other = tree(&[&format!("160000 commit {A}\tb")]);
        assert_eq!(
            submodules(parent, &other, Some(gitmodules)),
            Err(SubmoduleError::Undeclared("b".to_owned()))
        );
        let twice = "[submodule \"a\"]\npath = a\nurl = x\n[submodule \"b\"]\npath = a/\nurl = y\n";
        assert_eq!(
            submodules(parent, &listed, Some(twice)),
            Err(SubmoduleError::TwoEntries("a".to_owned()))
        );
        assert_eq!(
            submodules(parent, &listed, Some("[submodule \"a\"]\npath = a\n")),
            Err(SubmoduleError::NoUrl("a".to_owned()))
        );
        let local = "[submodule \"a\"]\npath = a\nurl = /srv/a\n";
        assert!(matches!(
            submodules(parent, &listed, Some(local)),
            Err(SubmoduleError::Url { reason: UrlProblem::LocalFromNetwork, .. })
        ));
        assert!(submodules("/srv/g", &listed, Some(local)).is_ok());
        let escaping = "[submodule \"a\"]\npath = a\nurl = ../../../x\n";
        assert!(matches!(
            submodules(parent, &listed, Some(escaping)),
            Err(SubmoduleError::Url { reason: UrlProblem::Escapes, .. })
        ));
    }

    #[test]
    fn a_submodule_is_never_written_through_a_link_or_over_a_file() {
        let gitmodules = Some("[submodule \"a\"]\npath = link/a\nurl = https://h.example/a\n");
        let parent = "https://h.example/g";
        let linked = tree(&[
            "120000 blob 3333333333333333333333333333333333333333\tlink",
            &format!("160000 commit {A}\tlink/a"),
        ]);
        assert_eq!(
            submodules(parent, &linked, gitmodules),
            Err(SubmoduleError::BelowLink { path: "link/a".to_owned(), link: "link".to_owned() })
        );
        let filled = tree(&[
            "100644 blob 3333333333333333333333333333333333333333\tlink/a/x.h",
            &format!("160000 commit {A}\tlink/a"),
        ]);
        assert_eq!(
            submodules(parent, &filled, gitmodules),
            Err(SubmoduleError::Overlap {
                path: "link/a".to_owned(),
                other: "link/a/x.h".to_owned()
            })
        );
        let twice =
            tree(&[&format!("160000 commit {A}\tlink/a"), &format!("160000 commit {B}\tlink/a")]);
        assert!(matches!(
            submodules(parent, &twice, gitmodules),
            Err(SubmoduleError::Overlap { .. })
        ));
        let escaping = tree(&[&format!("160000 commit {A}\t../a")]);
        assert!(matches!(
            submodules(parent, &escaping, gitmodules),
            Err(SubmoduleError::Path { reason: PathProblem::Dots, .. })
        ));
    }
}
