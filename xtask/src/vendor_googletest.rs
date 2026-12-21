//! Turns an upstream googletest release into the `.fracht` archive that fracht
//! embeds, so that running a project's tests needs no network. There is one
//! release per minimum C++ standard, so that a project on an old standard
//! still gets a googletest it can compile.

use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Command;

use flate2::read::GzDecoder;
use fracht_core::archive::{self, Entry};
use fracht_core::brand;
use fracht_core::checksum::Sha256;

use crate::shell::{self, Result, root};

struct Release {
    version: &'static str,
    tag: &'static str,
    /// Of the tarball GitHub generates for the tag.
    sha256: &'static str,
    /// The oldest standard the release compiles with, found by compiling it.
    cxx_std: &'static str,
    defines: &'static [&'static str],
}

const RELEASES: &[Release] = &[
    Release {
        version: "1.8.1",
        tag: "release-1.8.1",
        sha256: "9bf1fe5182a604b4135edc1a425ae356c9ad15e9b23f9f12a02e80184c3a249c",
        cxx_std: "98",
        // Its own check takes a draft `-std=c++0x`, as GCC 4.4 has it, for
        // full C++11 and then uses what such a compiler lacks.
        defines: &["GTEST_LANG_CXX11=0"],
    },
    Release {
        version: "1.12.1",
        tag: "release-1.12.1",
        sha256: "81964fe578e9bd7c94dfdb09c8e4d6e6759e19967e397dbea48d1c10e45d0df2",
        cxx_std: "11",
        defines: &[],
    },
    Release {
        version: "1.16.0",
        tag: "v1.16.0",
        sha256: "78c676fc63881529bf97bf9d45948d905a66833fbfa5318ea2cd7478cb98f399",
        cxx_std: "14",
        defines: &[],
    },
    Release {
        version: "1.18.0",
        tag: "v1.18.0",
        sha256: "6e3191c1455468b3fc35a417fb565c1c5071aee1b7e7f85e30cf48a98d37d8b5",
        cxx_std: "17",
        defines: &[],
    },
];

const KEPT_DIRS: [&str; 4] =
    ["googletest/include/", "googletest/src/", "googlemock/include/", "googlemock/src/"];
const LICENSE: &str = "LICENSE";

/// `gmock_main.cc` defines a `main` that initializes googletest and
/// googlemock. The sources become one static library, so the linker leaves
/// that object out of a program that has a `main` of its own.
const SOURCES: [&str; 3] =
    ["googletest/src/gtest-all.cc", "googlemock/src/gmock-all.cc", "googlemock/src/gmock_main.cc"];

pub fn run(args: &[String]) -> Result<()> {
    let known = || RELEASES.iter().map(|release| release.version).collect::<Vec<_>>().join(", ");
    let [version] = args else {
        return Err(format!("expected one version; known versions: {}", known()).into());
    };
    let release = RELEASES
        .iter()
        .find(|release| release.version == version)
        .ok_or_else(|| format!("unknown version `{version}`; known versions: {}", known()))?;

    let tarball = fetch(release)?;
    let mut entries = select(&tarball)?;
    entries.push(Entry {
        path: brand::MANIFEST_FILE.to_owned(),
        contents: manifest(release).into_bytes(),
        executable: false,
    });
    require_complete(&entries)?;
    let packed = archive::pack(&entries)?;

    let name = format!("googletest-{}.{}", release.version, brand::ARCHIVE_EXTENSION);
    let dir = root().join("crates/fracht-ops/builtin");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join(&name), &packed)?;
    println!(
        "{name}: {} files, {} bytes, sha256 {}",
        entries.len(),
        packed.len(),
        Sha256::of(&packed)
    );
    Ok(())
}

fn fetch(release: &Release) -> Result<Vec<u8>> {
    let dir = root().join("target/vendor-googletest").join(release.tag);
    let path = dir.join("googletest.tar.gz");
    if let Some(tarball) = read_verified(&path, release) {
        return Ok(tarball);
    }

    let url =
        format!("https://github.com/google/googletest/archive/refs/tags/{}.tar.gz", release.tag);
    fs::create_dir_all(&dir)?;
    shell::run(
        Command::new("curl")
            .args(["--fail", "--silent", "--show-error", "--location", "--proto", "=https"])
            .arg("--output")
            .arg(&path)
            .arg(&url),
    )?;
    let tarball = fs::read(&path)?;
    let actual = Sha256::of(&tarball);
    println!("{url}: sha256 {actual}");
    if actual.as_str() != release.sha256 {
        fs::remove_file(&path)?;
        return Err(format!("{url} has sha256 {actual}, expected {}", release.sha256).into());
    }
    Ok(tarball)
}

fn read_verified(path: &Path, release: &Release) -> Option<Vec<u8>> {
    let tarball = fs::read(path).ok()?;
    (Sha256::of(&tarball).as_str() == release.sha256).then_some(tarball)
}

fn select(tarball: &[u8]) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for file in tar::Archive::new(GzDecoder::new(tarball)).entries()? {
        let mut file = file?;
        let upstream = file.path()?.to_string_lossy().into_owned();
        let Some(path) = kept_path(&upstream) else {
            continue;
        };
        match file.header().entry_type() {
            tar::EntryType::Regular => {}
            tar::EntryType::Directory => continue,
            _ => return Err(format!("`{upstream}` is not a regular file").into()),
        }
        let mut contents = Vec::new();
        file.read_to_end(&mut contents)?;
        entries.push(Entry { path: path.to_owned(), contents, executable: false });
    }
    Ok(entries)
}

/// The path inside the package, without the tarball's `googletest-<tag>/`
/// directory, or `None` for a file that is not needed to build.
fn kept_path(upstream: &str) -> Option<&str> {
    let (_, path) = upstream.split_once('/')?;
    let kept = path == LICENSE || KEPT_DIRS.iter().any(|dir| path.starts_with(dir));
    kept.then_some(path)
}

/// Guards against an upstream layout that the manifest no longer describes.
fn require_complete(entries: &[Entry]) -> Result<()> {
    let manifest = archive::manifest(entries)?;
    let sources = manifest.build.sources.unwrap_or_default();
    let missing = sources
        .iter()
        .map(|source| source.as_str())
        .chain([LICENSE])
        .find(|required| !entries.iter().any(|entry| entry.path == *required));
    match missing {
        Some(path) => Err(format!("the upstream tarball has no `{path}`").into()),
        None => Ok(()),
    }
}

fn manifest(release: &Release) -> String {
    let quoted = |items: &[&str]| -> Vec<String> {
        items.iter().map(|item| format!("\"{item}\"")).collect()
    };
    let sources = quoted(&SOURCES);
    let defines = match release.defines {
        [] => String::new(),
        defines => format!("defines = [{}]\n", quoted(defines).join(", ")),
    };
    format!(
        r#"[package]
name = "googletest"
version = "{version}"
cxx-std = "{cxx_std}"
license = "BSD-3-Clause"

[build]
sources = [{sources}]
include-dirs = ["googletest/include", "googlemock/include"]
private-include-dirs = ["googletest", "googlemock"]

[exports]
{defines}system-libs = ["pthread"]
"#,
        version = release.version,
        cxx_std = release.cxx_std,
        sources = sources.join(", "),
    )
}

#[cfg(test)]
mod tests {
    use flate2::Compression;
    use flate2::write::GzEncoder;

    use fracht_core::manifest::Manifest;

    use super::*;

    fn tarball(files: &[(&str, tar::EntryType)]) -> Vec<u8> {
        let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        for (path, kind) in files {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(*kind);
            header.set_size(1);
            header.set_mode(0o755);
            tar.append_data(&mut header, path, &b"x"[..]).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn every_generated_manifest_parses() {
        for release in RELEASES {
            let manifest = Manifest::parse(&manifest(release)).unwrap();
            assert_eq!(manifest.package.version.to_string(), release.version);
            assert_eq!(manifest.package.cxx_std.map(|std| std.level.year()), Some(release.cxx_std));
            assert_eq!(manifest.build.sources.unwrap(), SOURCES);
            let system_libs: Vec<&str> =
                manifest.exports.system_libs.iter().map(|lib| lib.as_str()).collect();
            assert_eq!(system_libs, ["pthread"]);
            assert_eq!(manifest.exports.lists.defines, release.defines);
        }
    }

    #[test]
    fn pinned_digests_are_well_formed() {
        for release in RELEASES {
            assert!(release.sha256.parse::<Sha256>().is_ok(), "{}", release.version);
        }
    }

    #[test]
    fn only_headers_sources_and_the_license_are_kept() {
        assert_eq!(kept_path("googletest-1.17.0/LICENSE"), Some("LICENSE"));
        assert_eq!(
            kept_path("googletest-release-1.8.1/googlemock/src/gmock-all.cc"),
            Some("googlemock/src/gmock-all.cc")
        );
        for dropped in [
            "pax_global_header",
            "googletest-1.17.0/CMakeLists.txt",
            "googletest-1.17.0/googletest/test/gtest_unittest.cc",
            "googletest-1.17.0/googletest/LICENSE",
            "googletest-1.17.0/docs/googletest/include/x.h",
        ] {
            assert_eq!(kept_path(dropped), None, "{dropped}");
        }
    }

    #[test]
    fn selection_strips_the_top_directory_and_the_executable_bit() {
        let regular = tar::EntryType::Regular;
        let upstream = tarball(&[
            ("googletest-1.0.0/googletest/src/", tar::EntryType::Directory),
            ("googletest-1.0.0/googletest/src/gtest-all.cc", regular),
            ("googletest-1.0.0/googletest/scripts/run.py", regular),
            ("googletest-1.0.0/LICENSE", regular),
        ]);
        let paths: Vec<(String, bool)> =
            select(&upstream).unwrap().into_iter().map(|e| (e.path, e.executable)).collect();
        assert_eq!(
            paths,
            [("googletest/src/gtest-all.cc".to_owned(), false), ("LICENSE".to_owned(), false)]
        );
    }

    #[test]
    fn link_among_the_kept_files_is_refused() {
        let upstream =
            tarball(&[("googletest-1.0.0/googletest/src/a.cc", tar::EntryType::Symlink)]);
        let error = select(&upstream).unwrap_err().to_string();
        assert!(error.contains("googletest/src/a.cc"), "{error}");
    }

    #[test]
    fn missing_file_is_named() {
        let entry = |path: &str, contents: String| Entry {
            path: path.to_owned(),
            contents: contents.into_bytes(),
            executable: false,
        };
        let mut entries = vec![entry(brand::MANIFEST_FILE, manifest(&RELEASES[0]))];
        entries.extend(SOURCES[1..].iter().map(|source| entry(source, String::new())));
        entries.push(entry(LICENSE, String::new()));
        let error = require_complete(&entries).unwrap_err().to_string();
        assert!(error.contains("`googletest/src/gtest-all.cc`"), "{error}");

        entries.push(entry(SOURCES[0], String::new()));
        assert!(require_complete(&entries).is_ok());
    }
}
