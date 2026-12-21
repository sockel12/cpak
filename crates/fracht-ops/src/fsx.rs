//! File operations whose errors name the path, which `std::io::Error` does not.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
#[error("cannot {action} {}: {source}", path.display())]
pub struct IoError {
    action: &'static str,
    path: PathBuf,
    source: io::Error,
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

/// Creates missing parent directories.
pub fn write(path: &Path, contents: impl AsRef<[u8]>) -> Result<(), IoError> {
    if let Some(parent) = path.parent() {
        create_dir_all(parent)?;
    }
    fs::write(path, contents).map_err(error("write", path))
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
    if let Some(parent) = path.parent() {
        create_dir_all(parent)?;
    }
    let file = File::create(path).map_err(error("create", path))?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            on_wait();
            file.lock().map_err(error("lock", path))?;
        }
        Err(TryLockError::Error(source)) => return Err(error("lock", path)(source)),
    }
    Ok(FileLock { _file: file })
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

/// All files below `dir`, relative to it with `/` separators, sorted.
/// Hidden entries are skipped. A missing directory has no files.
pub fn files_below(dir: &Path) -> Result<Vec<String>, IoError> {
    files_below_except(dir, &[])
}

/// [`files_below`] without the entries directly below `dir` that `skipped` names.
/// A symbolic link that leads nowhere is skipped, and so is one that leads
/// to a directory the walk is already inside or has already been through.
pub fn files_below_except(dir: &Path, skipped: &[&str]) -> Result<Vec<String>, IoError> {
    const SOURCES: Walk = Walk {
        hidden: Hidden::Skip,
        links: Links::Follow,
        bad_links: BadLinks::Skip,
        vanished: Vanished::Fail,
    };
    let mut files = Vec::new();
    if dir.is_dir() {
        walk(dir, SOURCES, |entry| {
            if skipped.contains(&entry.relative.as_str()) {
                return Ok(false);
            }
            if let Kind::NotDir(metadata) = &entry.kind
                && metadata.is_file()
            {
                files.push(entry.relative);
                return Ok(false);
            }
            Ok(matches!(entry.kind, Kind::Dir))
        })?;
    }
    files.sort();
    Ok(files)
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
    let mut walker = Walker { how, inside: Vec::new(), seen: BTreeSet::new() };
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
        let inside_root = self.inside.first().is_some_and(|root| target.starts_with(root));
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

        let files = files_below(&root.join("src")).unwrap();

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
