//! The registry's files: `index/` laid out as clients expect it and
//! `archives/{name}/{version}/{name}-{version}.fracht`.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use fracht_core::index::{IndexEntry, IndexError, index_path, parse_index};
use fracht_core::name::PackageName;
use fracht_core::version::Version;

use crate::route::archive_file_name;

const CONFIG_FILE: &str = "config.json";

pub struct Storage {
    index_dir: PathBuf,
    archive_dir: PathBuf,
    /// Held for every change, so that reading an index file, deciding and
    /// replacing it is one step.
    write_lock: Mutex<()>,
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
}

impl Storage {
    pub fn open(data_dir: &Path) -> Result<Self, StorageError> {
        let storage = Self {
            index_dir: data_dir.join("index"),
            archive_dir: data_dir.join("archives"),
            write_lock: Mutex::new(()),
        };
        create_dir(&storage.index_dir)?;
        create_dir(&storage.archive_dir)?;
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
        let mut index = read_text(&index_file)?.unwrap_or_default();
        if index.trim().is_empty()
            && let Some(existing) = self.spelled_otherwise(&entry.name)?
        {
            return Ok(Published::NameTaken(existing));
        }
        let published = parse(&index_file, &index)?;
        if published.iter().any(|existing| is_same_release(&existing.vers, &entry.vers)) {
            return Ok(Published::VersionExists);
        }

        // The archive goes first: a crash in between leaves an archive nobody
        // refers to, which the next attempt replaces, not a line without an archive.
        write_atomically(
            &self.version_dir(&entry.name, &entry.vers),
            &archive_file_name(&entry.name, &entry.vers),
            archive,
        )?;

        if !index.is_empty() && !index.ends_with('\n') {
            index.push('\n');
        }
        index.push_str(&entry.to_line());
        index.push('\n');
        write_index(&index_file, &index)?;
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
        let entries = parse(&index_file, &index)?;

        // Other lines are kept as they are, including keys this server does not know.
        let lines = index.lines().filter(|line| !line.trim().is_empty());
        let mut updated = String::with_capacity(index.len() + 1);
        let mut found = false;
        for (line, mut entry) in lines.zip(entries) {
            if entry.vers == *version {
                found = true;
                entry.yanked = yanked;
                updated.push_str(&entry.to_line());
            } else {
                updated.push_str(line);
            }
            updated.push('\n');
        }
        if !found {
            return Ok(Yanked::NoSuchVersion);
        }
        if updated != index {
            write_index(&index_file, &updated)?;
        }
        Ok(Yanked::Updated)
    }

    /// A package already here whose name differs from `name` only by `-`
    /// and `_`, as crates.io treats them as the same.
    fn spelled_otherwise(&self, name: &PackageName) -> Result<Option<PackageName>, StorageError> {
        let normalized = |text: &str| text.replace('-', "_");
        let wanted = normalized(name.as_str());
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
                let Some(found) = found.to_str() else { continue };
                if found != name.as_str()
                    && normalized(found) == wanted
                    && let Ok(existing) = found.parse()
                {
                    return Ok(Some(existing));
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

/// Build metadata does not tell releases apart (SemVer 2.0, section 10). Case
/// is ignored because on a case-insensitive file system `1.0.0-RC1` and
/// `1.0.0-rc1` would share one archive path.
fn is_same_release(a: &Version, b: &Version) -> bool {
    (a.major, a.minor, a.patch) == (b.major, b.minor, b.patch)
        && a.pre.as_str().eq_ignore_ascii_case(b.pre.as_str())
}

fn parse(index_file: &Path, index: &str) -> Result<Vec<IndexEntry>, StorageError> {
    parse_index(index)
        .map_err(|source| StorageError::DamagedIndex { path: index_file.to_owned(), source })
}

fn io_error(action: &'static str, path: &Path) -> impl FnOnce(io::Error) -> StorageError {
    move |source| StorageError::Io { action, path: path.to_owned(), source }
}

fn create_dir(dir: &Path) -> Result<(), StorageError> {
    fs::create_dir_all(dir).map_err(io_error("create the directory", dir))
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
/// temporary name starts with a dot, which no package name or archive does,
/// so it can never be requested.
fn write_atomically(dir: &Path, file_name: &str, contents: &[u8]) -> Result<(), StorageError> {
    create_dir(dir)?;
    let target = dir.join(file_name);
    let temporary = dir.join(format!(".{file_name}.tmp"));

    let written = File::create(&temporary).and_then(|mut file| {
        file.write_all(contents)?;
        file.sync_all()
    });
    written.map_err(io_error("write", &temporary))?;
    fs::rename(&temporary, &target).map_err(io_error("replace", &target))
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::sync::Arc;
    use std::thread;

    use fracht_core::checksum::Sha256;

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
                root.join("index/config.json"),
                root.join("index/de/mo/demo"),
            ]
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
