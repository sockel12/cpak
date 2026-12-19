//! The `.fracht` package archive: a gzip-compressed tar of regular files with
//! `Fracht.toml` at the top level. Archives are handled in memory; they hold
//! one package's sources, not build output.

use std::collections::hash_map::Entry as Entry_;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Component, Path};

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;

use crate::brand;
use crate::manifest::{Manifest, ManifestError};

/// Refuses archives that unpack to more than this, as a guard against decompression bombs.
const MAX_UNPACKED_BYTES: u64 = 512 * 1024 * 1024;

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
    #[error("the archive unpacks to more than {} MiB", MAX_UNPACKED_BYTES / (1024 * 1024))]
    TooLarge,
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
    read_entries(GzDecoder::new(archive), Links::Refuse)
}

/// Unpacks a source tarball that someone else made. A link to a file in the
/// archive becomes a copy of that file; other links and special files are left out.
pub fn unpack_upstream(archive: &[u8]) -> Result<Vec<Entry>, ArchiveError> {
    read_entries(GzDecoder::new(archive), Links::Copy)
}

/// Like [`unpack`] for a tar that is not compressed, as `git archive` writes it.
pub fn unpack_tar(archive: &[u8]) -> Result<Vec<Entry>, ArchiveError> {
    read_entries(archive, Links::Refuse)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Links {
    Refuse,
    Copy,
}

fn read_entries(tar: impl Read, links: Links) -> Result<Vec<Entry>, ArchiveError> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut linked = Vec::new();
    let mut unpacked_bytes = 0u64;
    for file in tar::Archive::new(tar).entries()? {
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
        unpacked_bytes += file.size();
        if unpacked_bytes > MAX_UNPACKED_BYTES {
            return Err(ArchiveError::TooLarge);
        }
        let executable = file.header().mode().is_ok_and(|mode| mode & 0o111 != 0);
        let mut contents = Vec::new();
        file.read_to_end(&mut contents)?;
        entries.push(Entry { path, contents, executable });
    }
    for (path, target) in linked {
        if let Some(original) = entries.iter().find(|entry| entry.path == target) {
            unpacked_bytes += original.contents.len() as u64;
            if unpacked_bytes > MAX_UNPACKED_BYTES {
                return Err(ArchiveError::TooLarge);
            }
            entries.push(Entry { path, ..original.clone() });
        }
    }
    check_names(&entries)?;
    Ok(entries)
}

/// Refuses entries that would unpack to different files on different
/// systems: the same path twice, of which the last would win, or paths that
/// differ only by case, of which one would replace the other where case
/// does not count. Unicode normalization, which macOS also ignores, is not
/// compared.
fn check_names(entries: &[Entry]) -> Result<(), ArchiveError> {
    let mut seen: HashMap<String, &str> = HashMap::new();
    let mut files = HashSet::new();
    for entry in entries {
        if !files.insert(entry.path.as_str()) {
            return Err(ArchiveError::Duplicate(entry.path.clone()));
        }
        let ends = entry.path.match_indices('/').map(|(at, _)| at).chain([entry.path.len()]);
        for end in ends {
            let path = &entry.path[..end];
            match seen.entry(path.to_lowercase()) {
                Entry_::Vacant(vacant) => {
                    vacant.insert(path);
                }
                Entry_::Occupied(known) if *known.get() != path => {
                    return Err(ArchiveError::CaseConflict(
                        known.get().to_string(),
                        path.to_owned(),
                    ));
                }
                Entry_::Occupied(_) => {}
            }
        }
    }
    Ok(())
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
    }

    #[test]
    fn garbage_is_reported_as_damaged() {
        assert!(matches!(unpack(b"not an archive"), Err(ArchiveError::Damaged(_))));
    }
}
