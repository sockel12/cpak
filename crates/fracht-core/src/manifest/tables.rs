//! `[build]`, `[exports]` and `[[bin]]`, the tables that say how a package is built.

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};

use super::keyed::{Key, Unknown, keyed_table};
use super::profile::ProfileKind;
use crate::cmake::{CMakeVersion, OptionName};
use crate::name::{LibName, PackageName, SystemLib};
use crate::path::RelativePath;
use crate::pkg_config::ModulePattern;
use crate::placeholder::Expandable;
use crate::target::Cfg;

/// A table of the manifest that error messages name. A table that can be
/// conditional has the condition of its `[target.'cfg(…)']` table, if any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Table {
    Build(Option<Cfg>),
    BuildTest(Option<Cfg>),
    BuildCMake(Option<Cfg>),
    Exports(Option<Cfg>),
    Profile(ProfileKind),
}

impl fmt::Display for Table {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (cfg, name) = match self {
            Self::Build(cfg) => (cfg, "build"),
            Self::BuildTest(cfg) => (cfg, "build.test"),
            Self::BuildCMake(cfg) => (cfg, "build.cmake"),
            Self::Exports(cfg) => (cfg, "exports"),
            Self::Profile(kind) => return write!(f, "[profile.{}]", kind.dir_name()),
        };
        match cfg {
            Some(cfg) => write!(f, "[target.'{cfg}'.{name}]"),
            None => write!(f, "[{name}]"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BuildSystem {
    #[default]
    Native,
    Cmake,
}

/// Defines, flags and link flags: the lists that become command-line
/// arguments, one per entry. `[build.test]` has no link flags.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lists<T> {
    pub defines: Vec<T>,
    pub flags: Vec<T>,
    pub link_flags: Vec<T>,
}

impl<T> Default for Lists<T> {
    fn default() -> Self {
        Self::new()
    }
}

pub(super) const DEFINES: &str = "defines";
pub(super) const FLAGS: &str = "flags";
pub(super) const LINK_FLAGS: &str = "link-flags";

impl<T> Lists<T> {
    pub const fn new() -> Self {
        Self { defines: Vec::new(), flags: Vec::new(), link_flags: Vec::new() }
    }

    /// Every list with its key.
    pub fn named(&self) -> [(&'static str, &[T]); 3] {
        let [defines, flags] = self.for_compiling();
        [defines, flags, (LINK_FLAGS, &self.link_flags)]
    }

    /// The lists that go to the compiler, with their keys.
    pub fn for_compiling(&self) -> [(&'static str, &[T]); 2] {
        [(DEFINES, &self.defines), (FLAGS, &self.flags)]
    }

    pub fn is_empty(&self) -> bool {
        self.named().iter().all(|(_, list)| list.is_empty())
    }

    pub fn map<U>(&self, mut entry: impl FnMut(&T) -> U) -> Lists<U> {
        let mut each = |list: &[T]| list.iter().map(&mut entry).collect();
        Lists {
            defines: each(&self.defines),
            flags: each(&self.flags),
            link_flags: each(&self.link_flags),
        }
    }
}

impl<T: Clone> Lists<T> {
    /// Appends `more` list by list.
    pub fn extend(&mut self, more: &Self) {
        self.defines.extend_from_slice(&more.defines);
        self.flags.extend_from_slice(&more.flags);
        self.link_flags.extend_from_slice(&more.link_flags);
    }
}

/// How the package itself is compiled.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Build {
    pub system: BuildSystem,
    /// Source files and patterns relative to the package root.
    pub sources: Option<Vec<RelativePath>>,
    /// Patterns of sources not to compile, relative to where `sources` are.
    pub exclude: Vec<RelativePath>,
    /// Public include directories. Recipes only; native packages use `include`.
    pub include_dirs: Option<Vec<RelativePath>>,
    pub private_include_dirs: Vec<RelativePath>,
    pub lists: Lists<Expandable>,
    pub cmake: CMake,
    pub test: BuildTest,
}

/// Settings for compiling the package's own test sources only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuildTest {
    pub lists: Lists<Expandable>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct CMake {
    pub options: BTreeMap<OptionName, String>,
    pub minimum: Option<CMakeVersion>,
    /// The directory with the top-level `CMakeLists.txt`, if not the root.
    pub source_dir: Option<RelativePath>,
}

impl CMake {
    pub fn source_dir(&self) -> &str {
        self.source_dir.as_ref().map_or(".", RelativePath::as_str)
    }
}

/// A program or test program named in `[[bin]]` or `[[test]]`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgramTable {
    pub name: PackageName,
    /// Paths and patterns relative to the package root.
    pub sources: Vec<RelativePath>,
}

/// What packages depending on this one get, beyond its headers and library.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Exports {
    pub lists: Lists<Expandable>,
    pub system_libs: Vec<SystemLib>,
    /// Names of the libraries a CMake build installs, in link order.
    pub libs: Vec<LibName>,
    /// Modules of the `.pc` files that a CMake build installs, or patterns for their names, which name
    /// the libraries, defines and system libraries instead of `libs` and the keys beside it.
    pub pkg_config: Vec<ModulePattern>,
    /// Include directories below a CMake build's install prefix.
    pub include_dirs: Option<Vec<RelativePath>>,
}

keyed_table!(
    Build, "struct Build", Unknown::Field,
    {
        "system" => system,
        "sources" => sources,
        "exclude" => exclude,
        "include-dirs" => include_dirs,
        "private-include-dirs" => private_include_dirs,
        DEFINES => lists.defines,
        FLAGS => lists.flags,
        LINK_FLAGS => lists.link_flags,
        "cmake" => cmake,
        "test" => test,
    }
);
keyed_table!(
    BuildTest, "struct BuildTest", Unknown::Field,
    { DEFINES => lists.defines, FLAGS => lists.flags }
);
keyed_table!(
    Exports, "struct Exports", Unknown::Field,
    {
        DEFINES => lists.defines,
        "system-libs" => system_libs,
        FLAGS => lists.flags,
        LINK_FLAGS => lists.link_flags,
        "libs" => libs,
        "pkg-config" => pkg_config,
        "include-dirs" => include_dirs,
    }
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::testing::parse_with;

    #[test]
    fn lists_are_named_by_their_keys_and_extended_list_by_list() {
        let mut lists = Lists { defines: vec!["A"], flags: vec![], link_flags: vec!["-s"] };
        assert_eq!(
            lists.named(),
            [("defines", &["A"][..]), ("flags", &[]), ("link-flags", &["-s"])]
        );
        assert_eq!(lists.for_compiling().map(|(key, _)| key), ["defines", "flags"]);
        lists.extend(&Lists { defines: vec!["B"], flags: vec!["-f"], link_flags: vec![] });
        assert_eq!(
            lists,
            Lists { defines: vec!["A", "B"], flags: vec!["-f"], link_flags: vec!["-s"] }
        );
        assert!(!lists.is_empty() && Lists::<&str>::new().is_empty());
    }

    #[test]
    fn tables_are_named_as_they_are_written() {
        let unix: Cfg = "cfg(unix)".parse().unwrap();
        assert_eq!(Table::Build(None).to_string(), "[build]");
        assert_eq!(Table::BuildCMake(None).to_string(), "[build.cmake]");
        assert_eq!(
            Table::BuildTest(Some(unix.clone())).to_string(),
            "[target.'cfg(unix)'.build.test]"
        );
        assert_eq!(Table::Exports(Some(unix)).to_string(), "[target.'cfg(unix)'.exports]");
        assert_eq!(Table::Profile(ProfileKind::Release).to_string(), "[profile.release]");
    }

    #[test]
    fn exports_take_flags_and_link_flags_verbatim_and_in_order() {
        let manifest = parse_with(
            "[exports]\nflags = [\"-ffp-contract=off\", \"-include\", \"cfg.h\"]\n\
             link-flags = [\"-framework\", \"Cocoa\", \"-framework\", \"Cocoa\"]\n\
             system-libs = [\"dl\", \"m\", \"stdc++fs\", \"pthread\"]\n",
        )
        .unwrap();
        let exports = manifest.exports;
        assert_eq!(exports.lists.flags, ["-ffp-contract=off", "-include", "cfg.h"]);
        assert_eq!(exports.lists.link_flags, ["-framework", "Cocoa", "-framework", "Cocoa"]);
        let libs: Vec<&str> = exports.system_libs.iter().map(SystemLib::as_str).collect();
        assert_eq!(libs, ["dl", "m", "stdc++fs", "pthread"]);
        assert!(parse_with("").unwrap().exports.lists.link_flags.is_empty());
    }

    #[test]
    fn pkg_config_names_modules_of_the_install_in_both_tables_and_refuses_files_and_native_packages()
     {
        let manifest = parse_with(
            "[build]\nsystem = \"cmake\"\n[exports]\npkg-config = [\"absl_strings\", \"absl_hash\"]\n\
             [target.'cfg(unix)'.exports]\npkg-config = [\"extra\"]\n",
        )
        .unwrap();
        let modules: Vec<&str> =
            manifest.exports.pkg_config.iter().map(ModulePattern::as_str).collect();
        assert_eq!(modules, ["absl_strings", "absl_hash"]);
        let patterns = parse_with(
            "[build]\nsystem = \"cmake\"\n[exports]\npkg-config = [\"absl_*\", \"re2\", \"*\"]\n",
        )
        .unwrap();
        let entries: Vec<&str> =
            patterns.exports.pkg_config.iter().map(ModulePattern::as_str).collect();
        assert_eq!(entries, ["absl_*", "re2", "*"]);
        let error = parse_with("[exports]\npkg-config = [\"a b*\"]\n").unwrap_err().to_string();
        assert!(error.contains("`*` is the only wildcard"), "{error}");
        let error = parse_with("[exports]\npkg-config = [\"zlib.pc\"]\n").unwrap_err().to_string();
        assert!(error.contains("`zlib.pc` names the file"), "{error}");
        let error = parse_with("[exports]\npkg-config = [\"zlib\"]\n").unwrap_err().to_string();
        assert!(error.contains("`pkg-config` under [exports] has no effect"), "{error}");
        let error = parse_with("[exports]\npkg-config = \"zlib\"\n").unwrap_err().to_string();
        assert!(error.contains("invalid type: string"), "{error}");
    }

    #[test]
    fn placeholders_are_checked_in_every_list_that_takes_them_when_the_manifest_is_read() {
        let manifest = parse_with(
            "[build]\ndefines = [\"V=\\\"${version}\\\"\"]\nlink-flags = [\"-L${package-dir}/lib\"]\n\
             [exports]\nflags = [\"-include\", \"${package-dir}/cfg.h\"]\n",
        )
        .unwrap();
        assert_eq!(manifest.build.lists.defines, ["V=\"${version}\""]);
        for (table, key) in [
            ("[build]", "defines"),
            ("[build]", "flags"),
            ("[build]", "link-flags"),
            ("[build.test]", "defines"),
            ("[build.test]", "flags"),
            ("[exports]", "defines"),
            ("[exports]", "flags"),
            ("[exports]", "link-flags"),
            ("[target.'cfg(windows)'.build]", "flags"),
            ("[target.'cfg(windows)'.build.test]", "defines"),
            ("[target.'cfg(windows)'.exports]", "link-flags"),
        ] {
            let error = parse_with(&format!("{table}\n{key} = [\"ok\", \"${{nmae}}\"]\n"))
                .unwrap_err()
                .to_string();
            assert!(error.contains("line 6"), "{table} {key}: {error}");
            assert!(
                error.contains(
                    "unknown placeholder `${nmae}` in \"${nmae}\"; the placeholders are \
                     `${name}`, `${version}` and `${package-dir}`"
                ),
                "{table} {key}: {error}"
            );
        }
        let error = parse_with("[exports]\ndefines = [\"V=${version\"]\n").unwrap_err();
        assert!(error.to_string().contains("`${` without a closing `}`"), "{error}");
        let error = parse_with("[profile.dev]\nflags = [\"-x\"]\nsanitize = true\n").unwrap_err();
        assert!(error.to_string().contains("unknown field `sanitize`"), "{error}");
    }
}
