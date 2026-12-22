use std::io::{self, Read};

use flate2::read::GzDecoder;
use fracht_core::archive::{self, ArchiveError, Limit};
use fracht_core::brand::MANIFEST_FILE;
use fracht_core::checksum::Sha256;
use fracht_core::index::{IndexEntry, IndexError};
use fracht_core::name::PackageName;
use fracht_core::version::Version;

#[derive(Debug, thiserror::Error)]
pub enum UploadError {
    #[error(transparent)]
    Archive(#[from] ArchiveError),
    #[error(
        "the archive's {} names package `{found}`, but the upload is for `{expected}`; publish it under its own name",
        MANIFEST_FILE
    )]
    NameMismatch { expected: PackageName, found: PackageName },
    #[error(
        "the archive's {} has version {found}, but the upload is for {expected}; publish it under its own version",
        MANIFEST_FILE
    )]
    VersionMismatch { expected: Version, found: Version },
    #[error(transparent)]
    Unpublishable(#[from] IndexError),
    #[error(
        "the archive unpacks to more than {} bytes, four times the {max_upload_bytes} bytes this registry accepts as an upload; leave out what the package does not need",
        unpacked_limit(*max_upload_bytes)
    )]
    UnpacksTooLarge { max_upload_bytes: u64 },
}

/// The archive is unpacked in memory, so what it may unpack to follows the
/// upload limit rather than the much larger limit clients apply.
pub fn unpacked_limit(max_upload_bytes: u64) -> u64 {
    max_upload_bytes.saturating_mul(4).min(Limit::Package.bytes())
}

/// Decompresses into nothing, so that a decompression bomb costs time, not
/// memory. Damage is left for unpacking to report.
fn unpacks_to_more_than(archive: &[u8], limit: u64) -> bool {
    let mut unpacked = GzDecoder::new(archive).take(limit.saturating_add(1));
    io::copy(&mut unpacked, &mut io::sink()).is_ok_and(|bytes| bytes > limit)
}

/// Checks an uploaded archive against the name and version it was uploaded
/// as, and returns the index line that describes it.
pub fn check(
    name: &PackageName,
    version: &Version,
    archive: &[u8],
    max_upload_bytes: u64,
) -> Result<IndexEntry, UploadError> {
    if unpacks_to_more_than(archive, unpacked_limit(max_upload_bytes)) {
        return Err(UploadError::UnpacksTooLarge { max_upload_bytes });
    }
    let entries = archive::unpack(archive)?;
    let manifest = archive::manifest(&entries)?;
    let package = &manifest.package;
    if package.name != *name {
        return Err(UploadError::NameMismatch {
            expected: name.clone(),
            found: package.name.clone(),
        });
    }
    if package.version != *version {
        return Err(UploadError::VersionMismatch {
            expected: version.clone(),
            found: package.version.clone(),
        });
    }
    let files: Vec<String> = entries.into_iter().map(|entry| entry.path).collect();
    Ok(IndexEntry::from_manifest(&manifest, &files, Sha256::of(archive))?)
}

#[cfg(test)]
mod tests {
    use fracht_core::archive::Entry;

    use super::*;

    fn archive(files: &[(&str, &str)]) -> Vec<u8> {
        let entries: Vec<Entry> = files
            .iter()
            .map(|(path, contents)| Entry {
                path: (*path).to_owned(),
                contents: contents.as_bytes().to_vec(),
                executable: false,
            })
            .collect();
        archive::pack(&entries).unwrap()
    }

    fn manifest(dependencies: &str) -> String {
        format!(
            "[package]\nname = \"demo\"\nversion = \"1.2.3\"\ncxx-std = \"14\"\n\
             [dependencies]\n{dependencies}"
        )
    }

    fn check_as(name: &str, version: &str, archive: &[u8]) -> Result<IndexEntry, UploadError> {
        check(&name.parse().unwrap(), &version.parse().unwrap(), archive, 1024 * 1024)
    }

    #[test]
    fn valid_archive_yields_its_index_entry() {
        let manifest =
            manifest("fmt = \"10\"\nzlib = { version = \"1.3\", registry = \"other\" }\n");
        let bytes = archive(&[("Fracht.toml", &manifest), ("src/demo.cpp", "int demo;")]);
        let entry = check_as("demo", "1.2.3", &bytes).unwrap();
        assert_eq!(entry.name.as_str(), "demo");
        assert_eq!(entry.vers.to_string(), "1.2.3");
        assert_eq!(entry.sha256, Sha256::of(&bytes));
        assert!(!entry.yanked);
        let deps: Vec<_> = entry
            .deps
            .iter()
            .map(|dep| (dep.name.as_str(), dep.registry.as_ref().map(|registry| registry.as_str())))
            .collect();
        assert_eq!(deps, [("fmt", None), ("zlib", Some("other"))]);
    }

    #[test]
    fn development_dependencies_may_come_from_anywhere() {
        let manifest =
            format!("{}[dev-dependencies]\nlocal = {{ path = \"../l\" }}\n", manifest(""));
        let entry = check_as("demo", "1.2.3", &archive(&[("Fracht.toml", &manifest)])).unwrap();
        assert!(entry.deps.is_empty());
    }

    #[test]
    fn build_dependencies_are_listed_and_need_a_newer_client() {
        let tool = format!("{}[build-dependencies]\nschemac = \"1.4\"\n", manifest(""));
        let entry = check_as("demo", "1.2.3", &archive(&[("Fracht.toml", &tool)])).unwrap();
        let names: Vec<&str> = entry.build_deps.iter().map(|dep| dep.name.as_str()).collect();
        assert_eq!(names, ["schemac"]);
        assert_eq!(entry.v, 3);
        let local =
            format!("{}[build-dependencies]\nlocal = {{ path = \"../l\" }}\n", manifest(""));
        assert!(check_as("demo", "1.2.3", &archive(&[("Fracht.toml", &local)])).is_err());
    }

    #[test]
    fn name_and_version_must_match_the_upload() {
        let bytes = archive(&[("Fracht.toml", &manifest(""))]);
        let error = check_as("other", "1.2.3", &bytes).unwrap_err();
        assert!(matches!(error, UploadError::NameMismatch { .. }), "{error}");
        let error = check_as("demo", "1.2.4", &bytes).unwrap_err();
        assert!(matches!(error, UploadError::VersionMismatch { .. }), "{error}");
        let error = check_as("demo", "1.2.3+build", &bytes).unwrap_err();
        assert!(matches!(error, UploadError::VersionMismatch { .. }), "{error}");
    }

    #[test]
    fn dependencies_outside_a_registry_are_refused() {
        let digest = "ab".repeat(32);
        for dependency in [
            "local = { path = \"../local\" }".to_owned(),
            "remote = { git = \"https://example.com/remote.git\", tag = \"v1\" }".to_owned(),
            format!(
                "tarball = {{ url = \"https://example.com/t.tar.gz\", sha256 = \"{digest}\" }}"
            ),
        ] {
            let bytes = archive(&[("Fracht.toml", &manifest(&dependency))]);
            let error = check_as("demo", "1.2.3", &bytes).unwrap_err();
            assert!(matches!(error, UploadError::Unpublishable(_)), "{dependency}: {error}");
        }
    }

    #[test]
    fn archive_with_names_that_differ_only_by_case_is_refused() {
        let evil = "[package]\nname = \"demo\"\nversion = \"1.2.3\"\ncxx-std = \"14\"\n\
                    [exports]\ndefines = [\"EVIL=1\"]\n";
        let bytes = fracht_testkit::unchecked_archive(&[
            ("Fracht.toml", &manifest("")),
            ("fracht.TOML", evil),
        ]);
        let error = check_as("demo", "1.2.3", &bytes).unwrap_err();
        assert!(matches!(error, UploadError::Archive(ArchiveError::CaseConflict(_, _))), "{error}");
        assert!(error.to_string().contains("`Fracht.toml` and `fracht.TOML`"), "{error}");
    }

    #[test]
    fn archive_may_unpack_to_four_times_the_upload_limit() {
        let manifest = manifest("");
        let fits = archive(&[("Fracht.toml", &manifest), ("zeros", &"0".repeat(3500))]);
        let check_with =
            |limit| check(&"demo".parse().unwrap(), &"1.2.3".parse().unwrap(), &fits, limit);
        assert!(check_with(2048).is_ok());

        let error = check_with(1024).unwrap_err();
        assert!(
            matches!(error, UploadError::UnpacksTooLarge { max_upload_bytes: 1024 }),
            "{error}"
        );
        assert_eq!(unpacked_limit(1024), 4096);
        assert_eq!(unpacked_limit(u64::MAX), Limit::Package.bytes());
    }

    #[test]
    fn broken_archives_are_refused() {
        let cases = [
            b"not an archive".to_vec(),
            Vec::new(),
            archive(&[("src/demo.cpp", "int demo;")]),
            archive(&[("nested/Fracht.toml", &manifest(""))]),
            archive(&[("Fracht.toml", "[package]\nname = \"demo\"\n")]),
        ];
        for bytes in cases {
            let error = check_as("demo", "1.2.3", &bytes).unwrap_err();
            assert!(matches!(error, UploadError::Archive(_)), "{error}");
        }
    }
}
