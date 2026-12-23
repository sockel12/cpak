//! `fracht bundle`: a directory with the programs, the shared libraries
//! they load and what packages ask to copy, which starts on a machine that
//! has none of the libraries installed.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use crate::path::RelativePath;
use crate::run_env::{BundlePiece, BundleValue, VariableName};

/// Below the directory of a profile: the bundle, written anew each time.
pub const BUNDLE_DIR: &str = "bundle";
/// Below the bundle: the programs and the shared libraries.
pub const BIN_DIR: &str = "bin";
pub const LIB_DIR: &str = "lib";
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

/// What reads the files a walk looks at: `None` for a file that is not there.
pub trait Files {
    fn read(&mut self, path: &Path) -> Option<Vec<u8>>;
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
    #[error("{0}")]
    Path(String),
    #[error("`${{env:` without a closing `}}` in {text:?}")]
    Unclosed { text: String },
    #[error("{0}")]
    Variable(String),
    #[error("in `{text}`, `${{env:{name}}}` must be followed by `/` and a path, or by nothing")]
    NotFollowedByPath { text: String, name: VariableName },
    #[error("`{text}` has more than one placeholder; it may have one, at its start")]
    SeveralPlaceholders { text: String },
    #[error("the path after `${{env:{name}}}`: {error}")]
    PathAfter { name: VariableName, error: String },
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
