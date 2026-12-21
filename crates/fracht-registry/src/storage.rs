//! The registry's files: `index/` laid out as clients expect it and
//! `archives/{name}/{version}/{name}-{version}.fracht`.

use std::collections::hash_map::RandomState;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use fracht_core::index::{
    ChangeState, IndexChange, IndexEntry, IndexError, IndexFile, index_path, is_same_name,
    is_same_release,
};
use fracht_core::name::PackageName;
use fracht_core::version::Version;

use crate::route::archive_file_name;

const CONFIG_FILE: &str = "config.json";
/// Locked while a server uses the data directory; holds that server's process id.
const LOCK_FILE: &str = "fracht-registry.lock";

pub struct Storage {
    index_dir: PathBuf,
    archive_dir: PathBuf,
    /// Held for every change, so that reading an index file, deciding and
    /// replacing it is one step.
    write_lock: Mutex<()>,
    _data_dir_lock: File,
}

#[derive(Debug)]
pub struct StoredFile {
    pub file: File,
    pub len: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Published {
    Added,
    VersionExists,
    /// A package whose name differs only by `-` and `_` is already here.
    NameTaken(PackageName),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Yanked {
    Updated,
    NoSuchVersion,
}

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("cannot {action} `{}`: {source}", path.display())]
    Io { action: &'static str, path: PathBuf, source: io::Error },
    #[error("the index file `{}` is damaged: {source}", path.display())]
    DamagedIndex { path: PathBuf, source: IndexError },
    #[error(
        "other users can write to `{0}` (mode {mode:o}), so they could change what the registry \
         serves; take that away with `chmod go-w {0}`",
        path.display()
    )]
    WritableByOthers { path: PathBuf, mode: u32 },
    #[error(
        "the data directory `{}` is in use by another registry server{}; stop it, or give this \
         one a directory of its own",
        dir.display(),
        holder.map(|pid| format!(" (process {pid})")).unwrap_or_default()
    )]
    InUse { dir: PathBuf, holder: Option<u32> },
}

impl Storage {
    /// Refuses a data directory that other users can write to, and removes
    /// what interrupted writes left behind.
    pub fn open(data_dir: &Path) -> Result<Self, StorageError> {
        create_dir(data_dir)?;
        let metadata = fs::metadata(data_dir).map_err(io_error("inspect", data_dir))?;
        check_not_writable_by_others(data_dir, &metadata)?;
        let storage = Self {
            index_dir: data_dir.join("index"),
            archive_dir: data_dir.join("archives"),
            write_lock: Mutex::new(()),
            _data_dir_lock: lock(data_dir)?,
        };
        create_dir(&storage.index_dir)?;
        create_dir(&storage.archive_dir)?;
        tidy(&storage.index_dir)?;
        tidy(&storage.archive_dir)?;
        Ok(storage)
    }

    pub fn write_config(&self, config_json: &[u8]) -> Result<(), StorageError> {
        let _writing = self.lock();
        write_atomically(&self.index_dir, CONFIG_FILE, config_json)
    }

    pub fn index(&self, name: &PackageName) -> Result<Option<StoredFile>, StorageError> {
        open(&self.index_dir.join(index_path(name)))
    }

    pub fn archive(
        &self,
        name: &PackageName,
        version: &Version,
    ) -> Result<Option<StoredFile>, StorageError> {
        open(&self.version_dir(name, version).join(archive_file_name(name, version)))
    }

    /// Stores the archive and adds its line to the package's index file.
    pub fn publish(&self, entry: &IndexEntry, archive: &[u8]) -> Result<Published, StorageError> {
        let _writing = self.lock();

        let index_file = self.index_dir.join(index_path(&entry.name));
        let index = read_text(&index_file)?.unwrap_or_default();
        if index.trim().is_empty()
            && let Some(existing) = self.spelled_otherwise(&entry.name)?
        {
            return Ok(Published::NameTaken(existing));
        }
        let mut file = parse(&index_file, &index)?;
        // Complete would take the same archive again for a claim to finish; here it is refused too.
        if file.entries().iter().any(|existing| is_same_release(&existing.vers, &entry.vers))
            || IndexChange::Complete(entry).apply_to_file(&mut file) != ChangeState::Holds
        {
            return Ok(Published::VersionExists);
        }

        // The archive goes first: a crash in between leaves an archive nobody
        // refers to, which the next attempt replaces, not a line without an archive.
        write_atomically(
            &self.version_dir(&entry.name, &entry.vers),
            &archive_file_name(&entry.name, &entry.vers),
            archive,
        )?;

        write_index(&index_file, &file.to_text())?;
        Ok(Published::Added)
    }

    pub fn set_yanked(
        &self,
        name: &PackageName,
        version: &Version,
        yanked: bool,
    ) -> Result<Yanked, StorageError> {
        let _writing = self.lock();

        let index_file = self.index_dir.join(index_path(name));
        let Some(index) = read_text(&index_file)? else {
            return Ok(Yanked::NoSuchVersion);
        };
        let mut file = parse(&index_file, &index)?;
        let yank = IndexChange::Yank { version, yanked };
        if yank.apply_to_file(&mut file) != ChangeState::Holds {
            return Ok(Yanked::NoSuchVersion);
        }
        let updated = file.to_text();
        if updated != index {
            write_index(&index_file, &updated)?;
        }
        Ok(Yanked::Updated)
    }

    /// A package already here whose name differs from `name` only by `-` and `_`.
    fn spelled_otherwise(&self, name: &PackageName) -> Result<Option<PackageName>, StorageError> {
        // Only the first four characters choose the index directory.
        let separators: Vec<usize> = name
            .as_str()
            .bytes()
            .take(4)
            .enumerate()
            .filter(|(_, byte)| matches!(byte, b'-' | b'_'))
            .map(|(at, _)| at)
            .collect();
        for choice in 0..1u32 << separators.len() {
            let mut variant = name.as_str().as_bytes().to_vec();
            for (bit, at) in separators.iter().enumerate() {
                variant[*at] = if choice >> bit & 1 == 1 { b'-' } else { b'_' };
            }
            let Ok(variant) = String::from_utf8(variant).unwrap_or_default().parse::<PackageName>()
            else {
                continue;
            };
            let file = self.index_dir.join(index_path(&variant));
            let Some(dir) = file.parent() else { continue };
            let entries = match fs::read_dir(dir) {
                Ok(entries) => entries,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(io_error("list", dir)(error)),
            };
            for found in entries {
                let found = found.map_err(io_error("list", dir))?.file_name();
                let Some(Ok(found)) = found.to_str().map(str::parse::<PackageName>) else {
                    continue;
                };
                if found != *name && is_same_name(&found, name) {
                    return Ok(Some(found));
                }
            }
        }
        Ok(None)
    }

    fn version_dir(&self, name: &PackageName, version: &Version) -> PathBuf {
        self.archive_dir.join(name.as_str()).join(version.to_string())
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        // The lock guards files, not memory, so a panic while it was held
        // leaves nothing in a state that the next writer could not handle.
        self.write_lock.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn parse(index_file: &Path, index: &str) -> Result<IndexFile, StorageError> {
    IndexFile::parse(index)
        .map_err(|source| StorageError::DamagedIndex { path: index_file.to_owned(), source })
}

fn io_error(action: &'static str, path: &Path) -> impl FnOnce(io::Error) -> StorageError {
    move |source| StorageError::Io { action, path: path.to_owned(), source }
}

/// Creates `dir` and its missing parents, each made durable in its parent.
fn create_dir(dir: &Path) -> Result<(), StorageError> {
    if dir.is_dir() {
        return Ok(());
    }
    let parent = match dir.parent() {
        Some(parent) if parent.as_os_str().is_empty() => Path::new("."),
        Some(parent) => parent,
        None => Path::new("/"),
    };
    create_dir(parent)?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o755);
    match builder.create(dir) {
        Ok(()) => sync_dir(parent),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && dir.is_dir() => Ok(()),
        Err(error) => Err(io_error("create the directory", dir)(error)),
    }
}

/// A new or renamed entry survives a power cut only once its directory is synced.
fn sync_dir(dir: &Path) -> Result<(), StorageError> {
    #[cfg(unix)]
    File::open(dir).and_then(|dir| dir.sync_all()).map_err(io_error("sync", dir))?;
    trace(Step::Synced(dir.to_owned()));
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    Renamed(PathBuf),
    Synced(PathBuf),
}

#[cfg(test)]
thread_local! {
    static STEPS: std::cell::RefCell<Vec<Step>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Lets tests check the order in which changes reach the disk.
fn trace(step: Step) {
    #[cfg(test)]
    STEPS.with(|steps| steps.borrow_mut().push(step));
    #[cfg(not(test))]
    let _ = step;
}

/// Writes are serialized only within one process, so a second server on
/// the same directory would lose index lines.
fn lock(data_dir: &Path) -> Result<File, StorageError> {
    let path = data_dir.join(LOCK_FILE);
    // Not truncated before it is locked: it names the process that holds it.
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(io_error("open", &path))?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            let mut holder = String::new();
            let _ = file.read_to_string(&mut holder);
            let holder = holder.trim().parse().ok();
            return Err(StorageError::InUse { dir: data_dir.to_owned(), holder });
        }
        Err(TryLockError::Error(error)) => return Err(io_error("lock", &path)(error)),
    }
    let noted = file.set_len(0).and_then(|()| writeln!(file, "{}", std::process::id()));
    noted.map_err(io_error("write", &path))?;
    Ok(file)
}

#[cfg(unix)]
fn check_not_writable_by_others(dir: &Path, metadata: &fs::Metadata) -> Result<(), StorageError> {
    use std::os::unix::fs::PermissionsExt;

    let mode = metadata.permissions().mode() & 0o7777;
    if mode & 0o022 == 0 {
        Ok(())
    } else {
        Err(StorageError::WritableByOthers { path: dir.to_owned(), mode })
    }
}

#[cfg(not(unix))]
fn check_not_writable_by_others(_: &Path, _: &fs::Metadata) -> Result<(), StorageError> {
    Ok(())
}

/// Checks every directory below `dir` and removes temporary files. Links
/// are not followed.
fn tidy(dir: &Path) -> Result<(), StorageError> {
    let metadata = fs::symlink_metadata(dir).map_err(io_error("inspect", dir))?;
    check_not_writable_by_others(dir, &metadata)?;
    for entry in fs::read_dir(dir).map_err(io_error("list", dir))? {
        let entry = entry.map_err(io_error("list", dir))?;
        let path = entry.path();
        let kind = entry.file_type().map_err(io_error("inspect", &path))?;
        if kind.is_dir() {
            tidy(&path)?;
        } else if is_temporary(&entry.file_name().to_string_lossy()) {
            fs::remove_file(&path).map_err(io_error("remove", &path))?;
        }
    }
    Ok(())
}

/// No package name or archive starts with a dot, so such a name can never be requested.
fn is_temporary(file_name: &str) -> bool {
    file_name.starts_with('.') && file_name.ends_with(".tmp")
}

/// `.{file_name}.{random}.tmp`: unguessable, so nobody can put a link in
/// its place beforehand.
fn temporary_name(file_name: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    hasher.write_u32(std::process::id());
    if let Ok(since) = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH) {
        hasher.write_u128(since.as_nanos());
    }
    format!(".{file_name}.{:016x}.tmp", hasher.finish())
}

fn open(path: &Path) -> Result<Option<StoredFile>, StorageError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error("open", path)(error)),
    };
    let metadata = file.metadata().map_err(io_error("inspect", path))?;
    Ok(metadata.is_file().then(|| StoredFile { file, len: metadata.len() }))
}

fn read_text(path: &Path) -> Result<Option<String>, StorageError> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error("read", path)(error)),
    }
}

fn write_index(index_file: &Path, index: &str) -> Result<(), StorageError> {
    match (index_file.parent(), index_file.file_name().and_then(|name| name.to_str())) {
        (Some(dir), Some(name)) => write_atomically(dir, name, index.as_bytes()),
        _ => Err(io_error("write", index_file)(io::ErrorKind::InvalidInput.into())),
    }
}

/// Readers see the old file or the new one, never a partial one. The
/// temporary file is created anew, never opened through a link.
fn write_atomically(dir: &Path, file_name: &str, contents: &[u8]) -> Result<(), StorageError> {
    create_dir(dir)?;
    let target = dir.join(file_name);
    let temporary = dir.join(temporary_name(file_name));

    let written =
        OpenOptions::new().write(true).create_new(true).open(&temporary).and_then(|mut file| {
            file.write_all(contents)?;
            file.sync_all()
        });
    if let Err(error) = written {
        let _ = fs::remove_file(&temporary);
        return Err(io_error("write", &temporary)(error));
    }
    fs::rename(&temporary, &target).map_err(io_error("replace", &target))?;
    trace(Step::Renamed(target));
    sync_dir(dir)
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::sync::Arc;
    use std::thread;

    use fracht_core::checksum::Sha256;
    use fracht_core::index::parse_index;

    use super::*;
    use crate::testdir::TestDir;

    fn entry(name: &str, version: &str, archive: &[u8]) -> IndexEntry {
        let line = format!(
            r#"{{"name":"{name}","vers":"{version}","cxx-std":"17","deps":[],"sha256":"{}"}}"#,
            Sha256::of(archive)
        );
        parse_index(&line).unwrap().remove(0)
    }

    fn name(text: &str) -> PackageName {
        text.parse().unwrap()
    }

    fn version(text: &str) -> Version {
        text.parse().unwrap()
    }

    fn contents(stored: Option<StoredFile>) -> Vec<u8> {
        let mut stored = stored.unwrap();
        let mut bytes = Vec::new();
        stored.file.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes.len() as u64, stored.len);
        bytes
    }

    fn index_of(storage: &Storage, package: &str) -> Vec<IndexEntry> {
        let bytes = contents(storage.index(&name(package)).unwrap());
        parse_index(&String::from_utf8(bytes).unwrap()).unwrap()
    }

    #[test]
    fn published_version_lands_in_the_layout_clients_expect() {
        let dir = TestDir::new();
        let storage = Storage::open(dir.path()).unwrap();
        let demo = entry("demo", "1.0.0", b"archive bytes");

        assert_eq!(storage.publish(&demo, b"archive bytes").unwrap(), Published::Added);

        assert_eq!(
            fs::read_to_string(dir.path().join("index/de/mo/demo")).unwrap(),
            format!("{}\n", demo.to_line())
        );
        assert_eq!(
            fs::read(dir.path().join("archives/demo/1.0.0/demo-1.0.0.fracht")).unwrap(),
            b"archive bytes"
        );
        assert_eq!(contents(storage.archive(&demo.name, &demo.vers).unwrap()), b"archive bytes");
        assert_eq!(index_of(&storage, "demo"), [demo]);
    }

    #[test]
    fn missing_package_and_missing_version_are_absent_not_errors() {
        let dir = TestDir::new();
        let storage = Storage::open(dir.path()).unwrap();
        storage.publish(&entry("demo", "1.0.0", b"a"), b"a").unwrap();

        assert!(storage.index(&name("other")).unwrap().is_none());
        assert!(storage.archive(&name("other"), &version("1.0.0")).unwrap().is_none());
        assert!(storage.archive(&name("demo"), &version("2.0.0")).unwrap().is_none());
    }

    #[test]
    fn new_name_that_differs_only_by_dash_and_underscore_is_taken() {
        let dir = TestDir::new();
        let storage = Storage::open(dir.path()).unwrap();
        for (existing, newcomer) in [("a-b", "a_b"), ("my_lib-x", "my-lib_x"), ("ab-cd", "ab_cd")] {
            let first = entry(existing, "1.0.0", b"first");
            assert_eq!(storage.publish(&first, b"first").unwrap(), Published::Added);
            let second = entry(newcomer, "1.0.0", b"second");
            assert_eq!(
                storage.publish(&second, b"second").unwrap(),
                Published::NameTaken(name(existing)),
                "{newcomer}"
            );
            assert!(storage.index(&name(newcomer)).unwrap().is_none());
            let next = entry(existing, "1.1.0", b"next");
            assert_eq!(storage.publish(&next, b"next").unwrap(), Published::Added);
        }
        assert_eq!(storage.publish(&entry("ab", "1.0.0", b""), b"").unwrap(), Published::Added);
    }

    #[test]
    fn published_version_cannot_be_replaced() {
        let dir = TestDir::new();
        let storage = Storage::open(dir.path()).unwrap();
        let first = entry("demo", "1.0.0-rc1", b"first");
        storage.publish(&first, b"first").unwrap();

        for same_release in ["1.0.0-rc1", "1.0.0-rc1+build.2", "1.0.0-RC1"] {
            let again = entry("demo", same_release, b"second");
            assert_eq!(
                storage.publish(&again, b"second").unwrap(),
                Published::VersionExists,
                "{same_release}"
            );
        }
        assert_eq!(contents(storage.archive(&first.name, &first.vers).unwrap()), b"first");
        assert_eq!(index_of(&storage, "demo"), [first]);

        let next = entry("demo", "1.0.0", b"third");
        assert_eq!(storage.publish(&next, b"third").unwrap(), Published::Added);
        assert_eq!(index_of(&storage, "demo").len(), 2);
    }

    #[test]
    fn yanking_changes_one_line_and_keeps_the_others_verbatim() {
        let dir = TestDir::new();
        let storage = Storage::open(dir.path()).unwrap();
        let index_file = dir.path().join("index/de/mo/demo");
        fs::create_dir_all(index_file.parent().unwrap()).unwrap();
        let digest = Sha256::of(b"a");
        let old = format!(
            r#"{{"name":"demo","vers":"0.9.0","cxx-std":"11","sha256":"{digest}","future-key":1}}"#
        );
        fs::write(&index_file, format!("{old}\n\n")).unwrap();
        storage.publish(&entry("demo", "1.0.0", b"a"), b"a").unwrap();

        let demo = name("demo");
        assert_eq!(storage.set_yanked(&demo, &version("1.0.0"), true).unwrap(), Yanked::Updated);
        let yanked: Vec<_> = index_of(&storage, "demo").iter().map(|e| e.yanked).collect();
        assert_eq!(yanked, [false, true]);
        assert!(fs::read_to_string(&index_file).unwrap().starts_with(&format!("{old}\n")));

        assert_eq!(storage.set_yanked(&demo, &version("1.0.0"), true).unwrap(), Yanked::Updated);
        assert_eq!(storage.set_yanked(&demo, &version("1.0.0"), false).unwrap(), Yanked::Updated);
        assert!(index_of(&storage, "demo").iter().all(|entry| !entry.yanked));
    }

    #[test]
    fn yanking_finds_a_version_published_with_build_metadata() {
        let dir = TestDir::new();
        let storage = Storage::open(dir.path()).unwrap();
        storage.publish(&entry("demo", "1.0.0+build.7", b"a"), b"a").unwrap();

        let demo = name("demo");
        assert_eq!(storage.set_yanked(&demo, &version("1.0.0"), true).unwrap(), Yanked::Updated);
        let index = index_of(&storage, "demo");
        assert_eq!((index[0].vers.to_string().as_str(), index[0].yanked), ("1.0.0+build.7", true));
    }

    #[test]
    fn yanking_something_unpublished_reports_it() {
        let dir = TestDir::new();
        let storage = Storage::open(dir.path()).unwrap();
        storage.publish(&entry("demo", "1.0.0", b"a"), b"a").unwrap();

        let missing = storage.set_yanked(&name("demo"), &version("2.0.0"), true).unwrap();
        assert_eq!(missing, Yanked::NoSuchVersion);
        let missing = storage.set_yanked(&name("other"), &version("1.0.0"), true).unwrap();
        assert_eq!(missing, Yanked::NoSuchVersion);
    }

    #[test]
    fn damaged_index_file_is_reported_and_left_alone() {
        let dir = TestDir::new();
        let storage = Storage::open(dir.path()).unwrap();
        let index_file = dir.path().join("index/de/mo/demo");
        fs::create_dir_all(index_file.parent().unwrap()).unwrap();
        fs::write(&index_file, "{broken\n").unwrap();

        let error = storage.publish(&entry("demo", "1.0.0", b"a"), b"a").unwrap_err();
        assert!(matches!(error, StorageError::DamagedIndex { .. }), "{error}");
        let error = storage.set_yanked(&name("demo"), &version("1.0.0"), true).unwrap_err();
        assert!(matches!(error, StorageError::DamagedIndex { .. }), "{error}");
        assert_eq!(fs::read_to_string(&index_file).unwrap(), "{broken\n");
        assert!(!dir.path().join("archives/demo").exists());
    }

    #[test]
    fn no_temporary_files_stay_behind() {
        let dir = TestDir::new();
        let storage = Storage::open(dir.path()).unwrap();
        storage.write_config(b"{}\n").unwrap();
        storage.publish(&entry("demo", "1.0.0", b"a"), b"a").unwrap();
        storage.set_yanked(&name("demo"), &version("1.0.0"), true).unwrap();

        let mut files = Vec::new();
        let mut pending = vec![dir.path().to_owned()];
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() { pending.push(path) } else { files.push(path) }
            }
        }
        files.sort();
        let root = dir.path();
        assert_eq!(
            files,
            [
                root.join("archives/demo/1.0.0/demo-1.0.0.fracht"),
                root.join("fracht-registry.lock"),
                root.join("index/config.json"),
                root.join("index/de/mo/demo"),
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_where_a_temporary_file_used_to_go_is_not_written_through() {
        let dir = TestDir::new();
        let storage = Storage::open(dir.path()).unwrap();
        let victim = dir.path().join("victim");
        fs::write(&victim, "untouched").unwrap();
        let version_dir = dir.path().join("archives/demo/1.0.0");
        fs::create_dir_all(&version_dir).unwrap();
        fs::create_dir_all(dir.path().join("index/de/mo")).unwrap();
        std::os::unix::fs::symlink(&victim, version_dir.join(".demo-1.0.0.fracht.tmp")).unwrap();
        std::os::unix::fs::symlink(&victim, dir.path().join("index/de/mo/.demo.tmp")).unwrap();

        storage.publish(&entry("demo", "1.0.0", b"a"), b"a").unwrap();

        assert_eq!(fs::read_to_string(&victim).unwrap(), "untouched");
        assert_eq!(fs::read(version_dir.join("demo-1.0.0.fracht")).unwrap(), b"a");
    }

    #[test]
    fn temporary_names_cannot_be_guessed() {
        let first = temporary_name("demo");
        let second = temporary_name("demo");
        assert_ne!(first, second);
        assert!(first.starts_with(".demo.") && first.ends_with(".tmp"), "{first}");
        assert!(first.len() >= ".demo..tmp".len() + 16, "{first}");
    }

    #[test]
    fn leftovers_of_an_interrupted_write_are_removed_at_the_start() {
        let dir = TestDir::new();
        let version_dir = dir.path().join("archives/demo/1.0.0");
        fs::create_dir_all(&version_dir).unwrap();
        fs::create_dir_all(dir.path().join("index/de/mo")).unwrap();
        let leftovers = [
            version_dir.join(".demo-1.0.0.fracht.0123456789abcdef.tmp"),
            dir.path().join("index/de/mo/.demo.tmp"),
            dir.path().join("index/.config.json.fedcba9876543210.tmp"),
        ];
        for leftover in &leftovers {
            fs::write(leftover, "partial").unwrap();
        }
        let kept = dir.path().join("index/de/mo/demo");
        fs::write(&kept, "").unwrap();

        Storage::open(dir.path()).unwrap();

        for leftover in &leftovers {
            assert!(!leftover.exists(), "{}", leftover.display());
        }
        assert!(kept.is_file());
    }

    #[cfg(unix)]
    #[test]
    fn data_directory_that_others_can_write_is_refused() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TestDir::new();
        let data = dir.path().join("data");
        let deeper = data.join("archives/demo");
        fs::create_dir_all(&deeper).unwrap();
        for (open, mode) in [(&data, 0o775), (&data, 0o757), (&deeper, 0o777)] {
            for path in [&data, &deeper] {
                fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
            }
            fs::set_permissions(open, fs::Permissions::from_mode(mode)).unwrap();

            let error = Storage::open(&data).err().unwrap();
            assert_eq!(
                error.to_string(),
                format!(
                    "other users can write to `{0}` (mode {mode:o}), so they could change \
                     what the registry serves; take that away with `chmod go-w {0}`",
                    open.display()
                )
            );
        }
        fs::set_permissions(&deeper, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(Storage::open(&data).is_ok());
    }

    #[test]
    fn data_directory_serves_one_storage_at_a_time() {
        let dir = TestDir::new();
        let storage = Storage::open(dir.path()).unwrap();

        let error = Storage::open(dir.path()).err().unwrap();
        assert_eq!(
            error.to_string(),
            format!(
                "the data directory `{}` is in use by another registry server (process {}); \
                 stop it, or give this one a directory of its own",
                dir.path().display(),
                std::process::id()
            )
        );

        drop(storage);
        assert!(Storage::open(dir.path()).is_ok());
    }

    #[test]
    fn archive_and_its_directories_are_on_disk_before_the_index_line() {
        let dir = TestDir::new();
        let storage = Storage::open(dir.path()).unwrap();
        STEPS.with(|steps| steps.borrow_mut().clear());

        storage.publish(&entry("demo", "1.0.0", b"a"), b"a").unwrap();

        let steps = STEPS.with(|steps| steps.borrow().clone());
        let at = |step: Step| {
            steps.iter().position(|taken| *taken == step).unwrap_or_else(|| panic!("{step:?}"))
        };
        let root = dir.path();
        let renamed = |path: &str| Step::Renamed(root.join(path));
        let synced = |path: &str| Step::Synced(root.join(path));
        let index_line = at(renamed("index/de/mo/demo"));
        for durable_first in [
            at(synced("archives")),
            at(synced("archives/demo")),
            at(renamed("archives/demo/1.0.0/demo-1.0.0.fracht")),
            at(synced("archives/demo/1.0.0")),
            at(synced("index")),
            at(synced("index/de")),
        ] {
            assert!(durable_first < index_line, "{steps:#?}");
        }
        assert!(index_line < at(synced("index/de/mo")), "{steps:#?}");
        assert!(
            at(renamed("archives/demo/1.0.0/demo-1.0.0.fracht"))
                < at(synced("archives/demo/1.0.0"))
        );
    }

    #[test]
    fn concurrent_publishes_of_one_package_all_reach_the_index() {
        let dir = TestDir::new();
        let storage = Arc::new(Storage::open(dir.path()).unwrap());
        let publishers: Vec<_> = (0..16)
            .map(|patch| {
                let storage = Arc::clone(&storage);
                thread::spawn(move || {
                    let archive = format!("archive {patch}").into_bytes();
                    let entry = entry("demo", &format!("1.0.{patch}"), &archive);
                    storage.publish(&entry, &archive).unwrap()
                })
            })
            .collect();
        for publisher in publishers {
            assert_eq!(publisher.join().unwrap(), Published::Added);
        }

        let mut versions: Vec<_> = index_of(&storage, "demo").into_iter().map(|e| e.vers).collect();
        versions.sort();
        let expected: Vec<_> = (0..16).map(|patch| version(&format!("1.0.{patch}"))).collect();
        assert_eq!(versions, expected);
    }
}
