//! `fracht bundle`: a directory with the programs, the shared libraries
//! they load and what packages ask to copy, which starts on a machine that
//! has none of the libraries installed.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use crate::macho::{Change, MacosVersion};
use crate::path::{InvalidPath, RelativePath};
use crate::run_env::{BundlePiece, BundleValue, InvalidVariableName, Origin, VariableName};

/// Below the directory of a profile: the bundle, written anew each time.
pub const BUNDLE_DIR: &str = "bundle";
/// Below the bundle: the programs and the shared libraries.
pub const BIN_DIR: &str = "bin";
pub const LIB_DIR: &str = "lib";
/// Below the bundle: the frameworks, as in `Contents/Frameworks` of an application.
pub const FRAMEWORKS_DIR: &str = "Frameworks";
/// The run path that a program in the bundle finds its libraries by.
pub const RUN_PATH: &str = "$ORIGIN/../lib";
/// The same for a program for macOS.
pub const MACOS_RUN_PATH: &str = "@executable_path/../lib";

/// A shared library that a walk from the programs found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Its name in `lib/` of the bundle: its `DT_SONAME` or the last part
    /// of its install name, or else the name it was loaded by.
    pub file_name: String,
    pub path: PathBuf,
}

/// A framework that a walk from the programs found, by the binary that is loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundFramework {
    /// `QtCore` for `QtCore.framework`.
    pub name: String,
    /// The directory below `Versions/` that holds the binary; none for a
    /// framework without versions.
    pub version: Option<String>,
    /// The directory `<name>.framework`, where it was found.
    pub dir: PathBuf,
    /// The binary, as it is called inside `dir`, links followed.
    pub path: PathBuf,
}

impl FoundFramework {
    /// The directory `<name>.framework` in the bundle.
    pub fn place_dir(&self) -> String {
        format!("{FRAMEWORKS_DIR}/{}.framework", self.name)
    }

    /// The path of the binary inside the framework directory.
    pub fn binary_in_dir(&self) -> String {
        match &self.version {
            Some(version) => format!("Versions/{version}/{}", self.name),
            None => self.name.clone(),
        }
    }

    /// The binary in the bundle.
    pub fn place(&self) -> String {
        format!("{}/{}", self.place_dir(), self.binary_in_dir())
    }

    /// Its install name in the bundle, which names it as a run path would.
    pub fn id(&self) -> String {
        format!("@rpath/{}.framework/{}", self.name, self.binary_in_dir())
    }
}

/// What reads the files a walk looks at: `None` for a file that is not there.
pub trait Files {
    fn read(&mut self, path: &Path) -> Option<Vec<u8>>;

    /// `path` with its symbolic links resolved, if the machine can say; a
    /// framework is loaded by a link such as `Versions/Current` as often as
    /// by the directory of its version.
    fn canonical(&mut self, _path: &Path) -> Option<PathBuf> {
        None
    }
}

/// Whether a name from a file can be the name of a file in a directory of
/// the bundle: one normal component, so that it cannot lead elsewhere.
pub fn is_file_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0'])
}

/// `[bundle]`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleTable {
    /// `[[bundle.copy]]`.
    #[serde(default)]
    pub copy: Vec<CopyEntry>,
    /// Variables the start scripts set.
    #[serde(default)]
    pub env: BTreeMap<VariableName, BundleValue>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CopyEntry {
    pub from: CopySource,
    pub to: BundlePath,
}

/// Where a `[[bundle.copy]]` entry copies from.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub enum CopySource {
    /// A file or directory of the package that declares the entry.
    Package(RelativePath),
    /// The directory or file a variable of the run environment names, or
    /// one below it.
    Variable { name: VariableName, below: Option<RelativePath> },
}

impl fmt::Display for CopySource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Package(path) => f.write_str(path.as_str()),
            Self::Variable { name, below: None } => write!(f, "${{env:{name}}}"),
            Self::Variable { name, below: Some(below) } => {
                write!(f, "${{env:{name}}}/{}", below.as_str())
            }
        }
    }
}

impl TryFrom<String> for CopySource {
    type Error = BundleTableError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let Some(rest) = text.strip_prefix("${env:") else {
            if text.contains("${") {
                return Err(BundleTableError::PlaceholderNotAtStart { text });
            }
            return RelativePath::try_from(text).map(Self::Package).map_err(BundleTableError::Path);
        };
        let Some((name, after)) = rest.split_once('}') else {
            return Err(BundleTableError::Unclosed { text });
        };
        let name = VariableName::try_from(name.to_owned()).map_err(BundleTableError::Variable)?;
        let below = match after {
            "" | "/" => None,
            _ => {
                let Some(below) = after.strip_prefix('/') else {
                    return Err(BundleTableError::NotFollowedByPath { text, name });
                };
                if below.contains("${") {
                    return Err(BundleTableError::SeveralPlaceholders { text });
                }
                let below = RelativePath::try_from(below.to_owned())
                    .map_err(|error| BundleTableError::PathAfter { name: name.clone(), error })?;
                Some(below)
            }
        };
        Ok(Self::Variable { name, below })
    }
}

/// A `from` or `to` of `[[bundle.copy]]` that is none.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum BundleTableError {
    #[error(
        "`{text}` has a placeholder that is not at its start; `from` is a path inside \
         the package, or starts with `${{env:NAME}}`, a variable of the run environment"
    )]
    PlaceholderNotAtStart { text: String },
    #[error(transparent)]
    Path(InvalidPath),
    #[error("`${{env:` without a closing `}}` in {text:?}")]
    Unclosed { text: String },
    #[error(transparent)]
    Variable(InvalidVariableName),
    #[error("in `{text}`, `${{env:{name}}}` must be followed by `/` and a path, or by nothing")]
    NotFollowedByPath { text: String, name: VariableName },
    #[error("`{text}` has more than one placeholder; it may have one, at its start")]
    SeveralPlaceholders { text: String },
    #[error("the path after `${{env:{name}}}`: {error}")]
    PathAfter {
        name: VariableName,
        #[source]
        error: InvalidPath,
    },
    #[error(
        "`{path}` is not a relative path with `/` separators; \
         write it relative to the bundle, such as `share/app/config`"
    )]
    NotRelative { path: String },
    #[error("`{path}` leaves the bundle through `..`")]
    LeavesBundle { path: String },
    #[error(
        "`{path}` is the bundle itself; name a file or directory inside it, such as `share/app`"
    )]
    IsBundle { path: String },
}

/// A path inside the bundle, with `/` separators.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(try_from = "String")]
pub struct BundlePath(String);

impl BundlePath {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for BundlePath {
    type Error = BundleTableError;

    fn try_from(path: String) -> Result<Self, Self::Error> {
        let parts: Vec<&str> =
            path.split('/').filter(|part| !part.is_empty() && *part != ".").collect();
        if path.starts_with('/') || path.contains('\\') {
            return Err(BundleTableError::NotRelative { path });
        }
        if parts.contains(&"..") {
            return Err(BundleTableError::LeavesBundle { path });
        }
        if parts.is_empty() {
            return Err(BundleTableError::IsBundle { path });
        }
        let joined = parts.join("/");
        Ok(Self(joined))
    }
}

/// Whether `place` names a file inside the bundle: relative, with `/`
/// between parts that are neither empty, `.` nor `..`.
pub fn is_place(place: &str) -> bool {
    place.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Where a symbolic link at `link` that points to `target` leads, if that
/// is inside `tree`; `None` if it leads out. Lexical: `..` undoes the
/// directory before it, as the links of the tree, resolved one by one, do.
pub fn link_inside(tree: &Path, link: &Path, target: &Path) -> Option<PathBuf> {
    let joined = if target.is_absolute() { target.to_owned() } else { link.parent()?.join(target) };
    let normal = normalized(&joined)?;
    let tree = normalized(tree)?;
    normal.starts_with(&tree).then_some(normal)
}

fn normalized(path: &Path) -> Option<PathBuf> {
    let mut normal = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                if !normal.pop() {
                    return None;
                }
            }
            Component::CurDir => {}
            other => normal.push(other),
        }
    }
    Some(normal)
}

/// The start script of `program`: a POSIX shell script for the root of the
/// bundle that finds the bundle wherever it was moved to, even through
/// symbolic links to the script, sets `env` and executes `bin/<program>`
/// with its arguments. No value can run code: text is single-quoted.
pub fn start_script(program: &str, env: &BTreeMap<VariableName, BundleValue>) -> String {
    let mut script = String::from(
        "#!/bin/sh\n\
         fracht_self=$0\n\
         while [ -h \"$fracht_self\" ]; do\n\
         \x20 fracht_link=$(readlink \"$fracht_self\") || exit 1\n\
         \x20 case $fracht_link in\n\
         \x20   /*) fracht_self=$fracht_link ;;\n\
         \x20   *) fracht_self=$(dirname \"$fracht_self\")/$fracht_link ;;\n\
         \x20 esac\n\
         done\n\
         fracht_bundle_dir=$(cd -P \"$(dirname \"$fracht_self\")\" && pwd) || exit 1\n",
    );
    script.push_str(&format!(
        "set -- \"$fracht_bundle_dir\"/{} \"$@\"\n",
        quoted(&format!("{BIN_DIR}/{program}"))
    ));
    if !env.is_empty() {
        // One `export` expands every value before it assigns any, so no
        // value sees another or a changed `fracht_bundle_dir`.
        script.push_str("export");
        for (name, value) in env {
            script.push_str(&format!(" \\\n  {name}={}", shell_value(value)));
        }
        script.push('\n');
    }
    script.push_str("exec \"$@\"\n");
    script
}

fn shell_value(value: &BundleValue) -> String {
    let words: Vec<String> = value
        .pieces()
        .map(|piece| match piece {
            BundlePiece::Text(text) => quoted(text),
            BundlePiece::BundleDir => "\"$fracht_bundle_dir\"".to_owned(),
        })
        .collect();
    if words.is_empty() { "''".to_owned() } else { words.concat() }
}

/// The variable that the loader searches before any run path of a library.
pub const LIBRARY_PATH: &str = "LD_LIBRARY_PATH";
/// The same on macOS, where it is searched for the last part of every install name.
pub const MACOS_LIBRARY_PATH: &str = "DYLD_LIBRARY_PATH";

/// Where the libraries of a bundle are looked for: the run paths the
/// programs are linked with, then `library_path`, the library path of the
/// run environment without what fracht's own environment adds to it, as
/// its scripts set it in a known environment. Relative and system
/// directories are left out.
pub fn library_dirs(
    run_paths: &[PathBuf],
    library_path: Option<&str>,
    is_system_dir: &dyn Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    let mut dirs = run_paths.to_vec();
    for entry in library_path.into_iter().flat_map(|value| value.split(':')) {
        let dir = PathBuf::from(entry);
        if entry.is_empty() || !dir.is_absolute() || is_system_dir(&dir) || dirs.contains(&dir) {
            continue;
        }
        dirs.push(dir);
    }
    dirs
}

/// What the status line says a bundle holds.
pub fn contents(
    programs: usize,
    libraries: usize,
    frameworks: usize,
    copied: usize,
    scripts: bool,
) -> String {
    let count =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut parts = vec![
        count(programs, "program", "programs"),
        count(libraries, "shared library", "shared libraries"),
    ];
    if frameworks > 0 {
        parts.push(count(frameworks, "framework", "frameworks"));
    }
    if copied > 0 {
        parts.push(count(copied, "copied file", "copied files"));
    }
    if scripts {
        parts.push(count(programs, "start script", "start scripts"));
    }
    parts.join(", ")
}

/// The newest of the oldest macOS versions the files of a bundle start on,
/// with the first file by place that needs it.
pub fn oldest_macos(changes: &BTreeMap<String, Change>) -> Option<(MacosVersion, String)> {
    let mut oldest: Option<(MacosVersion, String)> = None;
    for (place, change) in changes {
        if let Some(version) = change.min_macos
            && oldest.as_ref().is_none_or(|(known, _)| version > *known)
        {
            oldest = Some((version, place.clone()));
        }
    }
    oldest
}

/// The note on the libraries the bundle leaves to the machine it runs on:
/// `system`, and `absent`, those loaded only if they are there, which were
/// not here either. `oldest` is what [`oldest_macos`] says, for macOS.
pub fn left_to_the_machine(
    system: &BTreeSet<String>,
    absent: &BTreeSet<String>,
    macos: bool,
    oldest: Option<&(MacosVersion, String)>,
) -> Option<String> {
    if system.is_empty() && absent.is_empty() {
        return None;
    }
    let names: Vec<&str> = system.union(absent).map(String::as_str).collect();
    let mut why = match oldest {
        _ if !macos => "they belong to the system; build the bundle on the oldest system it \
                        must run on, since a program built against a newer glibc does not \
                        start on an older one"
            .to_owned(),
        Some((version, place)) => format!(
            "they belong to macOS; the bundle starts on macOS {version} and later, which \
             {place} was built for (-mmacosx-version-min)"
        ),
        None => "they belong to macOS".to_owned(),
    };
    if !absent.is_empty() {
        let names: Vec<&str> = absent.iter().map(String::as_str).collect();
        let (is, it) = if names.len() == 1 { ("is", "it") } else { ("are", "they") };
        why.push_str(&format!(
            "; {} {is} loaded only if {it} {is} there, and {it} {is} not here either",
            names.join(", ")
        ));
    }
    Some(format!(
        "the bundle leaves these libraries to the machine it runs on: {}\n  {why}",
        names.join(", ")
    ))
}

/// The note on `names`, the libraries in `lib/` that only copied files
/// load, unless the start scripts set [`LIBRARY_PATH`] in `env`, or the
/// bundle is for macOS, where a library is found by its install name.
pub fn loaded_by_copies_only(
    names: &[&str],
    env: &BTreeMap<VariableName, BundleValue>,
    macos: bool,
) -> Option<String> {
    if macos || names.is_empty() || env.keys().any(|name| name.as_str() == LIBRARY_PATH) {
        return None;
    }
    Some(format!(
        "lib/ holds libraries that only copied files load: {}\n  \
         a library loaded later, such as a plugin, finds them only through LD_LIBRARY_PATH; \
         set it under [bundle.env]: LD_LIBRARY_PATH = \"${{bundle-dir}}/lib\"",
        names.join(", ")
    ))
}

/// The note on `missing`, what [`crate::run_env::not_bundled`] says.
pub fn not_bundled(missing: &[(String, Origin)]) -> Option<String> {
    if missing.is_empty() {
        return None;
    }
    let lines: Vec<String> = missing
        .iter()
        .map(|(name, origin)| match origin {
            Origin::Declared(package) => {
                format!("  {name}, from [run.env] of package `{package}`\n")
            }
            Origin::Generated => format!("  {name}, from the run environment of [conan]\n"),
        })
        .collect();
    Some(format!(
        "`fracht run` gives the programs variables that the bundle does not set:\n{}  \
         if a program needs one, copy what it names with [[bundle.copy]] and set it under [bundle.env]",
        lines.concat()
    ))
}

/// The note on `from` of `package`, which copies from `source`, the first
/// of the several directories its variable names.
pub fn several_dirs(package: &str, from: &CopySource, source: &Path) -> String {
    let variable = match from {
        CopySource::Variable { name, .. } => name.to_string(),
        CopySource::Package(path) => path.as_str().to_owned(),
    };
    format!(
        "`{variable}` names several directories; [[bundle.copy]] of package `{package}` copies \
         `{from}` from the first, {}",
        source.display()
    )
}

/// The note on a symbolic link of `framework`, at `link` below its
/// directory, that is not copied: it points to `target`, which is not
/// inside the part of the framework that the bundle holds.
pub fn framework_link_left_out(framework: &str, link: &str, target: &str) -> String {
    format!(
        "the framework {framework} has a symbolic link that fracht does not copy: \
         {link} -> {target}\n  \
         a link is copied only if it points to something inside the copied part of the \
         framework, its binary and its `Resources`"
    )
}

/// `text` in single quotes, each `'` in it as `'\''`.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_in_the_bundle_stays_inside_it() {
        for place in ["lib/libz.so.1", "bin/app", "app", "share/a b/c.conf"] {
            assert!(is_place(place), "{place}");
        }
        for place in
            ["lib/../../escaped", "/etc/passwd", "lib//x", "", "lib/", "./lib", "..", "lib/."]
        {
            assert!(!is_place(place), "{place}");
        }
    }
    use crate::manifest::testing::parse_with;

    fn source(text: &str) -> Result<CopySource, BundleTableError> {
        CopySource::try_from(text.to_owned())
    }

    #[test]
    fn the_status_line_counts_what_the_bundle_holds() {
        assert_eq!(contents(1, 0, 0, 0, false), "1 program, 0 shared libraries");
        assert_eq!(
            contents(2, 1, 0, 3, true),
            "2 programs, 1 shared library, 3 copied files, 2 start scripts"
        );
        assert_eq!(contents(1, 2, 0, 1, false), "1 program, 2 shared libraries, 1 copied file");
        assert_eq!(contents(1, 1, 3, 0, false), "1 program, 1 shared library, 3 frameworks");
        assert_eq!(contents(1, 0, 1, 0, false), "1 program, 0 shared libraries, 1 framework");
    }

    #[test]
    fn a_framework_has_its_places_in_the_bundle() {
        let versioned = FoundFramework {
            name: "QtCore".into(),
            version: Some("A".into()),
            dir: "/opt/qt/lib/QtCore.framework".into(),
            path: "/opt/qt/lib/QtCore.framework/Versions/A/QtCore".into(),
        };
        assert_eq!(versioned.place_dir(), "Frameworks/QtCore.framework");
        assert_eq!(versioned.place(), "Frameworks/QtCore.framework/Versions/A/QtCore");
        assert_eq!(versioned.id(), "@rpath/QtCore.framework/Versions/A/QtCore");
        let shallow = FoundFramework { version: None, ..versioned };
        assert_eq!(shallow.place(), "Frameworks/QtCore.framework/QtCore");
        assert_eq!(shallow.id(), "@rpath/QtCore.framework/QtCore");
    }

    #[test]
    fn the_newest_minimum_of_macos_is_the_oldest_the_bundle_starts_on() {
        let change = |min_macos| Change { edits: Vec::new(), min_macos };
        let changes = BTreeMap::from([
            ("bin/app".to_owned(), change(Some(MacosVersion(0x000b_0000)))),
            ("lib/a.dylib".to_owned(), change(Some(MacosVersion(0x000d_0000)))),
            ("lib/b.dylib".to_owned(), change(Some(MacosVersion(0x000d_0000)))),
            ("lib/c.dylib".to_owned(), change(None)),
        ]);
        assert_eq!(
            oldest_macos(&changes),
            Some((MacosVersion(0x000d_0000), "lib/a.dylib".to_owned()))
        );
        assert_eq!(oldest_macos(&BTreeMap::new()), None);
    }

    #[test]
    fn the_libraries_left_to_the_machine_are_named_with_why() {
        let set = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect();
        let (none, libc) = (BTreeSet::new(), set(&["libc.so.6"]));
        assert_eq!(left_to_the_machine(&none, &none, false, None), None);
        assert_eq!(
            left_to_the_machine(&libc, &none, false, None).unwrap(),
            "the bundle leaves these libraries to the machine it runs on: libc.so.6\n  \
             they belong to the system; build the bundle on the oldest system it must run on, \
             since a program built against a newer glibc does not start on an older one"
        );
        let oldest = (MacosVersion(0x000d_0000), "bin/app".to_owned());
        let system = set(&["libSystem.B.dylib"]);
        let absent = set(&["libweak.dylib"]);
        assert_eq!(
            left_to_the_machine(&system, &absent, true, Some(&oldest)).unwrap(),
            "the bundle leaves these libraries to the machine it runs on: libSystem.B.dylib, \
             libweak.dylib\n  they belong to macOS; the bundle starts on macOS 13.0 and later, \
             which bin/app was built for (-mmacosx-version-min); libweak.dylib is loaded only if \
             it is there, and it is not here either"
        );
        let two = set(&["libweak.dylib", "libz.dylib"]);
        let note = left_to_the_machine(&none, &two, true, None).unwrap();
        assert!(
            note.ends_with(
                "they belong to macOS; libweak.dylib, libz.dylib are loaded only if they are \
                 there, and they are not here either"
            ),
            "{note}"
        );
    }

    #[test]
    fn libraries_only_copied_files_load_need_the_library_path_outside_macos() {
        let none = BTreeMap::new();
        assert_eq!(
            loaded_by_copies_only(&["libplugin.so"], &none, false).unwrap(),
            "lib/ holds libraries that only copied files load: libplugin.so\n  \
             a library loaded later, such as a plugin, finds them only through LD_LIBRARY_PATH; \
             set it under [bundle.env]: LD_LIBRARY_PATH = \"${bundle-dir}/lib\""
        );
        assert_eq!(loaded_by_copies_only(&["libplugin.so"], &none, true), None);
        assert_eq!(loaded_by_copies_only(&[], &none, false), None);
        let value = BundleValue::try_from("${bundle-dir}/lib".to_owned()).unwrap();
        let set =
            BTreeMap::from([(VariableName::try_from(LIBRARY_PATH.to_owned()).unwrap(), value)]);
        assert_eq!(loaded_by_copies_only(&["libplugin.so"], &set, false), None);
    }

    #[test]
    fn variables_the_bundle_does_not_set_are_listed_with_where_they_come_from() {
        assert_eq!(not_bundled(&[]), None);
        let missing = [
            ("APP_MODE".to_owned(), Origin::Declared("app".to_owned())),
            ("QT_PLUGIN_PATH".to_owned(), Origin::Generated),
        ];
        assert_eq!(
            not_bundled(&missing).unwrap(),
            "`fracht run` gives the programs variables that the bundle does not set:\n  \
             APP_MODE, from [run.env] of package `app`\n  \
             QT_PLUGIN_PATH, from the run environment of [conan]\n  \
             if a program needs one, copy what it names with [[bundle.copy]] and set it under [bundle.env]"
        );
    }

    #[test]
    fn a_variable_with_several_directories_copies_from_the_first() {
        let from = source("${env:QT_PLUGIN_PATH}/platforms").unwrap();
        assert_eq!(
            several_dirs("app", &from, Path::new("/qt/plugins/platforms")),
            "`QT_PLUGIN_PATH` names several directories; [[bundle.copy]] of package `app` copies \
             `${env:QT_PLUGIN_PATH}/platforms` from the first, /qt/plugins/platforms"
        );
    }

    #[test]
    fn libraries_are_looked_for_in_the_run_paths_then_in_the_library_path_of_the_run_environment() {
        let system = |dir: &Path| dir == Path::new("/usr/lib");
        let run_paths = [PathBuf::from("/conan/a/lib")];
        let dirs = library_dirs(
            &run_paths,
            Some("/conan/b/lib::/conan/a/lib:rel/lib:/usr/lib:/conan/c/lib"),
            &system,
        );
        let expected = ["/conan/a/lib", "/conan/b/lib", "/conan/c/lib"].map(PathBuf::from);
        assert_eq!(dirs, expected);
        assert_eq!(library_dirs(&run_paths, None, &system), run_paths);
    }

    #[test]
    fn the_edges_of_a_placeholder_in_from_keep_their_results() {
        let variable = |name: &str, below: Option<&str>| CopySource::Variable {
            name: VariableName::try_from(name.to_owned()).unwrap(),
            below: below.map(|below| RelativePath::try_from(below.to_owned()).unwrap()),
        };
        assert_eq!(source("${env:A}/b/c").unwrap(), variable("A", Some("b/c")));
        assert_eq!(source("${env:A}/").unwrap(), variable("A", None));
        for (text, problem) in [
            ("${env:}", "`` is not the name of an environment variable"),
            ("${env:A:B}", "`A:B` is not the name of an environment variable"),
            ("${env:A}x", "in `${env:A}x`, `${env:A}` must be followed by `/`"),
            ("${env:A}/x$${y", "`${env:A}/x$${y` has more than one placeholder"),
            ("$${env:A}", "`$${env:A}` has a placeholder that is not at its start"),
            ("x${env:A}", "`x${env:A}` has a placeholder that is not at its start"),
            ("a/${x", "`a/${x` has a placeholder that is not at its start"),
            ("${env}", "`${env}` has a placeholder that is not at its start"),
            ("${env:A}/${x", "`${env:A}/${x` has more than one placeholder"),
            ("${env:A}/${env:B}/c", "has more than one placeholder"),
            ("${env:A", "`${env:` without a closing `}` in \"${env:A\""),
        ] {
            let error = source(text).unwrap_err().to_string();
            assert!(error.contains(problem), "{text}: {error}");
        }
    }

    #[test]
    fn a_copy_comes_from_the_package_or_from_a_variable_of_the_run_environment() {
        let manifest = parse_with(
            "[[bundle.copy]]\nfrom = \"config\"\nto = \"share/app/config/\"\n\
             [[bundle.copy]]\nfrom = \"${env:QT_PLUGIN_PATH}/platforms\"\nto = \"./plugins//platforms\"\n\
             [bundle.env]\nQT_PLUGIN_PATH = \"${bundle-dir}/plugins\"\n",
        )
        .unwrap();
        let copy = &manifest.bundle.copy;
        assert_eq!(
            copy[0].from,
            CopySource::Package(RelativePath::try_from("config".to_owned()).unwrap())
        );
        assert_eq!(copy[0].to.as_str(), "share/app/config");
        assert_eq!(copy[1].from.to_string(), "${env:QT_PLUGIN_PATH}/platforms");
        assert_eq!(copy[1].to.as_str(), "plugins/platforms");
        assert_eq!(source("${env:X}").unwrap().to_string(), "${env:X}");
        assert_eq!(source("${env:X}/").unwrap().to_string(), "${env:X}");

        for (text, problem) in [
            ("../x", "leaves the package through `..`"),
            ("/etc", "is not a relative path"),
            ("a/${env:X}", "has a placeholder that is not at its start"),
            ("${env:X", "without a closing `}`"),
            ("${env:1X}", "is not the name of an environment variable"),
            ("${env:X}y", "must be followed by `/` and a path, or by nothing"),
            ("${env:X}/../y", "the path after `${env:X}`: `../y` leaves the package"),
            ("${env:X}/${env:Y}", "has more than one placeholder"),
            ("${HOME}/x", "has a placeholder that is not at its start"),
        ] {
            let error = source(text).unwrap_err().to_string();
            assert!(error.contains(problem), "{text}: {error}");
        }
        for (to, problem) in [
            ("../x", "leaves the bundle through `..`"),
            ("a/../../x", "leaves the bundle"),
            ("/opt/x", "is not a relative path"),
            (".", "is the bundle itself"),
            ("", "is the bundle itself"),
        ] {
            let error = BundlePath::try_from(to.to_owned()).unwrap_err().to_string();
            assert!(error.contains(problem), "{to}: {error}");
        }
        let error = parse_with("[[bundle.copy]]\nfrom = \"x\"\n").unwrap_err().to_string();
        assert!(error.contains("missing field `to`"), "{error}");
        let error =
            parse_with("[[bundle.copy]]\nfrom = \"x\"\nto = \"y\"\nmode = 1\n").unwrap_err();
        assert!(error.to_string().contains("unknown field `mode`"), "{error}");
    }

    #[test]
    fn links_inside_the_tree_are_followed_and_others_are_not() {
        let tree = Path::new("/c/qt/plugins");
        let link = Path::new("/c/qt/plugins/platforms/libqxcb.so");
        assert_eq!(
            link_inside(tree, link, Path::new("libqxcb.so.6")),
            Some("/c/qt/plugins/platforms/libqxcb.so.6".into())
        );
        assert_eq!(link_inside(tree, link, Path::new("../x/y")), Some("/c/qt/plugins/x/y".into()));
        assert_eq!(link_inside(tree, link, Path::new("../../lib/libQt.so")), None);
        assert_eq!(
            link_inside(tree, link, Path::new("/c/qt/plugins/z")),
            Some("/c/qt/plugins/z".into())
        );
        assert_eq!(link_inside(tree, link, Path::new("/etc/passwd")), None);
        assert_eq!(link_inside(tree, link, Path::new("../../../../../../x")), None);
    }

    #[test]
    fn the_start_script_quotes_every_value() {
        let value = |text: &str| BundleValue::try_from(text.to_owned()).unwrap();
        let env: BTreeMap<VariableName, BundleValue> = [
            ("OUR", value("${bundle-dir}/share/our module")),
            ("TRICK", value("'$(rm -rf /)'`x`\"$HOME\";${bundle-dir}")),
            ("EMPTY", value("")),
        ]
        .into_iter()
        .map(|(name, value)| (VariableName::try_from(name.to_owned()).unwrap(), value))
        .collect();
        let script = start_script("it's", &env);
        assert!(script.starts_with("#!/bin/sh\n"), "{script}");
        assert!(
            script.contains("set -- \"$fracht_bundle_dir\"/'bin/it'\\''s' \"$@\"\n"),
            "{script}"
        );
        assert!(
            script.ends_with(
                "export \\\n  EMPTY='' \\\n  OUR=\"$fracht_bundle_dir\"'/share/our module' \\\n  \
                 TRICK=''\\''$(rm -rf /)'\\''`x`\"$HOME\";'\"$fracht_bundle_dir\"\nexec \"$@\"\n"
            ),
            "{script}"
        );
        let plain = start_script("app", &BTreeMap::new());
        assert!(!plain.contains("export") && plain.ends_with("'bin/app' \"$@\"\nexec \"$@\"\n"));
    }
}
