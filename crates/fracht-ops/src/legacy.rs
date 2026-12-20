//! Recognizes the cache directories that fracht 0.1 created, which carry no
//! marker. Every check asks for names and contents that only fracht
//! produces, so that the `src/` or `git/` of a C++ project never passes.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use fracht_core::brand;

use crate::fsx::{self, IoError};
use crate::home::{CACHE_MARKER, Cache};

/// What fracht 0.1 left in such a directory, and nothing else:
///
/// - `registry/`: per registry a directory holding no more than `config.json`,
///   `index/` and `archives/`, the latter only with `*.fracht` files;
/// - `src/`: directories of unpacked sources: `url/<sha256>`,
///   `upstream/<sha256>[-<16 hex digits>]`, `git/<16 hex digits>-<commit>`,
///   `builtin/googletest-<version>-<12 hex digits>`, and for each registry
///   `<registry>/<name>-<version>` with a `Fracht.toml` that names exactly
///   this package and version; any of them may also be an interrupted
///   `<name>.partial-<process id>`;
/// - `git/`: bare repositories named by 16 hex digits;
/// - `built/`: directories named `<name>-<version>-<16 hex digits>`.
///
/// A directory that is empty holds nothing to lose and counts as fracht's.
/// Links and files where a directory is expected count as foreign.
pub fn recognizes(cache: Cache, dir: &Path) -> Result<bool, IoError> {
    let Some(entries) = directories(dir)? else { return Ok(false) };
    for entry in entries {
        let Entry::Directory { name, path } = entry else { return Ok(false) };
        let known = match cache {
            Cache::Registry => is_registry_cache(&path)?,
            Cache::Sources => is_source_group(&name, &path)?,
            Cache::Git => is_hex(&name, 16) && is_bare_repository(&path),
            Cache::FormerBuilds => is_former_build(&name),
        };
        if !known {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Something in a directory that fracht 0.1 may have made.
enum Entry {
    Directory {
        name: String,
        path: PathBuf,
    },
    /// A file, a link or a name that is not UTF-8.
    Foreign,
}

/// What is in `dir`, or `None` if `dir` is not a directory.
fn directories(dir: &Path) -> Result<Option<Vec<Entry>>, IoError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error)
            if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(fsx::error("list", dir)(error)),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.map_err(fsx::error("list", dir))?;
        let name = entry.file_name().to_str().map(str::to_owned);
        if name.as_deref() == Some(CACHE_MARKER) {
            continue;
        }
        let path = entry.path();
        let is_dir = fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_dir());
        found.push(match name {
            Some(name) if is_dir => Entry::Directory { name, path },
            _ => Entry::Foreign,
        });
    }
    Ok(Some(found))
}

fn is_registry_cache(dir: &Path) -> Result<bool, IoError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => return Err(fsx::error("list", dir)(error)),
    };
    let mut any = false;
    for entry in entries {
        let entry = entry.map_err(fsx::error("list", dir))?;
        let path = entry.path();
        let known = match entry.file_name().to_str() {
            Some("config.json") => path.is_file(),
            Some("index") => path.is_dir(),
            Some("archives") => {
                let archives = fs::read_dir(&path).map_err(fsx::error("list", &path))?;
                let suffix = format!(".{}", brand::ARCHIVE_EXTENSION);
                let mut only_archives = true;
                for archive in archives {
                    let archive = archive.map_err(fsx::error("list", &path))?;
                    only_archives &= archive.path().is_file()
                        && archive.file_name().to_str().is_some_and(|name| name.ends_with(&suffix));
                }
                only_archives
            }
            _ => false,
        };
        if !known {
            return Ok(false);
        }
        any = true;
    }
    Ok(any)
}

fn is_source_group(group: &str, dir: &Path) -> Result<bool, IoError> {
    let Some(entries) = directories(dir)? else { return Ok(false) };
    for entry in entries {
        let Entry::Directory { name, path } = entry else { return Ok(false) };
        let (base, interrupted) = match name.rsplit_once(".partial-") {
            Some((base, pid)) if !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) => {
                (base.to_owned(), true)
            }
            _ => (name.clone(), false),
        };
        let known = match group {
            "url" => is_hex(&base, 64),
            "upstream" => {
                is_hex(&base, 64)
                    || base
                        .split_once('-')
                        .is_some_and(|(sha, key)| is_hex(sha, 64) && is_hex(key, 16))
            }
            "git" => base.split_once('-').is_some_and(|(key, commit)| {
                is_hex(key, 16) && (is_hex(commit, 40) || is_hex(commit, 64))
            }),
            "builtin" => base
                .rsplit_once('-')
                .is_some_and(|(id, digest)| is_hex(digest, 12) && id.starts_with("googletest-")),
            _ => interrupted || names_itself(&path, &base),
        };
        if !known {
            return Ok(false);
        }
    }
    Ok(true)
}

/// True if the directory holds a manifest of the package `<name>-<version>`.
fn names_itself(dir: &Path, id: &str) -> bool {
    let Ok(text) = fs::read_to_string(dir.join(brand::MANIFEST_FILE)) else { return false };
    let Ok(manifest) = text.parse::<toml::Table>() else { return false };
    let package = manifest.get("package").and_then(toml::Value::as_table);
    let field = |key: &str| package.and_then(|package| package.get(key)?.as_str());
    match (field("name"), field("version")) {
        (Some(name), Some(version)) => format!("{name}-{version}") == id,
        _ => false,
    }
}

fn is_bare_repository(dir: &Path) -> bool {
    dir.join("HEAD").is_file() && dir.join("objects").is_dir()
}

fn is_former_build(name: &str) -> bool {
    let Some((id, key)) = name.rsplit_once('-') else { return false };
    let versioned = id
        .match_indices('-')
        .any(|(at, _)| at > 0 && id[at + 1..].starts_with(|c: char| c.is_ascii_digit()));
    is_hex(key, 16) && versioned
}

fn is_hex(text: &str, digits: usize) -> bool {
    text.len() == digits && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let unique = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("fracht-legacy-{}-{unique}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn file(&self, path: &str, contents: &str) -> &Self {
            fsx::write(&self.0.join(path), contents).unwrap();
            self
        }

        fn dir(&self, path: &str) -> &Self {
            fs::create_dir_all(self.0.join(path)).unwrap();
            self
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const FMT: &str = "[package]\nname = \"fmt\"\nversion = \"10.2.1\"\ncxx-std = \"11\"\n";

    fn sources_of_fracht_0_1() -> Dir {
        let dir = Dir::new("src");
        dir.file("default/fmt-10.2.1/Fracht.toml", FMT)
            .file("default/fmt-10.2.1/src/fmt.cpp", "")
            .dir("default/zlib-1.3.1.partial-4711/include")
            .file(&format!("url/{}/Fracht.toml", "ab".repeat(32)), "")
            .dir(&format!("upstream/{}", "cd".repeat(32)))
            .dir(&format!("upstream/{}-0123456789abcdef", "cd".repeat(32)))
            .dir(&format!("git/0123456789abcdef-{}", "e".repeat(40)))
            .dir("builtin/googletest-1.18.0-0123456789ab");
        dir
    }

    #[test]
    fn sources_unpacked_by_fracht_0_1_are_recognized() {
        let dir = sources_of_fracht_0_1();
        assert!(recognizes(Cache::Sources, &dir.0).unwrap());
        assert!(recognizes(Cache::Sources, &Dir::new("empty").0).unwrap());
    }

    #[test]
    fn a_projects_sources_are_not_recognized() {
        for (file, contents) in [
            ("main.cpp", "int main() {}\n"),
            ("app/main.cpp", ""),
            ("libs/fmt/Fracht.toml", FMT),
            ("libs/fmt-9.0.0/Fracht.toml", FMT),
            ("url/zlib/zlib.h", ""),
            ("git/objects/pack", ""),
        ] {
            let dir = sources_of_fracht_0_1();
            dir.file(file, contents);
            assert!(!recognizes(Cache::Sources, &dir.0).unwrap(), "{file}");
        }
        assert!(!recognizes(Cache::Sources, &Dir::new("absent").0.join("src")).unwrap());
    }

    #[test]
    fn registry_caches_clones_and_former_builds_are_recognized_by_their_layout() {
        let registry = Dir::new("registry");
        registry
            .file("default/config.json", "{}")
            .file("default/index/3/f/fmt", "")
            .file("default/archives/fmt-10.2.1.fracht", "")
            .file("company/config.json", "{}");
        assert!(recognizes(Cache::Registry, &registry.0).unwrap());
        registry.file("default/archives/notes.txt", "");
        assert!(!recognizes(Cache::Registry, &registry.0).unwrap());
        assert!(!recognizes(Cache::Registry, &Dir::new("plain").dir("lib").0).unwrap());

        let git = Dir::new("git");
        git.file("0123456789abcdef/HEAD", "ref: refs/heads/main\n").dir("0123456789abcdef/objects");
        assert!(recognizes(Cache::Git, &git.0).unwrap());
        git.dir("0123456789abcdef.partial-1/objects");
        assert!(!recognizes(Cache::Git, &git.0).unwrap());

        let built = Dir::new("built");
        built.dir("fmt-10.2.1-0123456789abcdef/lib").dir("my-lib-1.0.0-rc.1-0123456789abcdef");
        assert!(recognizes(Cache::FormerBuilds, &built.0).unwrap());
        built.dir("release-0123456789abcdef");
        assert!(!recognizes(Cache::FormerBuilds, &built.0).unwrap());
    }
}
