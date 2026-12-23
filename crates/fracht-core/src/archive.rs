//! The `.fracht` package archive: a gzip-compressed tar of regular files with
//! `Fracht.toml` at the top level. Archives are handled in memory; they hold
//! one package's sources, not build output.

use std::collections::hash_map::Entry as Entry_;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::Read;
use std::path::{Component, Path};

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;

use crate::brand;
use crate::manifest::{Manifest, ManifestError};
use crate::name::{PackageName, package_id};
use crate::version::Version;

/// The name of the archive of one version of a package: `fmt-10.2.1.fracht`.
pub fn file_name(name: &PackageName, version: &Version) -> String {
    format!("{}.{}", package_id(name, version), brand::ARCHIVE_EXTENSION)
}

/// How much an archive may unpack to, as a guard against decompression bombs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// 512 MiB for a package archive from a registry, which holds one package's sources.
    Package,
    /// 4 GiB for an archive whose `sha256` the user wrote down: upstream
    /// sources such as Boost's are larger than any package. 1 GiB where
    /// addresses have 32 bits: what is unpacked is held in memory, beside
    /// the archive, and more would not fit.
    Pinned,
}

/// The limit of [`Limit::Pinned`] in GiB.
const PINNED_GIB: u64 = if usize::BITS < 64 { 1 } else { 4 };

impl Limit {
    pub fn bytes(self) -> u64 {
        match self {
            Self::Package => 512 * 1024 * 1024,
            Self::Pinned => PINNED_GIB * 1024 * 1024 * 1024,
        }
    }

    /// How many entries an archive may have, directories and links included.
    pub fn entries(self) -> usize {
        match self {
            Self::Package => 100_000,
            Self::Pinned => 1_000_000,
        }
    }
}

impl Limit {
    fn kind(self) -> &'static str {
        match self {
            Self::Package => "a package archive",
            Self::Pinned => "an archive pinned by `sha256`",
        }
    }
}

impl fmt::Display for Limit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let size = match self {
            Self::Package => "512 MiB".to_owned(),
            Self::Pinned => format!("{PINNED_GIB} GiB"),
        };
        write!(f, "{size}, the limit for {}", self.kind())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Relative path with `/` separators.
    pub path: String,
    pub contents: Vec<u8>,
    pub executable: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("the archive is damaged: {0}")]
    Damaged(#[from] std::io::Error),
    #[error("the file is {0}, not a gzip-compressed tar archive (.tar.gz)")]
    NotGzip(&'static str),
    #[error("the archive contains `{0}`, which would unpack outside the package directory")]
    UnsafePath(String),
    #[error("the archive contains `{0}`, which is neither a regular file nor a directory")]
    UnsupportedEntry(String),
    #[error("the archive contains `{0}` twice")]
    Duplicate(String),
    #[error(
        "the archive contains both `{0}` and `{1}`, which are one file where case does not count, as on macOS and Windows\n  \
         rename one of them"
    )]
    CaseConflict(String, String),
    #[error("the archive unpacks to more than {0}")]
    TooLarge(Limit),
    #[error(
        "there is not enough memory to unpack `{0}` of the archive\n  \
         fracht holds what an archive unpacks to in memory; free memory, or fetch it on a \
         machine with more"
    )]
    NoMemory(String),
    #[error("the archive has more than {} entries, the limit for {}", .0.entries(), .0.kind())]
    TooManyEntries(Limit),
    #[error("the archive has no {} at its top level", brand::MANIFEST_FILE)]
    NoManifest,
    #[error("the archive's {} is invalid:\n{}", brand::MANIFEST_FILE, .0)]
    InvalidManifest(#[from] ManifestError),
}

/// Packs entries in path order with fixed metadata, so equal input gives equal bytes.
pub fn pack(entries: &[Entry]) -> Result<Vec<u8>, ArchiveError> {
    check_names(entries)?;
    let mut sorted: Vec<&Entry> = entries.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));

    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::best()));
    for entry in sorted {
        if !is_safe(&entry.path) {
            return Err(ArchiveError::UnsafePath(entry.path.clone()));
        }
        let mut header = tar::Header::new_gnu();
        header.set_size(entry.contents.len() as u64);
        header.set_mode(if entry.executable { 0o755 } else { 0o644 });
        header.set_mtime(0);
        tar.append_data(&mut header, &entry.path, entry.contents.as_slice())?;
    }
    Ok(tar.into_inner()?.finish()?)
}

pub fn unpack(archive: &[u8]) -> Result<Vec<Entry>, ArchiveError> {
    check_gzip(archive)?;
    read_entries(GzDecoder::new(archive), Links::Refuse, Limit::Package)
}

/// Like [`unpack`] for the package archive of a `url` dependency.
pub fn unpack_pinned(archive: &[u8]) -> Result<Vec<Entry>, ArchiveError> {
    check_gzip(archive)?;
    read_entries(GzDecoder::new(archive), Links::Refuse, Limit::Pinned)
}

/// Unpacks a source tarball that someone else made. A link to a file in the
/// archive becomes a copy of that file; other links and special files are left out.
pub fn unpack_upstream(archive: &[u8]) -> Result<Vec<Entry>, ArchiveError> {
    check_gzip(archive)?;
    read_entries(GzDecoder::new(archive), Links::Copy, Limit::Pinned)
}

/// Tells another format by its first bytes, which the gzip decoder would
/// only call an invalid header. Anything unknown is left to the decoder.
fn check_gzip(archive: &[u8]) -> Result<(), ArchiveError> {
    const FORMATS: [(&[u8], &str); 5] = [
        (b"BZh", "bzip2-compressed (.tar.bz2)"),
        (b"\xfd7zXZ\x00", "xz-compressed (.tar.xz)"),
        (b"\x28\xb5\x2f\xfd", "zstd-compressed (.tar.zst)"),
        (b"PK\x03\x04", "a zip archive (.zip)"),
        (b"PK\x05\x06", "a zip archive (.zip)"),
    ];
    if let Some((_, kind)) = FORMATS.iter().find(|(magic, _)| archive.starts_with(magic)) {
        return Err(ArchiveError::NotGzip(kind));
    }
    if archive.get(257..262) == Some(b"ustar") {
        return Err(ArchiveError::NotGzip("an uncompressed tar archive (.tar)"));
    }
    Ok(())
}

/// Like [`unpack`] for a tar that is not compressed, as `git archive` writes it.
pub fn unpack_tar(archive: &[u8]) -> Result<Vec<Entry>, ArchiveError> {
    read_entries(archive, Links::Refuse, Limit::Package)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Links {
    Refuse,
    Copy,
}

fn read_entries(tar: impl Read, links: Links, limit: Limit) -> Result<Vec<Entry>, ArchiveError> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut linked = Vec::new();
    let mut unpacked_bytes = 0u64;
    for (index, file) in tar::Archive::new(tar).entries()?.enumerate() {
        if index == limit.entries() {
            return Err(ArchiveError::TooManyEntries(limit));
        }
        let mut file = file?;
        let path = file.path()?.to_string_lossy().into_owned();
        if !is_safe(&path) {
            return Err(ArchiveError::UnsafePath(path));
        }
        match file.header().entry_type() {
            tar::EntryType::Regular => {}
            // A pax global header carries metadata about the archive, such as a git commit.
            tar::EntryType::Directory | tar::EntryType::XGlobalHeader => continue,
            _ if links == Links::Refuse => return Err(ArchiveError::UnsupportedEntry(path)),
            kind @ (tar::EntryType::Symlink | tar::EntryType::Link) => {
                let target = file.link_name()?.map(|target| target.to_string_lossy().into_owned());
                // A symlink's target is relative to the link, a hard link's to the archive.
                let base = if kind == tar::EntryType::Symlink { path.as_str() } else { "" };
                linked
                    .extend(target.and_then(|target| resolve(base, &target)).map(|to| (path, to)));
                continue;
            }
            _ => continue,
        }
        unpacked_bytes = add(unpacked_bytes, file.size(), limit)?;
        let executable = file.header().mode().is_ok_and(|mode| mode & 0o111 != 0);
        let contents = read_all(&mut file, &path)?;
        entries.push(Entry { path, contents, executable });
    }
    let files: HashMap<&str, usize> =
        entries.iter().enumerate().map(|(at, entry)| (entry.path.as_str(), at)).collect();
    let mut copies = Vec::new();
    for (path, target) in linked {
        if let Some(&at) = files.get(target.as_str()) {
            let original = &entries[at];
            unpacked_bytes = add(unpacked_bytes, original.contents.len() as u64, limit)?;
            let mut contents = Vec::new();
            contents
                .try_reserve_exact(original.contents.len())
                .map_err(|_| ArchiveError::NoMemory(path.clone()))?;
            contents.extend_from_slice(&original.contents);
            copies.push(Entry { path, contents, executable: original.executable });
        }
    }
    entries.extend(copies);
    check_names(&entries)?;
    Ok(entries)
}

/// Reads a file of the archive with an allocation that fails as an error,
/// not as an abort, where the address space runs out, as on 32-bit systems.
fn read_all(file: &mut impl Read, path: &str) -> Result<Vec<u8>, ArchiveError> {
    let mut contents = Vec::new();
    let mut chunk = vec![0; 64 * 1024];
    loop {
        let read = match file.read(&mut chunk) {
            Ok(0) => return Ok(contents),
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        };
        contents.try_reserve(read).map_err(|_| ArchiveError::NoMemory(path.to_owned()))?;
        contents.extend_from_slice(chunk.get(..read).unwrap_or_default());
    }
}

fn add(total: u64, bytes: u64, limit: Limit) -> Result<u64, ArchiveError> {
    total
        .checked_add(bytes)
        .filter(|sum| *sum <= limit.bytes())
        .ok_or(ArchiveError::TooLarge(limit))
}

/// Refuses entries that would unpack to different files on different
/// systems: the same path twice, of which the last would win, or paths that
/// differ only by case, of which one would replace the other where case
/// does not count. Unicode normalization, which macOS also ignores, is not
/// compared.
pub fn check_names(entries: &[Entry]) -> Result<(), ArchiveError> {
    let mut names = Names::default();
    entries.iter().try_for_each(|entry| names.add(&entry.path))
}

/// The paths of one tree as far as it is known, for [`check_names`] over a
/// tree that is written in parts.
#[derive(Debug, Default)]
pub struct Names {
    seen: HashMap<String, String>,
    files: HashSet<String>,
}

impl Names {
    pub fn add(&mut self, file: &str) -> Result<(), ArchiveError> {
        if !self.files.insert(file.to_owned()) {
            return Err(ArchiveError::Duplicate(file.to_owned()));
        }
        let ends = file.match_indices('/').map(|(at, _)| at).chain([file.len()]);
        for end in ends {
            let path = &file[..end];
            match self.seen.entry(path.to_lowercase()) {
                Entry_::Vacant(vacant) => {
                    vacant.insert(path.to_owned());
                }
                Entry_::Occupied(known) if known.get() != path => {
                    return Err(ArchiveError::CaseConflict(known.get().clone(), path.to_owned()));
                }
                Entry_::Occupied(_) => {}
            }
        }
        Ok(())
    }
}

/// The path a link points to, if it stays inside the archive.
fn resolve(link: &str, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = link.split('/').collect();
    parts.pop();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    (!target.starts_with('/')).then(|| parts.join("/"))
}

/// Removes a leading directory from every entry, or returns `None` if an entry lies outside it.
pub fn strip_prefix(entries: Vec<Entry>, prefix: &str) -> Option<Vec<Entry>> {
    let prefix = format!("{}/", prefix.trim_matches('/'));
    let strip = |entry: Entry| {
        let path = entry.path.strip_prefix(&prefix)?.to_owned();
        Some(Entry { path, ..entry })
    };
    entries.into_iter().map(strip).collect()
}

/// Source tarballs usually wrap everything in one directory, such as
/// `fmt-10.2.1/`. If all entries share one, this removes it.
pub fn without_wrapping_dir(entries: Vec<Entry>) -> Vec<Entry> {
    let top = |entry: &Entry| entry.path.split_once('/').map(|(top, _)| top.to_owned());
    let Some(wrapper) = entries.first().and_then(top) else { return entries };
    if !entries.iter().all(|entry| top(entry).as_ref() == Some(&wrapper)) {
        return entries;
    }
    let strip = |entry: Entry| Entry { path: entry.path[wrapper.len() + 1..].to_owned(), ..entry };
    entries.into_iter().map(strip).collect()
}

pub fn manifest(entries: &[Entry]) -> Result<Manifest, ArchiveError> {
    let file = entries.iter().find(|entry| entry.path == brand::MANIFEST_FILE);
    let file = file.ok_or(ArchiveError::NoManifest)?;
    Ok(Manifest::parse(&String::from_utf8_lossy(&file.contents))?)
}

fn is_safe(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path).components().all(|part| matches!(part, Component::Normal(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, contents: &str) -> Entry {
        Entry { path: path.to_owned(), contents: contents.as_bytes().to_vec(), executable: false }
    }

    const MANIFEST: &str = "[package]\nname = \"demo\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n";

    #[test]
    fn file_name_is_the_package_id_with_the_archive_extension() {
        let (name, version) = ("fmt".parse().unwrap(), "10.2.1".parse().unwrap());
        assert_eq!(file_name(&name, &version), "fmt-10.2.1.fracht");
    }

    #[test]
    fn pack_then_unpack_returns_the_entries_in_path_order() {
        let entries = [entry("src/demo.cpp", "int x;"), entry("Fracht.toml", MANIFEST)];
        let unpacked = unpack(&pack(&entries).unwrap()).unwrap();
        assert_eq!(unpacked, [entries[1].clone(), entries[0].clone()]);
        assert_eq!(manifest(&unpacked).unwrap().package.name.as_str(), "demo");
    }

    #[test]
    fn packing_is_deterministic() {
        let forward = [entry("a", "1"), entry("b", "2")];
        let backward = [entry("b", "2"), entry("a", "1")];
        assert_eq!(pack(&forward).unwrap(), pack(&backward).unwrap());
    }

    #[test]
    fn paths_leaving_the_package_directory_are_refused() {
        for path in ["../evil", "/etc/passwd", "a/../../b", ""] {
            assert!(matches!(pack(&[entry(path, "")]), Err(ArchiveError::UnsafePath(_))), "{path}");
        }
    }

    #[test]
    fn archive_without_manifest_is_reported() {
        let unpacked = unpack(&pack(&[entry("src/a.cpp", "")]).unwrap()).unwrap();
        assert!(matches!(manifest(&unpacked), Err(ArchiveError::NoManifest)));
    }

    fn tar_with_links() -> Vec<u8> {
        let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        let mut file = tar::Header::new_gnu();
        file.set_size(3);
        file.set_mode(0o644);
        tar.append_data(&mut file, "pkg-1.0/include/real.h", &b"abc"[..]).unwrap();
        for (path, target) in [
            ("pkg-1.0/src/alias.h", "../include/real.h"),
            ("pkg-1.0/dangling.h", "nowhere.h"),
            ("pkg-1.0/escape.h", "../../etc/passwd"),
            ("pkg-1.0/absolute.h", "/etc/passwd"),
        ] {
            let mut link = tar::Header::new_gnu();
            link.set_entry_type(tar::EntryType::Symlink);
            link.set_size(0);
            tar.append_link(&mut link, path, target).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn links_are_refused_in_packages_and_copied_from_upstream_sources() {
        let archive = tar_with_links();
        assert!(matches!(unpack(&archive), Err(ArchiveError::UnsupportedEntry(_))));

        let entries = unpack_upstream(&archive).unwrap();
        let paths: Vec<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
        assert_eq!(paths, ["pkg-1.0/include/real.h", "pkg-1.0/src/alias.h"]);
        assert_eq!(entries[1].contents, b"abc");

        let stripped = strip_prefix(entries.clone(), "pkg-1.0").unwrap();
        assert_eq!(stripped[0].path, "include/real.h");
        assert!(strip_prefix(entries, "pkg-1.0/include").is_none());
    }

    #[test]
    fn names_that_differ_only_by_case_or_repeat_are_refused() {
        let cases = [
            (vec![entry("Fracht.toml", MANIFEST), entry("fracht.TOML", MANIFEST)], "fracht.TOML"),
            (vec![entry("include/A.h", ""), entry("Include/b.h", "")], "Include"),
            (vec![entry("src/Ä.cpp", ""), entry("src/ä.cpp", "")], "src/ä.cpp"),
        ];
        for (entries, second) in cases {
            match pack(&entries) {
                Err(ArchiveError::CaseConflict(_, found)) => assert_eq!(found, second),
                other => panic!("{second}: {other:?}"),
            }
        }
        let twice = [entry("Fracht.toml", MANIFEST), entry("Fracht.toml", "")];
        assert!(matches!(pack(&twice), Err(ArchiveError::Duplicate(_))));
        assert!(pack(&[entry("include/a.h", ""), entry("include/b.h", "")]).is_ok());

        // Written by another tool, which does not check.
        let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        for path in ["Fracht.toml", "fracht.TOML"] {
            let mut header = tar::Header::new_gnu();
            header.set_size(MANIFEST.len() as u64);
            header.set_mode(0o644);
            tar.append_data(&mut header, path, MANIFEST.as_bytes()).unwrap();
        }
        let archive = tar.into_inner().unwrap().finish().unwrap();
        assert!(matches!(unpack(&archive), Err(ArchiveError::CaseConflict(_, _))));
        assert!(matches!(unpack_upstream(&archive), Err(ArchiveError::CaseConflict(_, _))));
        assert!(matches!(unpack_pinned(&archive), Err(ArchiveError::CaseConflict(_, _))));
        let mut plain = Vec::new();
        GzDecoder::new(archive.as_slice()).read_to_end(&mut plain).unwrap();
        assert!(matches!(unpack_tar(&plain), Err(ArchiveError::CaseConflict(_, _))));
    }

    #[test]
    fn other_formats_are_named_by_their_first_bytes() {
        let tar = {
            let mut tar = tar::Builder::new(Vec::new());
            let mut header = tar::Header::new_ustar();
            header.set_size(1);
            tar.append_data(&mut header, "a", &b"x"[..]).unwrap();
            tar.into_inner().unwrap()
        };
        let cases: [(&[u8], &str); 5] = [
            (b"BZh91AY&SY", "the file is bzip2-compressed (.tar.bz2), not a gzip-compressed"),
            (b"\xfd7zXZ\x00\x00\x04", "the file is xz-compressed (.tar.xz)"),
            (b"\x28\xb5\x2f\xfd\x00", "the file is zstd-compressed (.tar.zst)"),
            (b"PK\x03\x04\x14\x00", "the file is a zip archive (.zip)"),
            (&tar, "the file is an uncompressed tar archive (.tar)"),
        ];
        for (bytes, message) in cases {
            for result in [unpack(bytes), unpack_upstream(bytes)] {
                let error = result.unwrap_err().to_string();
                assert!(error.starts_with(message), "{error}");
            }
        }
        assert!(unpack_tar(&tar).is_ok(), "what git writes stays readable");
    }

    /// A tar whose only file claims `size` bytes and holds none of them.
    fn claiming(size: u64) -> Vec<u8> {
        let mut header = tar::Header::new_gnu();
        header.set_path("big.bin").unwrap();
        header.set_size(size);
        header.set_mode(0o644);
        header.set_cksum();
        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        std::io::Write::write_all(&mut gz, header.as_bytes()).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn packages_unpack_to_512_mib_and_pinned_archives_to_4_gib() {
        let mib = 1024 * 1024;
        let over_package = claiming(512 * mib + 1);
        let error = unpack(&over_package).unwrap_err().to_string();
        assert_eq!(
            error,
            "the archive unpacks to more than 512 MiB, the limit for a package archive"
        );
        for result in [unpack_pinned(&over_package), unpack_upstream(&over_package)] {
            assert!(matches!(result, Err(ArchiveError::Damaged(_))), "the size is allowed");
        }

        let over_pinned = claiming(Limit::Pinned.bytes() + 1);
        let error = unpack_upstream(&over_pinned).unwrap_err().to_string();
        let expected = if cfg!(target_pointer_width = "64") { "4 GiB" } else { "1 GiB" };
        assert_eq!(
            error,
            format!(
                "the archive unpacks to more than {expected}, the limit for an archive pinned by \
                 `sha256`"
            )
        );
        assert!(matches!(unpack_pinned(&over_pinned), Err(ArchiveError::TooLarge(Limit::Pinned))));
    }

    fn tar_of(build: impl FnOnce(&mut tar::Builder<GzEncoder<Vec<u8>>>)) -> Vec<u8> {
        let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        build(&mut tar);
        tar.into_inner().unwrap().finish().unwrap()
    }

    fn empty_file(tar: &mut tar::Builder<GzEncoder<Vec<u8>>>, path: &str) {
        let mut header = tar::Header::new_gnu();
        header.set_size(0);
        header.set_mode(0o644);
        tar.append_data(&mut header, path, &b""[..]).unwrap();
    }

    #[test]
    fn many_links_to_one_file_are_copied_at_once() {
        let files = 50_000;
        let archive = tar_of(|tar| {
            for i in 0..files {
                empty_file(tar, &format!("p/f{i}.h"));
            }
            for i in 0..files {
                let mut link = tar::Header::new_gnu();
                link.set_entry_type(tar::EntryType::Symlink);
                link.set_size(0);
                tar.append_link(&mut link, format!("p/l{i}.h"), format!("f{}.h", files - 1))
                    .unwrap();
            }
        });

        let entries = unpack_upstream(&archive).unwrap();

        assert_eq!(entries.len(), 2 * files);
        assert_eq!(entries.last().unwrap().path, format!("p/l{}.h", files - 1));
    }

    #[test]
    fn the_number_of_entries_is_limited() {
        let archive = tar_of(|tar| {
            for i in 0..=Limit::Package.entries() {
                empty_file(tar, &format!("e{i}"));
            }
        });
        assert_eq!(
            unpack(&archive).unwrap_err().to_string(),
            "the archive has more than 100000 entries, the limit for a package archive"
        );
        assert!(unpack_pinned(&archive).is_ok());
    }

    #[test]
    fn sizes_that_add_up_beyond_any_number_are_too_large() {
        assert!(matches!(add(1, u64::MAX, Limit::Pinned), Err(ArchiveError::TooLarge(_))));
        assert_eq!(add(1, 2, Limit::Package).unwrap(), 3);
    }

    #[test]
    fn garbage_is_reported_as_damaged() {
        assert!(matches!(unpack(b"not an archive"), Err(ArchiveError::Damaged(_))));
    }
}
