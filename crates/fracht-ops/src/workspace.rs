//! Finds the workspace a package belongs to, its members, and what a
//! member takes from it.

use std::path::{Path, PathBuf};

use fracht_core::brand;
use fracht_core::message;
use fracht_core::pattern;
use fracht_core::workspace::{self as core, InheritError, Membership, RootTables, WorkspaceTable};

use crate::fsx::{self, IoError};
use crate::package::{self, OWN_DIRS, PackageError};

/// A workspace: the directory of its top manifest and its members.
#[derive(Clone, Debug)]
pub struct Workspace {
    pub root: PathBuf,
    pub table: WorkspaceTable,
    /// The tables only the top manifest has a say in.
    pub root_tables: RootTables,
    /// Whether the top manifest is a package as well, and so a member.
    pub top_is_package: bool,
    /// The directories of the members, sorted; the top's among them if it is a package.
    pub members: Vec<PathBuf>,
}

/// Where a command runs.
#[derive(Clone, Debug)]
pub enum Found {
    /// A package in no workspace, or one that its workspace excludes.
    Package(PathBuf),
    Workspace {
        workspace: Box<Workspace>,
        /// The member the command was started in, unless it was started at the top.
        started_in: Option<PathBuf>,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum WorkspaceError {
    #[error(transparent)]
    Package(#[from] PackageError),
    #[error("{}: {source}", path.display())]
    Table { path: PathBuf, source: core::WorkspaceError },
    #[error(
        "{}: {source}\n  a {manifest} with [workspace] and no [package] may only have [workspace], [conan], [libraries], [profile], [patch] and [override]",
        path.display(),
        manifest = brand::MANIFEST_FILE
    )]
    Virtual { path: PathBuf, source: toml::de::Error },
    #[error(
        "{} is below the workspace in {}, but is neither a member nor excluded\n  \
         add \"{relative}\" to `members` under [workspace] in {}, \
         or to `exclude` there to keep it a package of its own",
        package.display(),
        top.display(),
        top.join(brand::MANIFEST_FILE).display()
    )]
    NotAMember { package: PathBuf, top: PathBuf, relative: String },
    #[error(
        "the workspace in {} is a member of the workspace in {}\n  \
         a workspace cannot hold another: remove [workspace] from {}, \
         or add \"{relative}\" to `exclude` under [workspace] in {}",
        inner.display(),
        outer.display(),
        inner.join(brand::MANIFEST_FILE).display(),
        outer.join(brand::MANIFEST_FILE).display()
    )]
    Nested { inner: PathBuf, outer: PathBuf, relative: String },
    #[error(
        "`members` under [workspace] in {} names \"{entry}\", but {} has no {manifest}\n  \
         create the package there with `{tool} new {entry}`, or remove the entry",
        top.join(brand::MANIFEST_FILE).display(),
        dir.display(),
        manifest = brand::MANIFEST_FILE,
        tool = brand::TOOL_NAME
    )]
    MissingMember { top: PathBuf, entry: String, dir: PathBuf },
    #[error(
        "the members in {} and {} are both called `{name}`\n  \
         the members of a workspace share one {lock}, which holds one package of each name; rename one of them",
        first.display(),
        second.display(),
        lock = brand::LOCK_FILE
    )]
    SameName { name: String, first: PathBuf, second: PathBuf },
    #[error(
        "[{table}] of member `{member}` is not read: in a workspace only the {manifest} at its top has [{table}]\n  \
         move it to {}, where it applies to every member",
        top.display(),
        manifest = brand::MANIFEST_FILE
    )]
    MemberReplacement { table: &'static str, member: String, top: PathBuf },
    #[error(transparent)]
    Io(#[from] IoError),
}

fn canonical(dir: &Path) -> PathBuf {
    dir.canonicalize().unwrap_or_else(|_| dir.to_owned())
}

/// `dir` relative to `top`, with `/` between names, `.` for `top` itself;
/// `None` if `dir` is not at or below `top`.
fn relative(dir: &Path, top: &Path) -> Option<String> {
    let below = dir.strip_prefix(top).ok()?;
    let names: Vec<String> =
        below.components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect();
    Some(if names.is_empty() { ".".to_owned() } else { names.join("/") })
}

/// The `[workspace]` of the manifest in `dir`, if it has one.
fn table_in(dir: &Path) -> Result<Option<WorkspaceTable>, WorkspaceError> {
    let path = dir.join(brand::MANIFEST_FILE);
    if !path.is_file() {
        return Ok(None);
    }
    let text = fsx::read_small_text(&path, fsx::Small::MANIFEST)?;
    // A manifest that is no valid TOML is reported when it is read as a package.
    if text.parse::<toml::Table>().is_err() {
        return Ok(None);
    }
    WorkspaceTable::parse(&text).map_err(|source| WorkspaceError::Table { path, source })
}

/// How a package in `dir` stands to the nearest workspace above it: the top's
/// directory and table, `dir` relative to it, and whether the top makes it a member.
pub fn standing(dir: &Path) -> Result<Option<Standing>, WorkspaceError> {
    // The package may not be created yet.
    let dir = dir
        .ancestors()
        .find_map(|existing| {
            let below = dir.strip_prefix(existing).ok()?;
            existing.canonicalize().ok().map(|canonical| canonical.join(below))
        })
        .unwrap_or_else(|| dir.to_owned());
    let Some(parent) = dir.parent() else { return Ok(None) };
    let Some((top, table)) = enclosing(parent)? else { return Ok(None) };
    let Some(relative) = relative(&dir, &top) else { return Ok(None) };
    let membership = table.membership(&relative);
    Ok(Some(Standing { top, relative, membership, table }))
}

pub struct Standing {
    pub top: PathBuf,
    pub relative: String,
    pub membership: Membership,
    pub table: WorkspaceTable,
}

/// The nearest workspace at or above `dir`: its top's directory and table.
pub fn enclosing(dir: &Path) -> Result<Option<(PathBuf, WorkspaceTable)>, WorkspaceError> {
    let dir = canonical(dir);
    for ancestor in dir.ancestors() {
        if let Some(table) = table_in(ancestor)? {
            return Ok(Some((ancestor.to_owned(), table)));
        }
    }
    Ok(None)
}

/// Finds the package or workspace that a command started in `start` acts on.
pub fn find(start: &Path) -> Result<Found, WorkspaceError> {
    let located = package::locate(start)?;
    let dir = canonical(&located);
    let Some((top, table)) = enclosing(&dir)? else { return Ok(Found::Package(located)) };
    let relative_dir = relative(&dir, &top).unwrap_or_default();
    let started_in = match table.membership(&relative_dir) {
        Membership::Top => None,
        Membership::Member => Some(dir.clone()),
        Membership::Excluded => return Ok(Found::Package(located)),
        Membership::Outside => {
            return Err(WorkspaceError::NotAMember { package: dir, top, relative: relative_dir });
        }
    };
    let workspace = Box::new(open(&top, table)?);
    Ok(Found::Workspace { workspace, started_in })
}

/// The workspace whose top is in `top`, with its members.
fn open(top: &Path, table: WorkspaceTable) -> Result<Workspace, WorkspaceError> {
    refuse_outer(top)?;
    let path = top.join(brand::MANIFEST_FILE);
    let text = fsx::read_small_text(&path, fsx::Small::MANIFEST)?;
    let top_is_package = core::has_package(&text);
    let root_tables = if top_is_package {
        // Read in full when the top is loaded as a package; here only its own tables.
        let manifest = package::manifest_of(top, &text)?;
        RootTables::from(&manifest)
    } else {
        core::virtual_root_tables(&text)
            .map_err(|source| WorkspaceError::Virtual { path: path.clone(), source })?
    };
    let mut members = Vec::new();
    for entry in &table.members {
        let parts = pattern::parts(entry.as_str());
        let has_wildcard = parts.iter().any(|part| part.contains('*'));
        for dir in expand(top, &parts)? {
            if dir.join(brand::MANIFEST_FILE).is_file() {
                members.push(canonical(&dir));
            } else if !has_wildcard {
                let entry = entry.as_str().to_owned();
                return Err(WorkspaceError::MissingMember { top: top.to_owned(), entry, dir });
            }
        }
    }
    members.retain(|dir| {
        let at = relative(dir, top).unwrap_or_default();
        table.membership(&at) == Membership::Member
    });
    if top_is_package {
        members.push(top.to_owned());
    }
    members.sort();
    members.dedup();
    for member in members.iter().filter(|member| *member != top) {
        if table_in(member)?.is_some() {
            return Err(WorkspaceError::Nested {
                inner: member.clone(),
                outer: top.to_owned(),
                relative: relative(member, top).unwrap_or_default(),
            });
        }
    }
    Ok(Workspace { root: top.to_owned(), table, root_tables, top_is_package, members })
}

/// A workspace whose top is a member of another one above it is a mistake.
fn refuse_outer(top: &Path) -> Result<(), WorkspaceError> {
    let Some(parent) = top.parent() else { return Ok(()) };
    let Some((outer, table)) = enclosing(parent)? else { return Ok(()) };
    let at = relative(top, &outer).unwrap_or_default();
    if table.membership(&at) == Membership::Member {
        return Err(WorkspaceError::Nested { inner: top.to_owned(), outer, relative: at });
    }
    Ok(())
}

/// The directories below `top` that the names of a `members` entry match,
/// where `*` stands for any part of one name and `**` for any number of
/// directories. What fracht writes into a package is never a member.
fn expand(top: &Path, parts: &[&str]) -> Result<Vec<PathBuf>, IoError> {
    let mut found = vec![top.to_owned()];
    for (at, part) in parts.iter().enumerate() {
        let mut next = Vec::new();
        for dir in &found {
            if *part == "**" {
                next.extend(below(dir)?);
            } else if part.contains('*') {
                for name in fsx::subdirs(dir)? {
                    let skipped = at == 0 && OWN_DIRS.contains(&name.as_str());
                    if !skipped && pattern::matches(&[part], &[name.as_str()]) {
                        next.push(dir.join(name));
                    }
                }
            } else {
                next.push(dir.join(part));
            }
        }
        found = next;
    }
    Ok(found)
}

/// `dir` and every directory below it, but none that fracht writes.
fn below(dir: &Path) -> Result<Vec<PathBuf>, IoError> {
    let mut all = vec![dir.to_owned()];
    let mut pending = vec![dir.to_owned()];
    while let Some(next) = pending.pop() {
        for name in fsx::subdirs(&next)? {
            if !OWN_DIRS.contains(&name.as_str()) {
                all.push(next.join(&name));
                pending.push(next.join(name));
            }
        }
    }
    Ok(all)
}

/// The manifests below `dir`, relative to it with `/` between names, sorted.
/// A package's own directories are not searched, nor are hidden directories
/// or those that fracht writes, and links are not followed.
pub fn manifests_below(dir: &Path) -> Result<Vec<String>, IoError> {
    const SEARCH: fsx::Walk = fsx::Walk {
        hidden: fsx::Hidden::Skip,
        links: fsx::Links::Keep,
        bad_links: fsx::BadLinks::Skip,
        vanished: fsx::Vanished::Skip,
    };
    let mut found = Vec::new();
    fsx::walk(dir, SEARCH, |entry| {
        if !matches!(entry.kind, fsx::Kind::Dir) {
            return Ok::<_, IoError>(false);
        }
        let name = entry.relative.rsplit('/').next().unwrap_or_default();
        if OWN_DIRS.contains(&name) {
            return Ok(false);
        }
        if entry.path.join(brand::MANIFEST_FILE).is_file() {
            found.push(format!("{}/{}", entry.relative, brand::MANIFEST_FILE));
            return Ok(false);
        }
        Ok(true)
    })?;
    found.sort();
    Ok(found)
}

impl Workspace {
    pub fn manifest_path(&self) -> PathBuf {
        self.root.join(brand::MANIFEST_FILE)
    }

    /// The member whose directory holds `dir`, the innermost if several do.
    pub fn member_of(&self, dir: &Path) -> Option<&Path> {
        let dir = canonical(dir);
        let holding = self.members.iter().filter(|member| dir.starts_with(member));
        holding.max_by_key(|member| member.components().count()).map(PathBuf::as_path)
    }
}

/// Where a member's manifest leads wrong when it takes from the workspace.
#[derive(Debug, thiserror::Error)]
#[error("{}{}: {source}", path.display(), line.map(|line| format!(":{line}")).unwrap_or_default())]
pub struct InheritFailure {
    pub path: PathBuf,
    pub line: Option<usize>,
    /// The table and the key that take from the workspace.
    pub at: [String; 2],
    pub source: InheritError,
}

/// The text of the manifest in `dir` with what it takes from its workspace
/// written out; unchanged if it takes nothing.
pub fn inherited_text(dir: &Path, text: &str) -> Result<String, PackageError> {
    let places = core::inherited(text);
    let Some(first) = places.first() else { return Ok(text.to_owned()) };
    let path = dir.join(brand::MANIFEST_FILE);
    let failure = |source: InheritError, at: &[String; 2]| {
        let line =
            core::offset_of(text, at).map(|offset| message::position(text, offset).0 as usize);
        let at = at.clone();
        PackageError::Inherit(Box::new(InheritFailure { path: path.clone(), line, at, source }))
    };
    let enclosing = enclosing(dir).map_err(|error| match error {
        WorkspaceError::Package(error) => error,
        other => PackageError::Workspace(other.to_string()),
    })?;
    let dir = canonical(dir);
    let member = enclosing.and_then(|(top, table)| {
        let at = relative(&dir, &top)?;
        matches!(table.membership(&at), Membership::Member | Membership::Top)
            .then_some((top, table, at))
    });
    let Some((top, table, at)) = member else {
        let place = first.place.clone();
        return Err(failure(InheritError::NoWorkspace { place }, &first.path));
    };
    let depth = pattern::parts(&at).len();
    let to_top = if depth == 0 { ".".to_owned() } else { vec![".."; depth].join("/") };
    let top_manifest = top.join(brand::MANIFEST_FILE).display().to_string();
    core::inherit(text, &table, &to_top, &top_manifest).map_err(|(source, at)| failure(source, &at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    fn write(dir: &Path, path: &str, text: &str) {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn package(name: &str) -> String {
        format!("[package]\nname = \"{name}\"\nversion = {{ workspace = true }}\n")
    }

    fn workspace(name: &str) -> TestDir {
        let dir = TestDir::new(name);
        write(
            &dir,
            "Fracht.toml",
            "[workspace]\nmembers = [\"app\", \"libs/*\"]\nexclude = [\"libs/old\"]\n\
             [workspace.package]\nversion = \"1.4.0\"\n",
        );
        for member in ["app", "libs/core", "libs/util", "libs/old"] {
            let name = member.rsplit('/').next().unwrap();
            write(&dir, &format!("{member}/Fracht.toml"), &package(name));
        }
        std::fs::create_dir_all(dir.join("libs/empty")).unwrap();
        dir
    }

    fn names(workspace: &Workspace) -> Vec<String> {
        workspace.members.iter().map(|dir| relative(dir, &workspace.root).unwrap()).collect()
    }

    #[test]
    fn members_are_found_from_the_top_and_from_inside_a_member() {
        let dir = workspace("ws-found");
        let Found::Workspace { workspace, started_in } = find(&dir).unwrap() else {
            panic!("a workspace")
        };
        assert_eq!(names(&workspace), ["app", "libs/core", "libs/util"]);
        assert_eq!(started_in, None);
        assert!(!workspace.top_is_package);

        let inside = dir.join("libs/core/src");
        std::fs::create_dir_all(&inside).unwrap();
        let Found::Workspace { started_in, .. } = find(&inside).unwrap() else { panic!() };
        assert_eq!(started_in, Some(canonical(&dir.join("libs/core"))));

        let Found::Package(old) = find(&dir.join("libs/old")).unwrap() else { panic!() };
        assert_eq!(old, dir.join("libs/old"));
    }

    #[test]
    fn a_package_below_the_top_must_be_a_member_or_excluded() {
        let dir = workspace("ws-outside");
        write(&dir, "tools/gen/Fracht.toml", "[package]\nname = \"gen\"\nversion = \"1.0.0\"\n");
        let error = find(&dir.join("tools/gen")).unwrap_err().to_string();
        assert!(error.contains("is neither a member nor excluded"), "{error}");
        assert!(error.contains("add \"tools/gen\" to `members`"), "{error}");
    }

    #[test]
    fn a_member_named_outright_must_exist_and_cannot_be_a_workspace() {
        let dir = workspace("ws-nested");
        write(&dir, "Fracht.toml", "[workspace]\nmembers = [\"app\", \"lib\"]\n");
        let error = find(&dir).unwrap_err().to_string();
        assert!(error.contains("names \"lib\", but"), "{error}");

        write(&dir, "Fracht.toml", "[workspace]\nmembers = [\"app\"]\n");
        write(
            &dir,
            "app/Fracht.toml",
            "[workspace]\n[package]\nname = \"app\"\nversion = \"1.0.0\"\n",
        );
        let error = find(&dir).unwrap_err().to_string();
        assert!(error.contains("a workspace cannot hold another"), "{error}");
        let error = find(&dir.join("app")).unwrap_err().to_string();
        assert!(error.contains("a workspace cannot hold another"), "{error}");
    }

    #[test]
    fn a_member_takes_its_values_from_the_top() {
        let dir = workspace("ws-inherit");
        let core = dir.join("libs/core");
        let text = inherited_text(&core, &package("core")).unwrap();
        assert!(text.contains("version = \"1.4.0\""), "{text}");

        let old = dir.join("libs/old");
        let error = inherited_text(&old, &package("old")).unwrap_err().to_string();
        assert!(error.contains("Fracht.toml:3: `version` under [package] is taken from the workspace, but this package is in no workspace"), "{error}");
    }
}
