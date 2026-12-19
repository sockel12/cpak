//! Turns a package directory into the archive and index entry a registry stores.

use fracht_core::archive::{self, ArchiveError, Entry};
use fracht_core::brand;
use fracht_core::checksum::Sha256;
use fracht_core::index::{IndexEntry, IndexError};
use fracht_core::layout;

use crate::fsx::{self, IoError};
use crate::graph::{UPSTREAM_DIR, VENDOR_DIR};
use crate::package::Package;

/// Top-level files that travel with the sources if present.
const DOCUMENT_PREFIXES: [&str; 4] = ["LICENSE", "COPYING", "NOTICE", "README"];

pub struct Packed {
    pub archive: Vec<u8>,
    pub entry: IndexEntry,
    /// Paths inside the archive, sorted.
    pub files: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum PackError {
    #[error("the package cannot be published: {0}")]
    Index(#[from] IndexError),
    #[error(transparent)]
    Archive(#[from] ArchiveError),
    #[error(transparent)]
    Io(#[from] IoError),
}

pub fn pack(package: &Package) -> Result<Packed, PackError> {
    let all = fsx::files_below(&package.root)?;
    let is_document = |name: &str| DOCUMENT_PREFIXES.iter().any(|prefix| name.starts_with(prefix));
    let in_dir = |file: &str, dirs: &[&str]| {
        file.split_once('/').is_some_and(|(top, _)| dirs.contains(&top))
    };
    let wanted = |file: &String| {
        if file == brand::MANIFEST_FILE || (!file.contains('/') && is_document(file)) {
            true
        } else if package.manifest.uses_fixed_layout() {
            in_dir(file, &layout::REQUIRED_DIRS) || package.sources.elsewhere.contains(file)
        } else if package.manifest.source.is_some() {
            // A recipe travels alone; its code is fetched from where `[source]` points.
            false
        } else {
            file != brand::LOCK_FILE
                && !in_dir(file, &[layout::BUILD_DIR, VENDOR_DIR, UPSTREAM_DIR])
        }
    };
    let files: Vec<String> = all.into_iter().filter(wanted).collect();

    let entries = files
        .iter()
        .map(|path| {
            let contents = fsx::read(&package.root.join(path))?;
            Ok(Entry { path: path.clone(), contents, executable: false })
        })
        .collect::<Result<Vec<_>, IoError>>()?;
    let archive = archive::pack(&entries)?;
    let entry = IndexEntry::from_manifest(&package.manifest, Sha256::of(&archive))?;
    Ok(Packed { archive, entry, files })
}
