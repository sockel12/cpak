//! The fixed directory layout of a native package and the rule that a package
//! includes its own headers with quotes.

use std::collections::BTreeSet;

pub const INCLUDE_DIR: &str = "include";
pub const SOURCE_DIR: &str = "src";
pub const TEST_DIR: &str = "tests";
pub const BUILD_DIR: &str = "build";
pub const REQUIRED_DIRS: [&str; 3] = [INCLUDE_DIR, SOURCE_DIR, TEST_DIR];

const CXX_EXTENSIONS: [&str; 3] = ["cpp", "cc", "cxx"];
const C_EXTENSION: &str = "c";

/// A package's files by role. Paths are relative to the package root with `/` separators.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sources {
    /// `src/main.*`; its presence makes the package build an executable.
    pub main: Option<String>,
    pub library: Vec<String>,
    pub tests: Vec<String>,
    /// Public headers, relative to `include/`.
    pub headers: BTreeSet<String>,
}

impl Sources {
    /// The files that are compiled, in no particular order.
    pub fn compiled(&self) -> impl Iterator<Item = &String> {
        self.main.iter().chain(&self.library).chain(&self.tests)
    }

    /// Takes the files that one of `patterns` matches out of what is compiled.
    pub fn exclude<P: AsRef<str>>(&mut self, patterns: &[P]) {
        let kept = |file: &String| !patterns.iter().any(|pattern| fits(pattern.as_ref(), file));
        self.main = self.main.take().filter(kept);
        self.library.retain(kept);
        self.tests.retain(kept);
    }
}

/// The first of `patterns` that matches none of `files`.
pub fn unmatched<'a, P: AsRef<str>>(patterns: &'a [P], files: &[&str]) -> Option<&'a str> {
    patterns.iter().map(AsRef::as_ref).find(|pattern| !files.iter().any(|file| fits(pattern, file)))
}

/// Whether `file` is matched by `pattern`, which is a path or contains `*`
/// and `**` as in [`select`].
fn fits(pattern: &str, file: &str) -> bool {
    let pattern: Vec<&str> = pattern.split('/').filter(|part| *part != ".").collect();
    matches(&pattern, &file.split('/').collect::<Vec<_>>())
}

pub fn is_c_source(path: &str) -> bool {
    extension(path) == Some(C_EXTENSION)
}

fn is_source(path: &str) -> bool {
    extension(path).is_some_and(|ext| ext == C_EXTENSION || CXX_EXTENSIONS.contains(&ext))
}

fn extension(path: &str) -> Option<&str> {
    path.rsplit('/').next()?.rsplit_once('.').map(|(_, extension)| extension)
}

pub fn classify(files: &[String]) -> Sources {
    let mut sources = Sources::default();
    for file in files {
        if let Some(header) = file.strip_prefix("include/") {
            sources.headers.insert(header.to_owned());
        } else if !is_source(file) {
            continue;
        } else if let Some(in_src) = file.strip_prefix("src/") {
            let is_main = CXX_EXTENSIONS.iter().any(|ext| in_src == format!("main.{ext}"));
            if is_main && sources.main.is_none() {
                sources.main = Some(file.clone());
            } else {
                sources.library.push(file.clone());
            }
        } else if file.starts_with("tests/") {
            sources.tests.push(file.clone());
        }
    }
    sources
}

pub fn is_pattern(entry: &str) -> bool {
    entry.contains('*')
}

/// The source files a recipe's `sources` name among `files`. An entry is a
/// path, or a pattern in which `*` stands for any part of one name and `**`
/// for any number of directories.
pub fn select(entries: &[String], files: &[String]) -> Vec<String> {
    let mut selected = Vec::new();
    for entry in entries {
        if is_pattern(entry) {
            let pattern: Vec<&str> = entry.split('/').collect();
            let fits = |file: &&String| {
                is_source(file) && matches(&pattern, &file.split('/').collect::<Vec<_>>())
            };
            selected.extend(files.iter().filter(fits).cloned());
        } else {
            selected.push(entry.clone());
        }
    }
    selected.sort();
    selected.dedup();
    selected
}

fn matches(pattern: &[&str], path: &[&str]) -> bool {
    match (pattern.split_first(), path.split_first()) {
        (None, None) => true,
        (Some((&"**", rest)), _) => {
            matches(rest, path) || (!path.is_empty() && matches(pattern, &path[1..]))
        }
        (Some((part, rest)), Some((name, names))) => {
            name_matches(part, name) && matches(rest, names)
        }
        _ => false,
    }
}

fn name_matches(pattern: &str, name: &str) -> bool {
    let Some((before, after)) = pattern.split_once('*') else { return pattern == name };
    let Some(rest) = name.strip_prefix(before) else { return false };
    (0..=rest.len())
        .filter(|&at| rest.is_char_boundary(at))
        .any(|at| name_matches(after, &rest[at..]))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AngleInclude {
    pub line: usize,
    pub header: String,
}

/// Finds `#include <header>` lines that name one of the package's own headers.
/// The compiler would reject them too, but only with "file not found".
pub fn angle_includes_of_own_headers(
    text: &str,
    own_headers: &BTreeSet<String>,
) -> Vec<AngleInclude> {
    text.lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let directive = line.trim_start().strip_prefix('#')?.trim_start();
            let target = directive.strip_prefix("include")?.trim_start();
            let header = target.strip_prefix('<')?.split('>').next()?;
            own_headers
                .contains(header)
                .then(|| AngleInclude { line: index + 1, header: header.to_owned() })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipe_sources_are_paths_and_patterns() {
        let files: Vec<String> =
            ["src/a.cc", "src/b.cc", "src/os/unix.cc", "src/os/win.cc", "src/a.h", "test/t.cc"]
                .map(str::to_owned)
                .to_vec();
        let select = |entries: &[&str]| {
            select(&entries.iter().map(|&entry| entry.to_owned()).collect::<Vec<_>>(), &files)
        };
        assert_eq!(select(&["src/*.cc"]), ["src/a.cc", "src/b.cc"]);
        assert_eq!(select(&["src/*"]), ["src/a.cc", "src/b.cc"], "headers are not compiled");
        assert_eq!(select(&["src/**/u*.cc", "src/a.cc"]), ["src/a.cc", "src/os/unix.cc"]);
        assert_eq!(select(&["src/**/*.cc"]).len(), 4);
        assert_eq!(select(&["gen/missing.cc"]), ["gen/missing.cc"], "a path is taken as it is");
    }

    fn files(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|path| (*path).to_owned()).collect()
    }

    #[test]
    fn files_are_sorted_into_roles() {
        let sources = classify(&files(&[
            "include/app/app.hpp",
            "src/app.cpp",
            "src/detail/util.cc",
            "src/legacy.c",
            "src/main.cpp",
            "src/notes.txt",
            "tests/app_test.cpp",
        ]));
        assert_eq!(sources.main.as_deref(), Some("src/main.cpp"));
        assert_eq!(sources.library, ["src/app.cpp", "src/detail/util.cc", "src/legacy.c"]);
        assert_eq!(sources.tests, ["tests/app_test.cpp"]);
        assert!(sources.headers.contains("app/app.hpp"));
    }

    #[test]
    fn excluded_files_are_not_compiled() {
        let mut sources = classify(&files(&[
            "src/app.cpp",
            "src/legacy/old.cpp",
            "src/legacy/older.c",
            "src/main.cpp",
            "src/os_win32.cpp",
            "tests/app_test.cpp",
            "tests/slow_test.cpp",
        ]));
        let patterns =
            ["src/legacy/**", "src/*_win32.cpp", "tests/slow_test.cpp", "./src/main.cpp"];
        let compiled: Vec<&str> = sources.compiled().map(String::as_str).collect();
        assert_eq!(unmatched(&patterns, &compiled), None);
        sources.exclude(&patterns);
        assert_eq!(sources.main, None);
        assert_eq!(sources.library, ["src/app.cpp"]);
        assert_eq!(sources.tests, ["tests/app_test.cpp"]);
    }

    #[test]
    fn pattern_that_matches_nothing_is_named() {
        let sources = classify(&files(&["src/app.cpp", "include/app/app.hpp"]));
        let compiled: Vec<&str> = sources.compiled().map(String::as_str).collect();
        let patterns = ["src/*.cpp", "src/legacy/**", "include/app/app.hpp", "src/app.cp"];
        assert_eq!(unmatched(&patterns, &compiled), Some("src/legacy/**"));
        assert_eq!(unmatched(&patterns[2..], &compiled), Some("include/app/app.hpp"));
        assert_eq!(unmatched(&patterns[3..], &compiled), Some("src/app.cp"));
    }

    #[test]
    fn main_in_a_subdirectory_is_ordinary_library_code() {
        let sources = classify(&files(&["src/tool/main.cpp"]));
        assert_eq!(sources.main, None);
        assert_eq!(sources.library, ["src/tool/main.cpp"]);
    }

    #[test]
    fn own_header_in_angle_brackets_is_found() {
        let own: BTreeSet<String> = ["app/app.hpp".to_owned()].into();
        let text = "#include <vector>\n  #  include <app/app.hpp>\n#include \"app/app.hpp\"\n// #include <app/app.hpp>\n";
        let found = angle_includes_of_own_headers(text, &own);
        assert_eq!(found, [AngleInclude { line: 2, header: "app/app.hpp".to_owned() }]);
    }
}
