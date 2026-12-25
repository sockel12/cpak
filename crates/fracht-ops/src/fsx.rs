//! File operations whose errors name the path, which `std::io::Error` does not.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Debug, thiserror::Error)]
#[error("cannot {action} {}: {source}", path.display())]
pub struct IoError {
    action: &'static str,
    path: PathBuf,
    source: io::Error,
}

impl IoError {
    /// Why it failed, without the action and path.
    pub fn reason(&self) -> &io::Error {
        &self.source
    }
}

pub(crate) fn error(action: &'static str, path: &Path) -> impl FnOnce(io::Error) -> IoError {
    move |source| IoError { action, path: path.to_owned(), source }
}

pub fn read(path: &Path) -> Result<Vec<u8>, IoError> {
    fs::read(path).map_err(error("read", path))
}

pub fn read_to_string(path: &Path) -> Result<String, IoError> {
    fs::read_to_string(path).map_err(error("read", path))
}

/// A kind of small file that fracht reads whole, and the most it reads of one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Small {
    what: &'static str,
    limit: u64,
}

impl Small {
    pub const MANIFEST: Small = Small { what: "a manifest", limit: 1 << 20 };
    pub const LOCKFILE: Small = Small { what: "a lockfile", limit: 16 << 20 };
    pub const SETTINGS: Small = Small { what: "a settings file", limit: 1 << 20 };
    pub const PKG_CONFIG: Small = Small { what: "a .pc file", limit: 256 << 10 };
    pub const CMAKE_LISTS: Small = Small { what: "a CMakeLists.txt", limit: 4 << 20 };
    pub const PROFILE: Small = Small { what: "a Conan profile", limit: 1 << 20 };
    pub const RECORD: Small = Small { what: "a record of fracht", limit: 1 << 20 };
    /// What a tool of a `[[generate]]` step wrote of the files it read: a rule of make.
    pub const DEPFILE: Small = Small { what: "a dependency file of a tool", limit: 16 << 20 };
    pub const SCRIPT: Small = Small { what: "a script that Conan generated", limit: 4 << 20 };
    /// What fracht and the compiler leave in `build/` for the next build.
    pub const BUILD_STATE: Small = Small { what: "a file of the build's state", limit: 64 << 20 };
    pub const PATCH: Small = Small { what: "a patch", limit: 16 << 20 };

    pub fn limit(self) -> u64 {
        self.limit
    }
}

/// Reads a small file whole: only a regular file, a symbolic link to one
/// included, and only up to the limit of its kind, so that a link to a
/// device or a huge file fails at once.
pub fn read_small(path: &Path, kind: Small) -> Result<Vec<u8>, IoError> {
    use std::io::Read;
    let failed = error("read", path);
    let metadata = fs::metadata(path).map_err(error("read", path))?;
    if !metadata.is_file() {
        return Err(failed(io::Error::other(format!(
            "it is {}, not a regular file; fracht reads {} only from a regular file",
            file_kind(&metadata),
            kind.what
        ))));
    }
    let too_large = || {
        io::Error::other(format!(
            "it is larger than {}, the most fracht reads of {}; \
             check that it is the file meant, and make it smaller",
            size(kind.limit),
            kind.what
        ))
    };
    if metadata.len() > kind.limit {
        return Err(failed(too_large()));
    }
    let file = File::open(path).map_err(error("read", path))?;
    let mut bytes = Vec::new();
    file.take(kind.limit.saturating_add(1)).read_to_end(&mut bytes).map_err(error("read", path))?;
    if u64::try_from(bytes.len()).map_or(true, |read| read > kind.limit) {
        return Err(failed(too_large()));
    }
    Ok(bytes)
}

/// [`read_small`] for a text file in UTF-8.
pub fn read_small_text(path: &Path, kind: Small) -> Result<String, IoError> {
    String::from_utf8(read_small(path, kind)?).map_err(|_| {
        error("read", path)(io::Error::new(
            io::ErrorKind::InvalidData,
            "stream did not contain valid UTF-8",
        ))
    })
}

fn file_kind(metadata: &fs::Metadata) -> &'static str {
    let kind = metadata.file_type();
    if kind.is_dir() {
        return "a directory";
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        if kind.is_char_device() {
            return "a character device";
        }
        if kind.is_block_device() {
            return "a block device";
        }
        if kind.is_fifo() {
            return "a named pipe";
        }
        if kind.is_socket() {
            return "a socket";
        }
    }
    "something else"
}

/// A size in the largest binary unit that divides it.
pub(crate) fn size(bytes: u64) -> String {
    match bytes {
        0 => "0 bytes".to_owned(),
        _ if bytes.is_multiple_of(1 << 20) => format!("{} MiB", bytes >> 20),
        _ if bytes.is_multiple_of(1 << 10) => format!("{} KiB", bytes >> 10),
        _ => format!("{bytes} bytes"),
    }
}

/// Creates missing parent directories.
pub fn write(path: &Path, contents: impl AsRef<[u8]>) -> Result<(), IoError> {
    if let Some(parent) = path.parent() {
        create_dir_all(parent)?;
    }
    fs::write(path, contents).map_err(error("write", path))
}

/// Writes a new file at `path`, and returns false without writing if the
/// name exists as anything, a symbolic link that leads nowhere included.
/// Creates missing parent directories.
pub fn write_new(path: &Path, contents: impl AsRef<[u8]>) -> Result<bool, IoError> {
    if let Some(parent) = path.parent() {
        create_dir_all(parent)?;
    }
    let mut file = match File::create_new(path) {
        Ok(file) => file,
        Err(source) if source.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
        Err(source) => return Err(error("write", path)(source)),
    };
    file.write_all(contents.as_ref()).map_err(error("write", path))?;
    Ok(true)
}

/// Replaces the file at `path` as a whole, so that an interruption or a full
/// disk leaves the file as it was: the contents go to a new file next to it,
/// which then takes its place. Keeps the permissions of the file it
/// replaces and refuses one that may not be written. A symbolic link at
/// `path` stays, and the file it leads to is replaced. Creates missing
/// parent directories.
pub fn replace(path: &Path, contents: impl AsRef<[u8]>) -> Result<(), IoError> {
    let failed = error("write", path);
    let is_link = fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_symlink());
    let target = match is_link.then(|| fs::canonicalize(path)) {
        Some(Ok(target)) => target,
        _ => path.to_owned(),
    };
    if let Some(parent) = target.parent() {
        create_dir_all(parent)?;
    }
    let permissions = match fs::metadata(&target) {
        Ok(metadata) if metadata.permissions().readonly() => {
            return Err(failed(io::Error::from(io::ErrorKind::PermissionDenied)));
        }
        Ok(metadata) => Some(metadata.permissions()),
        Err(source) if source.kind() == io::ErrorKind::NotFound => None,
        Err(source) => return Err(error("inspect", path)(source)),
    };
    let (temporary, mut file) = create_temporary(&target).map_err(error("write", path))?;
    let written = file
        .write_all(contents.as_ref())
        .and_then(|()| permissions.map_or(Ok(()), |permissions| file.set_permissions(permissions)))
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&temporary, &target));
    if let Err(source) = written {
        let _ = fs::remove_file(&temporary);
        return Err(failed(source));
    }
    Ok(())
}

static TEMPORARIES: AtomicUsize = AtomicUsize::new(0);

/// A new file next to `target`, created exclusively so that nothing found
/// under its name, a symbolic link included, is written through.
fn create_temporary(target: &Path) -> io::Result<(PathBuf, File)> {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let mut attempts = 0;
    loop {
        let number = TEMPORARIES.fetch_add(1, Ordering::Relaxed);
        let temporary =
            target.with_file_name(format!(".{name}.{}-{number}.tmp", std::process::id()));
        match File::create_new(&temporary) {
            Ok(file) => return Ok((temporary, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && attempts < 100 => {
                attempts += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

pub fn create_dir_all(path: &Path) -> Result<(), IoError> {
    fs::create_dir_all(path).map_err(error("create", path))
}

/// Succeeds if the directory is already gone.
pub fn remove_dir_all(path: &Path) -> Result<(), IoError> {
    match fs::remove_dir_all(path) {
        Err(source) if source.kind() != io::ErrorKind::NotFound => {
            Err(error("remove", path)(source))
        }
        _ => Ok(()),
    }
}

/// Succeeds if the file is already gone. A symlink is removed, not what it points to.
pub fn remove_file(path: &Path) -> Result<(), IoError> {
    match fs::remove_file(path) {
        Err(source) if source.kind() != io::ErrorKind::NotFound => {
            Err(error("remove", path)(source))
        }
        _ => Ok(()),
    }
}

/// Held while one process uses something that other fracht processes share;
/// released when dropped.
#[derive(Debug)]
pub struct FileLock {
    _file: File,
}

/// Waits until no other process holds the lock of `path`, a file that is
/// created with its parent directories if needed and left in place.
/// `on_wait` runs before waiting, if there is anything to wait for.
pub fn lock(path: &Path, on_wait: impl FnOnce()) -> Result<FileLock, IoError> {
    let mut on_wait = Some(on_wait);
    loop {
        if let Some(parent) = path.parent() {
            create_dir_all(parent)?;
        }
        let file = File::create(path).map_err(error("create", path))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                if let Some(on_wait) = on_wait.take() {
                    on_wait();
                }
                file.lock().map_err(error("lock", path))?;
            }
            Err(TryLockError::Error(source)) => return Err(error("lock", path)(source)),
        }
        // The holder may have removed the file, as `fracht clean` does, and
        // the next taker would lock a new one at the same path.
        if still_named(path, &file) {
            return Ok(FileLock { _file: file });
        }
    }
}

#[cfg(unix)]
fn still_named(path: &Path, file: &File) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(path), file.metadata()) {
        (Ok(named), Ok(open)) => named.dev() == open.dev() && named.ino() == open.ino(),
        _ => false,
    }
}

/// Elsewhere a file that is open cannot be removed.
#[cfg(not(unix))]
fn still_named(_: &Path, _: &File) -> bool {
    true
}

/// Copies a directory with everything in it, hidden files included. A
/// symbolic link is copied as what it leads to.
pub fn copy_dir(from: &Path, to: &Path) -> Result<(), IoError> {
    const COPY: Walk = Walk {
        hidden: Hidden::Include,
        links: Links::Follow,
        bad_links: BadLinks::Report,
        vanished: Vanished::Fail,
    };
    create_dir_all(to)?;
    walk(from, COPY, |entry| {
        let target = to.join(&entry.relative_path);
        match entry.kind {
            Kind::Dir => create_dir_all(&target).map(|()| true),
            Kind::NotDir(_) => {
                fs::copy(&entry.path, &target).map_err(error("copy", &entry.path))?;
                Ok(false)
            }
            Kind::BadLink(BadLink::Dangling(source)) => Err(error("copy", &entry.path)(source)),
            Kind::BadLink(BadLink::Repeated) => Err(error("copy", &entry.path)(reached_already())),
            Kind::BadLink(_) => Err(error("copy", &entry.path)(too_many_links())),
        }
    })
}

/// The names of the directories directly in `dir`, hidden ones left out,
/// sorted. A missing directory has none.
pub fn subdirs(dir: &Path) -> Result<Vec<String>, IoError> {
    let listing = match fs::read_dir(dir) {
        Ok(listing) => listing,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => return Err(error("read", dir)(source)),
    };
    let mut names = Vec::new();
    for entry in listing {
        let entry = entry.map_err(error("read", dir))?;
        let Ok(name) = entry.file_name().into_string() else { continue };
        if !name.starts_with('.') && entry.path().is_dir() {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

/// All files below `dir`, relative to it with `/` separators, sorted.
/// Hidden entries are skipped. A missing directory has no files.
pub fn files_below(dir: &Path) -> Result<Vec<String>, IoError> {
    files_below_except(dir, &[])
}

/// `files`, which [`files_below`] listed for `dir`, without the symbolic
/// links that only give another listed file a second name, such as
/// `libpng.a` next to `libpng16.a`.
pub fn without_aliases(dir: &Path, files: Vec<String>) -> Vec<String> {
    let Ok(root) = fs::canonicalize(dir) else { return files };
    let is_alias = |file: &String| {
        let path = dir.join(file);
        let is_link = fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_symlink());
        let target = fs::canonicalize(&path).ok();
        let target = target.as_deref().and_then(|target| target.strip_prefix(&root).ok());
        is_link
            && target.is_some_and(|target| {
                let target = target.to_string_lossy().replace('\\', "/");
                target != *file && files.contains(&target)
            })
    };
    let aliases: Vec<bool> = files.iter().map(is_alias).collect();
    files.into_iter().zip(aliases).filter_map(|(file, alias)| (!alias).then_some(file)).collect()
}

/// [`files_below`] without the entries directly below `dir` that `skipped` names.
/// A symbolic link that leads nowhere is skipped, and so is one that leads
/// to a directory the walk is already inside or has already been through,
/// and one that leads out of `dir`.
pub fn files_below_except(dir: &Path, skipped: &[&str]) -> Result<Vec<String>, IoError> {
    files_within(dir, dir, skipped)
}

/// [`files_below_except`], with links followed that stay inside `boundary`,
/// a directory that holds `dir`, such as the package's root.
pub fn files_within(dir: &Path, boundary: &Path, skipped: &[&str]) -> Result<Vec<String>, IoError> {
    Ok(listing_within(dir, boundary, skipped)?.files)
}

/// The files of a walk through sources, and the links it did not follow
/// because they lead out of the boundary.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Listing {
    /// Relative to the walked directory, sorted.
    pub files: Vec<String>,
    /// Relative to the walked directory, sorted.
    pub leading_out: Vec<String>,
}

/// [`files_within`], with the links that lead out of `boundary`.
pub fn listing_within(dir: &Path, boundary: &Path, skipped: &[&str]) -> Result<Listing, IoError> {
    const SOURCES: Walk = Walk {
        hidden: Hidden::Skip,
        links: Links::FollowInside,
        bad_links: BadLinks::Report,
        vanished: Vanished::Fail,
    };
    let mut listing = Listing::default();
    if dir.is_dir() {
        let boundary = fs::canonicalize(boundary).map_err(error("inspect", boundary))?;
        let mut walker = Walker {
            how: SOURCES,
            inside: Vec::new(),
            seen: BTreeSet::new(),
            boundary: Some(boundary),
        };
        walker.dir(dir, None, &mut |entry: Entry| {
            if skipped.contains(&entry.relative.as_str()) {
                return Ok::<_, IoError>(false);
            }
            match &entry.kind {
                Kind::NotDir(metadata) if metadata.is_file() => listing.files.push(entry.relative),
                Kind::BadLink(BadLink::LeadsOutside) => listing.leading_out.push(entry.relative),
                Kind::Dir => return Ok(true),
                Kind::NotDir(_) | Kind::BadLink(_) => {}
            }
            Ok(false)
        })?;
    }
    listing.files.sort();
    listing.leading_out.sort();
    Ok(listing)
}

/// What a walk through a directory does with what it meets.
#[derive(Clone, Copy, Debug)]
pub struct Walk {
    pub hidden: Hidden,
    pub links: Links,
    /// A symbolic link that `links` says to follow but that cannot be followed.
    pub bad_links: BadLinks,
    /// An entry that is removed between listing its directory and looking at it.
    pub vanished: Vanished,
}

/// Entries whose name starts with a dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hidden {
    Include,
    Skip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Links {
    /// A link is an entry of its own, never what it leads to.
    Keep,
    /// A link counts as what it leads to.
    Follow,
    /// As `Follow`, but a link that leads out of the walked directory cannot
    /// be followed.
    FollowInside,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadLinks {
    Skip,
    /// The link is handed over as a [`Kind::BadLink`].
    Report,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vanished {
    /// Another process may be removing what is walked.
    Skip,
    Fail,
}

/// An entry below the walked directory.
#[derive(Debug)]
pub struct Entry {
    /// The path below the walked directory, with `/` separators.
    pub relative: String,
    /// The same, exact also where a name is not valid UTF-8.
    pub relative_path: PathBuf,
    /// The entry itself; below a followed link to a directory, through the link.
    pub path: PathBuf,
    pub is_link: bool,
    /// Where a followed link leads, resolved.
    pub target: Option<PathBuf>,
    pub kind: Kind,
}

#[derive(Debug)]
pub enum Kind {
    Dir,
    /// A file or anything else that is not a directory, including a link
    /// that is kept.
    NotDir(fs::Metadata),
    BadLink(BadLink),
}

/// Why a link cannot be followed.
#[derive(Debug)]
pub enum BadLink {
    /// It leads nowhere, or into a chain of links that never ends.
    Dangling(io::Error),
    LeadsOutside,
    /// It leads to a directory the walk is inside, which would never end.
    LeadsBack,
    /// It leads to a directory that another link already led to. Following
    /// it again would let links multiply a tree without bound.
    Repeated,
}

/// Hands every entry below `dir` to `visit`, by name within a directory,
/// and goes into a directory if `visit` returns true for it.
pub fn walk<E: From<IoError>>(
    dir: &Path,
    how: Walk,
    mut visit: impl FnMut(Entry) -> Result<bool, E>,
) -> Result<(), E> {
    let mut walker = Walker { how, inside: Vec::new(), seen: BTreeSet::new(), boundary: None };
    walker.dir(dir, None, &mut visit)
}

struct Walker {
    how: Walk,
    /// The canonical paths of the directories being walked, outermost first,
    /// while links are followed.
    inside: Vec<PathBuf>,
    /// The canonical paths of the directories entered through a link. A real
    /// directory is walked whether or not a link led to it, so that what is
    /// walked does not depend on how the names of links sort.
    seen: BTreeSet<PathBuf>,
    /// What `Links::FollowInside` stays inside, canonical, if not the walked directory.
    boundary: Option<PathBuf>,
}

/// What [`Walker::inspect`] found out about an entry.
struct Inspected {
    kind: Kind,
    target: Option<PathBuf>,
    /// For a directory, while links are followed.
    canonical: Option<PathBuf>,
}

impl Walker {
    fn dir<E: From<IoError>>(
        &mut self,
        dir: &Path,
        below: Option<(&str, &Path)>,
        visit: &mut impl FnMut(Entry) -> Result<bool, E>,
    ) -> Result<(), E> {
        let listing = match fs::read_dir(dir) {
            Ok(listing) => listing,
            Err(source) if self.vanished(&source) => return Ok(()),
            Err(source) => return Err(error("list", dir)(source).into()),
        };
        let mut entries = Vec::new();
        for entry in listing {
            entries.push(entry.map_err(error("list", dir))?);
        }
        entries.sort_by_key(fs::DirEntry::file_name);
        if below.is_none() && self.how.links != Links::Keep {
            self.inside.push(fs::canonicalize(dir).map_err(error("inspect", dir))?);
        }
        for entry in entries {
            let name = entry.file_name();
            let name_text = name.to_string_lossy();
            if self.how.hidden == Hidden::Skip && name_text.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let is_link = entry.file_type().is_ok_and(|kind| kind.is_symlink());
            let Some(Inspected { kind, target, canonical }) =
                self.inspect(&path, &name, is_link)?
            else {
                continue;
            };
            if matches!(kind, Kind::BadLink(_)) && self.how.bad_links == BadLinks::Skip {
                continue;
            }
            let (relative, relative_path) = match below {
                Some((prefix, parent)) => (format!("{prefix}/{name_text}"), parent.join(&name)),
                None => (name_text.into_owned(), PathBuf::from(&name)),
            };
            let into = matches!(kind, Kind::Dir).then(|| path.clone());
            let entry = Entry {
                relative: relative.clone(),
                relative_path: relative_path.clone(),
                path,
                is_link,
                target,
                kind,
            };
            if visit(entry)?
                && let Some(into) = into
            {
                let following = canonical.is_some();
                if is_link {
                    self.seen.extend(canonical.clone());
                }
                self.inside.extend(canonical);
                self.dir(&into, Some((&relative, &relative_path)), visit)?;
                if following {
                    self.inside.pop();
                }
            }
        }
        Ok(())
    }

    /// `None` for an entry that vanished, if the walk allows it.
    fn inspect(
        &self,
        path: &Path,
        name: &OsStr,
        is_link: bool,
    ) -> Result<Option<Inspected>, IoError> {
        let found = |kind, target, canonical| Ok(Some(Inspected { kind, target, canonical }));
        if self.how.links == Links::Keep || !is_link {
            let metadata = if self.how.links == Links::Keep {
                fs::symlink_metadata(path)
            } else {
                fs::metadata(path)
            };
            return match metadata {
                Ok(metadata) if metadata.is_dir() => {
                    let canonical = self.inside.last().map(|parent| parent.join(name));
                    found(Kind::Dir, None, canonical)
                }
                Ok(metadata) => found(Kind::NotDir(metadata), None, None),
                Err(source) if self.vanished(&source) => Ok(None),
                Err(source) => Err(error("inspect", path)(source)),
            };
        }
        let target = match fs::canonicalize(path) {
            Ok(target) => target,
            Err(source)
                if source.kind() == io::ErrorKind::NotFound
                    || source.raw_os_error() == Some(ELOOP) =>
            {
                return found(Kind::BadLink(BadLink::Dangling(source)), None, None);
            }
            Err(source) => return Err(error("inspect", path)(source)),
        };
        let root = self.boundary.as_ref().or(self.inside.first());
        let inside_root = root.is_some_and(|root| target.starts_with(root));
        if self.how.links == Links::FollowInside && !inside_root {
            return found(Kind::BadLink(BadLink::LeadsOutside), Some(target), None);
        }
        let metadata = fs::metadata(&target).map_err(error("inspect", &target))?;
        if !metadata.is_dir() {
            found(Kind::NotDir(metadata), Some(target), None)
        } else if self.inside.contains(&target) {
            found(Kind::BadLink(BadLink::LeadsBack), Some(target), None)
        } else if self.seen.contains(&target) {
            found(Kind::BadLink(BadLink::Repeated), Some(target), None)
        } else {
            found(Kind::Dir, Some(target.clone()), Some(target))
        }
    }

    fn vanished(&self, error: &io::Error) -> bool {
        self.how.vanished == Vanished::Skip && error.kind() == io::ErrorKind::NotFound
    }
}

/// What the system says when a path leads through links without end.
pub(crate) fn too_many_links() -> io::Error {
    io::Error::from_raw_os_error(ELOOP)
}

pub(crate) fn reached_already() -> io::Error {
    io::Error::other("another link already led to the directory it leads to")
}

/// "Too many levels of symbolic links", which `io::ErrorKind` names only on nightly.
#[cfg(target_os = "linux")]
const ELOOP: i32 = 40;
#[cfg(not(target_os = "linux"))]
const ELOOP: i32 = 62;

/// Whether anyone may run the file. Always false where files have no such bit.
pub fn is_executable(path: &Path) -> Result<bool, IoError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata = fs::metadata(path).map_err(error("inspect", path))?;
        Ok(metadata.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;
    use crate::testdir::TestDir;

    #[test]
    fn walk_skips_links_to_nothing_and_does_not_go_round_in_circles() {
        let root = TestDir::new("fsx");
        write(&root.join("src/a.cpp"), "").unwrap();
        write(&root.join("build/dev/obj.o"), "").unwrap();
        symlink("build/compile_commands.json", root.join("compile_commands.json")).unwrap();
        symlink("itself", root.join("src/itself")).unwrap();
        symlink("../src", root.join("src/loop")).unwrap();
        symlink("a.cpp", root.join("src/b.cpp")).unwrap();

        assert_eq!(files_below(&root).unwrap(), ["build/dev/obj.o", "src/a.cpp", "src/b.cpp"]);
        assert_eq!(files_below_except(&root, &["build"]).unwrap(), ["src/a.cpp", "src/b.cpp"]);
        assert_eq!(files_below_except(&root.join("src"), &["build"]).unwrap(), ["a.cpp", "b.cpp"]);
    }

    #[test]
    fn a_small_file_is_read_only_if_it_is_a_regular_file_within_its_limit() {
        let root = TestDir::new("fsx-small");
        let path = root.join("Fracht.toml");
        write(&path, "[package]\n").unwrap();
        assert_eq!(read_small_text(&path, Small::MANIFEST).unwrap(), "[package]\n");
        let limit = usize::try_from(Small::MANIFEST.limit()).unwrap();
        write(&path, vec![b'#'; limit]).unwrap();
        assert_eq!(read_small(&path, Small::MANIFEST).unwrap().len(), limit);

        write(&path, vec![b'#'; limit + 1]).unwrap();
        assert_eq!(
            read_small(&path, Small::MANIFEST).unwrap_err().to_string(),
            format!(
                "cannot read {}: it is larger than 1 MiB, the most fracht reads of a manifest; \
                 check that it is the file meant, and make it smaller",
                path.display()
            )
        );
        let link = root.join("zero.toml");
        symlink("/dev/zero", &link).unwrap();
        assert_eq!(
            read_small(&link, Small::MANIFEST).unwrap_err().to_string(),
            format!(
                "cannot read {}: it is a character device, not a regular file; \
                 fracht reads a manifest only from a regular file",
                link.display()
            )
        );
        let error = read_small(&root, Small::LOCKFILE).unwrap_err().to_string();
        assert!(error.ends_with("it is a directory, not a regular file; fracht reads a lockfile only from a regular file"), "{error}");
        write(&path, [0xff, 0xfe]).unwrap();
        assert!(read_small_text(&path, Small::MANIFEST).is_err());
        assert_eq!(size(256 << 10), "256 KiB");
        assert_eq!(size(16 << 20), "16 MiB");
        assert_eq!(size(1000), "1000 bytes");
    }

    #[test]
    fn files_are_listed_through_links_only_inside_the_boundary() {
        let root = TestDir::new("fsx-within");
        let package = root.join("package");
        write(&package.join("src/a.cpp"), "").unwrap();
        write(&package.join("shared/b.cpp"), "").unwrap();
        write(&root.join("outside/secret.cpp"), "").unwrap();
        symlink("../shared", package.join("src/shared")).unwrap();
        symlink("../../outside", package.join("src/out")).unwrap();
        symlink("../../outside/secret.cpp", package.join("src/secret.cpp")).unwrap();

        symlink("nothing", package.join("src/gone")).unwrap();
        symlink(".", package.join("src/again")).unwrap();

        let within = listing_within(&package.join("src"), &package, &[]).unwrap();
        assert_eq!(within.files, ["a.cpp", "shared/b.cpp"]);
        assert_eq!(within.leading_out, ["out", "secret.cpp"]);
        assert_eq!(files_below(&package.join("src")).unwrap(), ["a.cpp"]);
        assert_eq!(
            files_below(&package).unwrap(),
            ["shared/b.cpp", "src/a.cpp", "src/shared/b.cpp"]
        );
    }

    #[test]
    fn a_walk_does_with_hidden_entries_and_links_what_it_is_told() {
        let root = TestDir::new("fsx-walk");
        let tree = root.join("tree");
        write(&tree.join(".hidden/h.cpp"), "").unwrap();
        write(&tree.join("src/a.cpp"), "").unwrap();
        write(&root.join("outside/o.cpp"), "").unwrap();
        symlink("a.cpp", tree.join("src/file")).unwrap();
        symlink("../src", tree.join("src/up")).unwrap();
        symlink("src", tree.join("inner")).unwrap();
        symlink("../outside", tree.join("out")).unwrap();
        symlink("nothing", tree.join("gone")).unwrap();
        symlink("src", tree.join("twice")).unwrap();

        let seen = |hidden, links| {
            let how = Walk { hidden, links, bad_links: BadLinks::Report, vanished: Vanished::Fail };
            let mut seen = Vec::new();
            walk(&tree, how, |entry| {
                let what = match &entry.kind {
                    Kind::Dir => "dir",
                    Kind::NotDir(metadata) if metadata.is_symlink() => "link",
                    Kind::NotDir(_) => "file",
                    Kind::BadLink(BadLink::Dangling(_)) => "dangling",
                    Kind::BadLink(BadLink::LeadsOutside) => "outside",
                    Kind::BadLink(BadLink::LeadsBack) => "back",
                    Kind::BadLink(BadLink::Repeated) => "again",
                };
                seen.push(format!("{} {what}", entry.relative));
                Ok::<_, IoError>(true)
            })
            .unwrap();
            seen
        };

        let kept = seen(Hidden::Include, Links::Keep);
        assert_eq!(
            kept,
            [
                ".hidden dir",
                ".hidden/h.cpp file",
                "gone link",
                "inner link",
                "out link",
                "src dir",
                "src/a.cpp file",
                "src/file link",
                "src/up link",
                "twice link"
            ]
        );
        let followed = seen(Hidden::Skip, Links::Follow);
        assert_eq!(
            followed,
            [
                "gone dangling",
                "inner dir",
                "inner/a.cpp file",
                "inner/file file",
                "inner/up back",
                "out dir",
                "out/o.cpp file",
                "src dir",
                "src/a.cpp file",
                "src/file file",
                "src/up back",
                "twice again"
            ]
        );
        let inside = seen(Hidden::Skip, Links::FollowInside);
        assert!(inside.contains(&"out outside".to_owned()), "{inside:?}");
        assert!(inside.contains(&"inner/a.cpp file".to_owned()), "{inside:?}");

        let quietly = Walk {
            hidden: Hidden::Include,
            links: Links::Follow,
            bad_links: BadLinks::Skip,
            vanished: Vanished::Skip,
        };
        let mut names = Vec::new();
        walk(&tree.join("src"), quietly, |entry| {
            names.push(entry.relative);
            Ok::<_, IoError>(false)
        })
        .unwrap();
        assert_eq!(names, ["a.cpp", "file"]);
        walk(&root.join("missing"), quietly, |_| Ok::<_, IoError>(true)).unwrap();
        let strict = Walk { vanished: Vanished::Fail, ..quietly };
        assert!(walk(&root.join("missing"), strict, |_| Ok::<_, IoError>(true)).is_err());
    }

    #[test]
    fn links_that_multiply_a_tree_are_followed_once_per_directory() {
        let root = TestDir::new("fsx-bomb");
        write(&root.join("n6/f.cpp"), "").unwrap();
        for level in 0..6 {
            let dir = if level == 0 { root.join("src") } else { root.join(format!("n{level}")) };
            create_dir_all(&dir).unwrap();
            for link in 0..10 {
                symlink(format!("../n{}", level + 1), dir.join(format!("l{link}"))).unwrap();
            }
        }

        let files = files_within(&root.join("src"), &root, &[]).unwrap();

        assert_eq!(files, ["l0/l0/l0/l0/l0/l0/f.cpp"]);
        let error = copy_dir(&root.join("src"), &root.join("copy")).unwrap_err().to_string();
        let second = root.join("src/l0/l0/l0/l0/l0/l1");
        assert_eq!(
            error,
            format!(
                "cannot copy {}: another link already led to the directory it leads to",
                second.display()
            )
        );
    }

    #[test]
    fn a_real_directory_and_one_link_to_it_are_both_walked_whatever_the_order() {
        let root = TestDir::new("fsx-order");
        let make = |links: &[&str]| {
            let from = root.join(links.join("-"));
            write(&from.join("src/a.cpp"), "").unwrap();
            for link in links {
                symlink("src", from.join(link)).unwrap();
            }
            from
        };

        for link in ["aaa", "zzz"] {
            let from = make(&[link]);
            let to = root.join(format!("copy-{link}"));
            copy_dir(&from, &to).unwrap();
            assert!(to.join("src/a.cpp").is_file() && to.join(link).join("a.cpp").is_file());
            let mut expected = [format!("{link}/a.cpp"), "src/a.cpp".to_owned()];
            expected.sort();
            assert_eq!(files_below(&from).unwrap(), expected);
        }

        let from = make(&["aaa", "zzz"]);
        let error = copy_dir(&from, &root.join("copy-both")).unwrap_err().to_string();
        assert_eq!(
            error,
            format!(
                "cannot copy {}: another link already led to the directory it leads to",
                from.join("zzz").display()
            )
        );
        assert_eq!(files_below(&from).unwrap(), ["aaa/a.cpp", "src/a.cpp"]);
    }

    #[test]
    fn a_copy_stops_at_a_link_back_into_the_directory_it_copies() {
        let root = TestDir::new("fsx-copy-cycle");
        let from = root.join("from");
        write(&from.join("src/a.cpp"), "").unwrap();
        symlink("..", from.join("src/up")).unwrap();

        let error = copy_dir(&from, &root.join("to")).unwrap_err().to_string();

        let link = from.join("src/up");
        assert!(error.starts_with(&format!("cannot copy {}: ", link.display())), "{error}");
        assert!(!root.join("to/src/up/src").exists());
    }

    #[test]
    fn replace_puts_a_whole_new_file_in_place_and_keeps_permissions_and_links() {
        use std::os::unix::fs::PermissionsExt;
        let root = TestDir::new("fsx-replace");
        let path = root.join("below/Fracht.toml");
        replace(&path, "new\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new\n");

        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        let other_name = root.join("hard-link");
        fs::hard_link(&path, &other_name).unwrap();
        replace(&path, "newer\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "newer\n");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o640);
        assert_eq!(fs::read_to_string(&other_name).unwrap(), "new\n", "a new file, not rewritten");

        let link = root.join("link.toml");
        symlink("below/Fracht.toml", &link).unwrap();
        replace(&link, "through the link\n").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&path).unwrap(), "through the link\n");
        assert_eq!(crate::testdir::names(&root.join("below")), ["Fracht.toml"]);
    }

    #[test]
    fn replace_writes_through_no_link_in_its_way_and_leaves_the_file_when_it_fails() {
        use std::os::unix::fs::PermissionsExt;
        let root = TestDir::new("fsx-replace-fails");
        let path = root.join("Fracht.lock");
        write(&path, "old\n").unwrap();
        let victim = root.join("victim");
        write(&victim, "mine\n").unwrap();
        let next = TEMPORARIES.load(Ordering::Relaxed);
        for number in next..next + 20 {
            let name = format!(".Fracht.lock.{}-{number}.tmp", std::process::id());
            symlink(&victim, root.join(name)).unwrap();
        }
        replace(&path, "new\n").unwrap();
        assert_eq!(fs::read_to_string(&victim).unwrap(), "mine\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), "new\n");

        let read_only = root.join("read-only");
        write(&read_only, "old\n").unwrap();
        fs::set_permissions(&read_only, fs::Permissions::from_mode(0o444)).unwrap();
        let error = replace(&read_only, "new\n").unwrap_err().to_string();
        assert!(error.starts_with(&format!("cannot write {}: ", read_only.display())), "{error}");
        assert_eq!(fs::read_to_string(&read_only).unwrap(), "old\n");

        let directory = root.join("dir");
        write(&directory.join("inside"), "").unwrap();
        assert!(replace(&directory, "new\n").is_err());
        let temporaries = crate::testdir::names(&root).into_iter().filter(|n| n.ends_with(".tmp"));
        assert_eq!(temporaries.count(), 20, "only the links put in the way");
    }

    #[test]
    fn a_lock_whose_file_was_removed_while_waiting_is_taken_on_the_new_file() {
        let root = TestDir::new("fsx-lock-removed");
        let path = root.join("build/.lock");
        let held = lock(&path, || {}).unwrap();
        let (waiting, waited) = std::sync::mpsc::channel();
        let taker = {
            let path = path.clone();
            std::thread::spawn(move || lock(&path, || waiting.send(()).unwrap()))
        };
        waited.recv().unwrap();
        fs::remove_dir_all(root.join("build")).unwrap();
        drop(held);
        let taken = taker.join().unwrap().unwrap();

        let third = File::open(&path).unwrap();
        assert!(matches!(third.try_lock(), Err(TryLockError::WouldBlock)));
        drop(taken);
        third.try_lock().unwrap();
    }

    #[test]
    fn a_held_lock_makes_the_next_taker_wait_and_say_so() {
        let root = TestDir::new("fsx-lock");
        let path = root.join("below/the.lock");
        let held = lock(&path, || panic!("nobody holds the lock yet")).unwrap();
        let (waiting, waited) = std::sync::mpsc::channel();
        let taker = {
            let path = path.clone();
            std::thread::spawn(move || lock(&path, || waiting.send(()).unwrap()).map(drop))
        };
        waited.recv().unwrap();
        drop(held);
        taker.join().unwrap().unwrap();
    }
}
