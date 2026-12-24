//! What fracht hands to CMake when a package is built with it: a toolchain
//! file carrying the compiler and the profile, and package files through
//! which `find_package` finds what fracht built itself.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::brand;
use crate::compiler::CompilerFamily;
use crate::cxx_std::CxxStd;
use crate::target::Os;
use crate::toolchain::{Driver, StdFlag, Toolchain};
use crate::version::Version;

pub const PROGRAM: &str = "cmake";
pub const LISTS_FILE: &str = "CMakeLists.txt";
/// Written by CMake into its build directory when it has configured a project.
pub const CACHE_FILE: &str = "CMakeCache.txt";
/// Written by CMake into its build directory when it has installed a project.
pub const INSTALL_MANIFEST: &str = "install_manifest.txt";
/// Below the install prefix: the libraries.
pub const INSTALL_LIB_DIR: &str = "lib";

const HEADER: &str = "# Written by fracht. Changes are overwritten.\n";

/// The names of the static libraries among `files`, the files below the
/// `lib/` directory of an install, that `libs` does not name.
pub fn unnamed_libraries(
    family: &dyn CompilerFamily,
    files: &[String],
    libs: &[String],
) -> Vec<String> {
    let mut unnamed: Vec<String> = files
        .iter()
        .filter_map(|file| family.static_library_name(file))
        .filter(|name| !name.contains('/') && !libs.iter().any(|l| l == name))
        .map(str::to_owned)
        .collect();
    unnamed.sort();
    unnamed
}

/// The warning about `unnamed`, the static libraries that the CMake project
/// of `package` installed and `libs` does not name.
pub fn unnamed_warning(
    family: &dyn CompilerFamily,
    package: &str,
    unnamed: &[String],
    libs: &[String],
) -> String {
    let files: Vec<String> = unnamed.iter().map(|name| family.static_library(name)).collect();
    let all: Vec<String> = libs.iter().chain(unnamed).map(|name| format!("{name:?}")).collect();
    let order = if unnamed.len() > 1 {
        "\n  the new names are sorted, which is not link order: a library goes before the \
         libraries it needs"
    } else {
        ""
    };
    format!(
        "package `{package}` installed {}, which `libs` under [exports] does not name, \
         so nothing links it\n  \
         add it to its {}: libs = [{}], in link order{order}",
        files.join(", "),
        brand::MANIFEST_FILE,
        all.join(", ")
    )
}

/// A CMake project built as shared libraries that installed an archive
/// instead of one of them, as a project does that ignores `BUILD_SHARED_LIBS`.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "package `{package}` is built as a shared library, but its CMake project installed {archive} \
     and no {shared}: it builds a static library even with BUILD_SHARED_LIBS on\n  \
     add `{package}` to `static` under [libraries], or have its CMakeLists.txt build \
     `{lib}` with add_library({lib} SHARED …) or without a type"
)]
pub struct StaticInstead {
    pub package: String,
    pub archive: String,
    pub shared: String,
    pub lib: String,
}

/// The first of `libs` of which `installed`, the files below the prefix's
/// `lib/`, has the archive but not the shared library.
pub fn static_instead(
    family: &dyn CompilerFamily,
    package: &str,
    installed: &[String],
    libs: &[String],
    os: Option<Os>,
) -> Option<StaticInstead> {
    let lib = libs.iter().find(|lib| {
        let shared = family.linker_name(lib, os);
        !installed.contains(&shared) && installed.contains(&family.static_library(lib))
    })?;
    Some(StaticInstead {
        package: package.to_owned(),
        archive: family.static_library(lib),
        shared: family.linker_name(lib, os),
        lib: lib.clone(),
    })
}

pub struct ToolchainFile<'a> {
    pub toolchain: &'a Toolchain,
    /// Whether the code is compiled position-independent, because some
    /// package of the build is a shared library.
    pub position_independent: bool,
    /// Whether the package is built as shared libraries.
    pub shared: bool,
    /// The C++ standard of the graph; without one CMake and the compiler choose.
    pub cxx_std: Option<CxxStd>,
    /// Whether the package's C++ is compiled in the GNU dialect.
    pub cxx_gnu: bool,
    /// The flag for the package's own C standard.
    pub c_std_flag: Option<&'a StdFlag>,
    /// The code generation and defines of the profile as the family spells them, then its flags.
    /// CMake puts them after `exported_flags`, unlike a native compile.
    pub flags: &'a [String],
    /// `link-flags` of the profile.
    pub link_flags: &'a [String],
    /// `exports.flags` of the package and everything it depends on, deepest first.
    pub exported_flags: &'a [String],
    /// `exports.link-flags` of the package and everything it depends on, in link order.
    pub exported_link_flags: &'a [String],
    /// Install prefixes of the dependencies. Packages are searched nowhere else.
    pub prefix_path: &'a [PathBuf],
    /// The directories of the `.pc` files of the system dependencies, for
    /// `pkg_check_modules` to find the files fracht found.
    pub pkg_config_path: &'a [PathBuf],
}

impl ToolchainFile<'_> {
    pub fn render(&self) -> String {
        let Toolchain { cxx, cc, ar, .. } = self.toolchain;
        let flags = quoted(&compile_flags(self.flags.iter()));
        let prefixes = quoted(&list(self.prefix_path.iter().map(|path| path.to_string_lossy())));
        let mut text = String::from(HEADER);
        // What fracht sets is forced, so that no `-D` of the command line
        // changes it; a default stays a cache entry an option can change.
        let mut set = |name: &str, value: &str, kind: &str| {
            let force = if set_by_fracht(name).is_some() { " FORCE" } else { "" };
            let cache =
                if kind.is_empty() { String::new() } else { format!(" CACHE {kind} \"\"{force}") };
            text.push_str(&format!("set({name} {value}{cache})\n"));
        };
        // CMake takes arguments the compiler cannot do without as further list items.
        let compiler = |driver: &Driver| {
            let args = driver.args.iter().map(|arg| format!(" {}", quoted(&list([arg]))));
            std::iter::once(quoted_path(&driver.program)).chain(args).collect::<String>()
        };
        set("CMAKE_C_COMPILER", &compiler(cc), "");
        set("CMAKE_CXX_COMPILER", &compiler(cxx), "");
        set("CMAKE_AR", &quoted_path(ar), "FILEPATH");
        if let Some(cxx_std) = self.cxx_std {
            set("CMAKE_CXX_STANDARD", cxx_std.year(), "");
            set("CMAKE_CXX_STANDARD_REQUIRED", "ON", "");
            set("CMAKE_CXX_EXTENSIONS", if self.cxx_gnu { "ON" } else { "OFF" }, "");
        }
        // CMake before 3.1 ignores the three settings above; the flag reaches every version.
        // Exported flags go into these strings and not into target properties,
        // because CMake de-duplicates those and so breaks pairs such as `-include x.h`.
        let with_std = |std: Option<&StdFlag>| {
            compile_flags(std.map(|std| &std.flag).into_iter().chain(self.exported_flags))
        };
        let cxx_std =
            if self.cxx_gnu { &self.toolchain.cxx_std_gnu } else { &self.toolchain.cxx_std };
        let cxx_flags = with_std(cxx_std.as_ref());
        if !cxx_flags.is_empty() {
            set("CMAKE_CXX_FLAGS", &quoted(&cxx_flags), "STRING");
        }
        let c_flags = with_std(self.c_std_flag);
        if !c_flags.is_empty() {
            set("CMAKE_C_FLAGS", &quoted(&c_flags), "STRING");
        }
        // Appended to every link line after the libraries, as for a native build.
        if !self.exported_link_flags.is_empty() {
            let link_flags = quoted(&shell_words(self.exported_link_flags.iter()));
            for language in ["C", "CXX"] {
                set(&format!("CMAKE_{language}_STANDARD_LIBRARIES"), &link_flags, "STRING");
            }
        }
        // The build type is always Release, because projects derive file names
        // from it (`libfmtd.a`). What the profile asks for is in these flags.
        set("CMAKE_C_FLAGS_RELEASE", &flags, "STRING");
        set("CMAKE_CXX_FLAGS_RELEASE", &flags, "STRING");
        // For what the project links itself, so that a sanitizer in the
        // profile's flags does not leave its programs unresolved.
        if !self.link_flags.is_empty() {
            let link_flags = quoted(&shell_words(self.link_flags.iter()));
            for kind in ["EXE", "SHARED", "MODULE"] {
                set(&format!("CMAKE_{kind}_LINKER_FLAGS_RELEASE"), &link_flags, "STRING");
            }
        }
        set("CMAKE_INSTALL_LIBDIR", INSTALL_LIB_DIR, "STRING");
        set("BUILD_SHARED_LIBS", if self.shared { "ON" } else { "OFF" }, "BOOL");
        if self.position_independent {
            set("CMAKE_POSITION_INDEPENDENT_CODE", "ON", "BOOL");
        }
        // The installed libraries find the shared libraries they link
        // where they were linked from, as fracht's own do.
        if self.shared {
            set("CMAKE_INSTALL_RPATH_USE_LINK_PATH", "ON", "BOOL");
        }
        set("BUILD_TESTING", "OFF", "BOOL");
        set("FETCHCONTENT_FULLY_DISCONNECTED", "ON", "BOOL");
        set("CMAKE_PREFIX_PATH", &prefixes, "");
        if !self.pkg_config_path.is_empty() {
            let dirs: Vec<String> =
                self.pkg_config_path.iter().map(|dir| dir.to_string_lossy().into_owned()).collect();
            set(
                &format!("ENV{{{}}}", crate::pkg_config::SEARCH_PATH_VARIABLE),
                &quoted(&dirs.join(":")),
                "",
            );
        }
        // Packages, libraries and headers are found among the dependencies
        // and not among what happens to be installed on the machine. The
        // modes are cache entries, so a recipe's options can relax them.
        set("CMAKE_FIND_ROOT_PATH", &prefixes, "");
        for kind in ["PACKAGE", "LIBRARY", "INCLUDE"] {
            set(&format!("CMAKE_FIND_ROOT_PATH_MODE_{kind}"), "ONLY", "STRING");
        }
        set("CMAKE_FIND_PACKAGE_PREFER_CONFIG", "ON", "BOOL");
        set("CMAKE_FIND_USE_PACKAGE_REGISTRY", "OFF", "BOOL");
        set("CMAKE_FIND_PACKAGE_NO_PACKAGE_REGISTRY", "ON", "BOOL");
        set("CMAKE_FIND_PACKAGE_NO_SYSTEM_PACKAGE_REGISTRY", "ON", "BOOL");
        set("CMAKE_EXPORT_NO_PACKAGE_REGISTRY", "ON", "BOOL");
        text
    }
}

/// The arguments with which fracht configures every CMake project. They
/// come after the options of the manifest, so that they win over them.
pub fn configure_settings(toolchain_file: &str, install_prefix: &str) -> [String; 3] {
    [
        format!("-DCMAKE_TOOLCHAIN_FILE={toolchain_file}"),
        format!("-DCMAKE_INSTALL_PREFIX={install_prefix}"),
        "-DCMAKE_BUILD_TYPE=Release".to_owned(),
    ]
}

const PROFILE_FLAGS: &str = "they hold the flags of the profile; use `defines` and `flags` under [profile.dev] or [profile.release]";
const PROFILE_LINK_FLAGS: &str = "they hold the link flags of the profile; use `link-flags` under [profile.dev] or [profile.release]";
const STANDARD: &str = "they follow `cxx-std` under [package] of the package being built";
const FLAGS: &str = "they hold the flag of the standard and the exported flags; flags for the \
                     package and its users go into `flags` under [exports]";
const LIBRARIES: &str = "they hold the exported link flags; use `link-flags` under [exports]";
const DEPENDENCIES: &str = "they name the install prefixes of the dependencies; make what the \
                            project looks for a dependency of the package";

/// What fracht sets in every CMake build, with what to use instead.
const SET_BY_FRACHT: &[(&str, &str)] = &[
    (
        "BUILD_SHARED_LIBS",
        "name the package in `shared` under [libraries] of the root package to build it as shared libraries",
    ),
    ("BUILD_TESTING", "fracht does not build or run the tests of a CMake project"),
    ("CMAKE_AR", "set AR when running fracht to choose the archiver"),
    (
        "CMAKE_BUILD_TYPE",
        "the build type is always Release, and the flags of the profile say how to compile; \
         use [profile.dev] or [profile.release]",
    ),
    ("CMAKE_CXX_COMPILER", "set CC and CXX when running fracht to choose the compiler"),
    ("CMAKE_CXX_EXTENSIONS", STANDARD),
    ("CMAKE_CXX_FLAGS", FLAGS),
    ("CMAKE_CXX_FLAGS_RELEASE", PROFILE_FLAGS),
    ("CMAKE_CXX_STANDARD", STANDARD),
    ("CMAKE_CXX_STANDARD_LIBRARIES", LIBRARIES),
    ("CMAKE_CXX_STANDARD_REQUIRED", STANDARD),
    ("CMAKE_C_COMPILER", "set CC and CXX when running fracht to choose the compiler"),
    ("CMAKE_C_FLAGS", FLAGS),
    ("CMAKE_C_FLAGS_RELEASE", PROFILE_FLAGS),
    ("CMAKE_C_STANDARD_LIBRARIES", LIBRARIES),
    ("CMAKE_EXE_LINKER_FLAGS_RELEASE", PROFILE_LINK_FLAGS),
    ("CMAKE_FIND_ROOT_PATH", DEPENDENCIES),
    (
        "CMAKE_INSTALL_LIBDIR",
        "fracht looks for the installed libraries in lib/ below the install prefix",
    ),
    (
        "CMAKE_INSTALL_PREFIX",
        "fracht installs the build into the build directory and links what it finds there",
    ),
    ("CMAKE_MODULE_LINKER_FLAGS_RELEASE", PROFILE_LINK_FLAGS),
    ("CMAKE_PREFIX_PATH", DEPENDENCIES),
    ("CMAKE_SHARED_LINKER_FLAGS_RELEASE", PROFILE_LINK_FLAGS),
    (
        "CMAKE_TOOLCHAIN_FILE",
        "fracht's toolchain file carries the compiler and the profile; \
         set CC and CXX when running fracht to choose another compiler",
    ),
    (
        "FETCHCONTENT_FULLY_DISCONNECTED",
        "a build downloads nothing; make what the project fetches a dependency of the package",
    ),
];

/// What to use instead of an option named `name`, if fracht sets it itself.
fn set_by_fracht(name: &str) -> Option<&'static str> {
    SET_BY_FRACHT.iter().find(|(owned, _)| *owned == name).map(|(_, advice)| *advice)
}

/// The name of an entry of `options` under [build.cmake]: a CMake variable
/// that fracht does not set itself.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(try_from = "String")]
pub struct OptionName(String);

impl OptionName {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Why a string cannot be a CMake option.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OptionNameError {
    #[error(
        "`{name}` is not a CMake variable name for `options`; use letters, digits, `_`, \
         `.`, `+` and `-`, starting with a letter or `_`, and no type"
    )]
    Malformed { name: String },
    #[error("`{name}` is set by fracht and cannot be an option\n  {advice}")]
    SetByFracht { name: String, advice: &'static str },
}

impl TryFrom<String> for OptionName {
    type Error = OptionNameError;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        let mut characters = name.chars();
        let first = characters.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
        if !first || !characters.all(|c| c.is_ascii_alphanumeric() || "_.+-".contains(c)) {
            return Err(OptionNameError::Malformed { name });
        }
        if let Some(advice) = set_by_fracht(&name) {
            return Err(OptionNameError::SetByFracht { name, advice });
        }
        Ok(Self(name))
    }
}

impl fmt::Display for OptionName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A package built by fracht, described so that `find_package(<name>)` in a
/// CMake project finds it as the target `<name>::<name>`.
pub struct ImportedPackage<'a> {
    pub name: &'a str,
    /// Whether `library` is a shared library.
    pub shared: bool,
    /// `None` for a package that consists of headers only.
    pub library: Option<&'a Path>,
    /// Its own include directories and those of everything it depends on.
    pub include_dirs: &'a [PathBuf],
    pub defines: &'a [String],
    /// Libraries and linker flags that must follow it on a link line.
    pub links: &'a [String],
}

impl ImportedPackage<'_> {
    /// Where the description goes below a prefix that `find_package` searches.
    pub fn path_below(prefix: &Path, name: &str) -> PathBuf {
        prefix.join("lib/cmake").join(name).join(format!("{name}-config.cmake"))
    }

    pub fn render(&self) -> String {
        let target = format!("{0}::{0}", self.name);
        let include_dirs = list(self.include_dirs.iter().map(|path| path.to_string_lossy()));
        let mut properties = Vec::new();
        if let Some(library) = self.library {
            properties.push(("IMPORTED_LOCATION", library.to_string_lossy().into_owned()));
            if self.shared {
                let file_name = library.file_name().unwrap_or_default().to_string_lossy();
                properties.push(("IMPORTED_SONAME", file_name.into_owned()));
            }
        }
        properties.push(("INTERFACE_INCLUDE_DIRECTORIES", include_dirs.clone()));
        properties.push(("INTERFACE_COMPILE_DEFINITIONS", list(self.defines.iter())));
        properties.push(("INTERFACE_LINK_LIBRARIES", list(self.links.iter())));

        let kind = match (self.library, self.shared) {
            (None, _) => "INTERFACE",
            (Some(_), false) => "STATIC",
            (Some(_), true) => "SHARED",
        };
        let mut text = format!(
            "{HEADER}if(NOT TARGET {target})\n  add_library({target} {kind} IMPORTED)\n  \
             set_target_properties({target} PROPERTIES"
        );
        for (property, value) in properties.iter().filter(|(_, value)| !value.is_empty()) {
            text.push_str(&format!("\n    {property} {}", quoted(value)));
        }
        text.push_str(")\nendif()\n");
        text.push_str(&format!("set({}_INCLUDE_DIRS {})\n", self.name, quoted(&include_dirs)));
        text.push_str(&format!("set({}_LIBRARIES {target})\n", self.name));
        text
    }
}

/// A CMake list: items separated by `;`, a `;` within an item escaped.
fn list<T: AsRef<str>>(items: impl IntoIterator<Item = T>) -> String {
    let items: Vec<String> =
        items.into_iter().map(|item| item.as_ref().replace(';', "\\;")).collect();
    items.join(";")
}

/// Arguments as CMake puts a string of flags into a command that a shell
/// runs: each one a word of its own, quoted where needed.
fn shell_words<T: AsRef<str>>(args: impl IntoIterator<Item = T>) -> String {
    let words: Vec<String> = args.into_iter().map(|arg| shell_word(arg.as_ref())).collect();
    words.join(" ")
}

fn shell_word(arg: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c);
    if !arg.is_empty() && arg.chars().all(plain) {
        return arg.to_owned();
    }
    format!("'{}'", arg.replace('\'', "'\\''"))
}

/// [`shell_words`] for the flags of a compile command, which a Makefile or
/// a Ninja file holds before the shell sees it; both read `$$` as `$`. The
/// flags of a link command reach the shell without, in both.
fn compile_flags<T: AsRef<str>>(args: impl IntoIterator<Item = T>) -> String {
    shell_words(args).replace('$', "$$")
}

fn quoted_path(path: &Path) -> String {
    quoted(&path.to_string_lossy())
}

fn quoted(text: &str) -> String {
    let mut quoted = String::from('"');
    for character in text.chars() {
        if matches!(character, '\\' | '"' | '$') {
            quoted.push('\\');
        }
        quoted.push(character);
    }
    quoted.push('"');
    quoted
}

/// A CMake version as a manifest names it: one to three numbers separated
/// by dots, such as `3.10`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct CMakeVersion {
    text: String,
    numbers: [u64; 3],
}

impl CMakeVersion {
    /// Whether `found`, the version of a cmake program, is this one or newer.
    pub fn is_met_by(&self, found: &Version) -> bool {
        [found.major, found.minor, found.patch] >= self.numbers
    }
}

/// A string that is not a CMake version.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "`{text}` is not a CMake version; write one to three numbers separated by dots, \
     such as \"3.10\""
)]
pub struct CMakeVersionError {
    pub text: String,
}

impl TryFrom<String> for CMakeVersion {
    type Error = CMakeVersionError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let parts: Vec<&str> = text.split('.').collect();
        let number = |part: &&str| {
            let digits = !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
            digits.then(|| part.parse::<u64>().ok()).flatten()
        };
        let parsed: Vec<u64> = parts.iter().filter_map(number).collect();
        if parts.len() > 3 || parsed.len() != parts.len() {
            return Err(CMakeVersionError { text });
        }
        let mut numbers = [0; 3];
        numbers[..parsed.len()].copy_from_slice(&parsed);
        Ok(Self { text, numbers })
    }
}

/// The version that the first `cmake_minimum_required` call of a top-level
/// `CMakeLists.txt` asks for: `3.15` for `VERSION 3.15...3.31`. `None` if the
/// file has no such call, or the call does not name the version as plain numbers.
pub fn minimum_required(lists: &str) -> Option<CMakeVersion> {
    let text = blanked(lists);
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    let arguments = loop {
        let at = from + lower[from..].find("cmake_minimum_required")?;
        let before = lower[..at].chars().next_back();
        let rest = lower[at + "cmake_minimum_required".len()..].trim_start();
        let is_call = before.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
        if is_call && let Some(rest) = rest.strip_prefix('(') {
            let start = text.len() - rest.len();
            break &text[start..start + rest.find(')')?];
        }
        from = at + 1;
    };
    let mut words = arguments.split_whitespace();
    words.find(|word| word.eq_ignore_ascii_case("VERSION"))?;
    let first = words.next()?;
    let minimum = first.split("...").next().unwrap_or(first);
    CMakeVersion::try_from(minimum.to_owned()).ok()
}

/// `lists` with its comments, quoted arguments and bracket arguments
/// replaced by spaces, so that what is left is commands and unquoted arguments.
fn blanked(lists: &str) -> String {
    let bytes = lists.as_bytes();
    let mut out = String::with_capacity(lists.len());
    let mut at = 0;
    let blank = |out: &mut String, text: &str| {
        out.extend(text.chars().map(|c| if c == '\n' { '\n' } else { ' ' }));
    };
    // The length of `[=*[` at `at`, if there is one.
    let bracket = |at: usize| -> Option<usize> {
        let rest = lists.get(at..)?.strip_prefix('[')?;
        let equals = rest.bytes().take_while(|byte| *byte == b'=').count();
        rest[equals..].starts_with('[').then_some(equals)
    };
    while at < bytes.len() {
        let rest = &lists[at..];
        let (skipped, end) = match bytes[at] {
            b'#' => match bracket(at + 1) {
                Some(equals) => {
                    let close = format!("]{}]", "=".repeat(equals));
                    let body = at + 1 + equals + 2;
                    (
                        true,
                        lists[body..].find(&close).map_or(lists.len(), |i| body + i + close.len()),
                    )
                }
                None => (true, rest.find('\n').map_or(lists.len(), |i| at + i)),
            },
            b'[' if bracket(at).is_some() => {
                let equals = bracket(at).unwrap_or(0);
                let close = format!("]{}]", "=".repeat(equals));
                let body = at + equals + 2;
                (true, lists[body..].find(&close).map_or(lists.len(), |i| body + i + close.len()))
            }
            b'"' => {
                let mut end = at + 1;
                while end < bytes.len() && bytes[end] != b'"' {
                    end += if bytes[end] == b'\\' { 2 } else { 1 };
                }
                (true, (end + 1).min(lists.len()))
            }
            _ => (false, at),
        };
        if skipped {
            blank(&mut out, &lists[at..end]);
            at = end;
        } else {
            let next = rest.chars().next().map_or(1, char::len_utf8);
            out.push_str(&rest[..next]);
            at += next;
        }
    }
    out
}

impl fmt::Display for CMakeVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler::gnu::Gnu;
    use crate::target::Triple;
    use crate::toolchain::{CompilerId, Vendor};

    #[test]
    fn the_minimum_is_the_first_number_of_the_first_call() {
        let minimum = |text: &str| minimum_required(text).map(|version| version.to_string());
        for (text, expected) in [
            (
                "cmake_minimum_required(VERSION 3.15...3.31)
project(x)
",
                Some("3.15"),
            ),
            ("cmake_minimum_required(VERSION 3.5)", Some("3.5")),
            ("CMAKE_MINIMUM_REQUIRED (version 2.8.12 FATAL_ERROR)", Some("2.8.12")),
            ("cmake_minimum_required(\n    VERSION 3.10\n    FATAL_ERROR\n)\n", Some("3.10")),
            ("cmake_minimum_required(FATAL_ERROR VERSION 3.1)", Some("3.1")),
            (
                "# cmake_minimum_required(VERSION 2.0)\ncmake_minimum_required(VERSION 3.7)",
                Some("3.7"),
            ),
            (
                "#[[ cmake_minimum_required(VERSION 2.0) ]] cmake_minimum_required(VERSION 3.8)",
                Some("3.8"),
            ),
            (
                "#[==[\ncmake_minimum_required(VERSION 2.0)\n]==]\ncmake_minimum_required(VERSION 3.9)",
                Some("3.9"),
            ),
            (
                "message(\"cmake_minimum_required(VERSION 2.0)\")\ncmake_minimum_required(VERSION 3.4)",
                Some("3.4"),
            ),
            ("cmake_minimum_required(VERSION 3.5) # was 2.0\n", Some("3.5")),
            (
                "cmake_minimum_required(VERSION 3.2 FATAL_ERROR)\ncmake_minimum_required(VERSION 4.0)",
                Some("3.2"),
            ),
            (
                "my_cmake_minimum_required(VERSION 2.0)\ncmake_minimum_required(VERSION 3.6)",
                Some("3.6"),
            ),
            ("cmake_minimum_required(VERSION ${VERSION})", None),
            ("cmake_minimum_required(VERSION 3.5.1.2)", None),
            ("cmake_minimum_required(VERSION)", None),
            ("cmake_minimum_required(VERSION 3.5", None),
            ("project(x)\n# nothing\n", None),
            ("cmake_minimum_required(VERSION 3.5)\n", Some("3.5")),
        ] {
            assert_eq!(minimum(text).as_deref(), expected, "{text:?}");
        }
    }

    #[test]
    fn static_libraries_that_libs_does_not_name_are_found() {
        let files = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect::<Vec<_>>();
        let installed = files(&["libz.a", "libcm.a", "cmake", "libcm.so", "lib.a", "libx/libx.a"]);
        assert_eq!(unnamed_libraries(&Gnu, &installed, &[]), ["cm", "z"]);
        assert_eq!(unnamed_libraries(&Gnu, &installed, &files(&["cm"])), ["z"]);
        assert!(unnamed_libraries(&Gnu, &installed, &files(&["z", "cm"])).is_empty());
        assert!(unnamed_libraries(&Gnu, &files(&["cmake"]), &[]).is_empty());
    }

    #[test]
    fn libraries_that_libs_does_not_name_are_named_with_the_line_that_adds_them() {
        let names = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect::<Vec<_>>();
        assert_eq!(
            unnamed_warning(&Gnu, "cm", &names(&["extra", "z"]), &names(&["cm"])),
            "package `cm` installed libextra.a, libz.a, which `libs` under [exports] does not \
             name, so nothing links it\n  \
             add it to its Fracht.toml: libs = [\"cm\", \"extra\", \"z\"], in link order\n  \
             the new names are sorted, which is not link order: a library goes before the \
             libraries it needs"
        );
        assert_eq!(
            unnamed_warning(&Gnu, "cm", &names(&["z"]), &names(&["cm"])),
            "package `cm` installed libz.a, which `libs` under [exports] does not name, so \
             nothing links it\n  \
             add it to its Fracht.toml: libs = [\"cm\", \"z\"], in link order"
        );
    }

    #[test]
    fn an_archive_without_its_shared_library_is_refused() {
        let files = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect::<Vec<_>>();
        let libs = files(&["cm", "z"]);
        let linux = Some(Os::Linux);
        let error = static_instead(&Gnu, "cm", &files(&["libcm.so", "libz.a"]), &libs, linux);
        assert_eq!(
            error.unwrap().to_string(),
            "package `cm` is built as a shared library, but its CMake project installed libz.a \
             and no libz.so: it builds a static library even with BUILD_SHARED_LIBS on\n  \
             add `cm` to `static` under [libraries], or have its CMakeLists.txt build \
             `z` with add_library(z SHARED …) or without a type"
        );
        let macos = static_instead(&Gnu, "cm", &files(&["libcm.a"]), &libs, Some(Os::Macos));
        assert_eq!(macos.map(|error| error.shared), Some("libcm.dylib".to_owned()));
        let both = files(&["libcm.so", "libcm.a", "libz.so"]);
        assert_eq!(static_instead(&Gnu, "cm", &both, &libs, linux), None);
        assert_eq!(static_instead(&Gnu, "cm", &files(&[]), &libs, linux), None);
    }

    #[test]
    fn toolchain_file_carries_compiler_standard_profile_and_prefixes() {
        let toolchain = Toolchain {
            cxx: Driver::new("/tc/g++".into()),
            cc: Driver::new("/tc/gcc".into()),
            ar: "/tc/ar".into(),
            id: CompilerId { vendor: Vendor::Gcc, version: [13, 2, 0] },
            target: Triple::new("x86_64-pc-linux-gnu".to_owned()),
            cxx_std: Some(StdFlag { flag: "-std=c++17".to_owned(), complete: true }),
            cxx_std_gnu: None,
            c_stds: Default::default(),
        };
        let text = ToolchainFile {
            toolchain: &toolchain,
            position_independent: false,
            shared: false,
            cxx_std: Some(CxxStd::Cxx17),
            cxx_gnu: false,
            c_std_flag: None,
            flags: &["-O2".to_owned(), "-DNDEBUG".to_owned()],
            link_flags: &[],
            exported_flags: &[],
            exported_link_flags: &[],
            prefix_path: &["/a/deps".into(), "/b/prefix".into()],
            pkg_config_path: &["/pc/one".into(), "/pc/two".into()],
        }
        .render();
        for line in [
            "set(CMAKE_CXX_COMPILER \"/tc/g++\")",
            "set(CMAKE_AR \"/tc/ar\" CACHE FILEPATH \"\" FORCE)",
            "set(CMAKE_CXX_STANDARD 17)",
            "set(CMAKE_CXX_FLAGS \"-std=c++17\" CACHE STRING \"\" FORCE)",
            "set(CMAKE_CXX_FLAGS_RELEASE \"-O2 -DNDEBUG\" CACHE STRING \"\" FORCE)",
            "set(CMAKE_PREFIX_PATH \"/a/deps;/b/prefix\")",
            "set(ENV{PKG_CONFIG_PATH} \"/pc/one:/pc/two\")",
            "set(BUILD_SHARED_LIBS OFF CACHE BOOL \"\" FORCE)",
        ] {
            assert!(text.contains(&format!("{line}\n")), "missing `{line}` in\n{text}");
        }
        assert!(!text.contains("CMAKE_C_FLAGS ") && !text.contains("STANDARD_LIBRARIES"), "{text}");
        assert!(!text.contains("LINKER_FLAGS"), "{text}");

        let launched = Toolchain {
            cxx: Driver { program: "/usr/bin/ccache".into(), args: vec!["g++".to_owned()] },
            ..toolchain.clone()
        };
        let text = ToolchainFile {
            toolchain: &launched,
            position_independent: false,
            shared: false,
            cxx_std: Some(CxxStd::Cxx17),
            cxx_gnu: false,
            c_std_flag: None,
            flags: &[],
            link_flags: &[],
            exported_flags: &[],
            exported_link_flags: &[],
            prefix_path: &[],
            pkg_config_path: &[],
        }
        .render();
        assert!(text.contains("set(CMAKE_CXX_COMPILER \"/usr/bin/ccache\" \"g++\")\n"), "{text}");
        assert!(!text.contains("CMAKE_POSITION_INDEPENDENT_CODE"), "{text}");

        let file = |position_independent, shared| {
            ToolchainFile {
                toolchain: &toolchain,
                position_independent,
                shared,
                cxx_std: None,
                cxx_gnu: false,
                c_std_flag: None,
                flags: &[],
                link_flags: &[],
                exported_flags: &[],
                exported_link_flags: &[],
                prefix_path: &[],
                pkg_config_path: &[],
            }
            .render()
        };
        let other_is_shared = file(true, false);
        assert!(
            other_is_shared.contains("set(CMAKE_POSITION_INDEPENDENT_CODE ON CACHE BOOL \"\")\n")
        );
        assert!(other_is_shared.contains("set(BUILD_SHARED_LIBS OFF CACHE BOOL \"\" FORCE)\n"));
        let shared = file(true, true);
        for line in [
            "set(BUILD_SHARED_LIBS ON CACHE BOOL \"\" FORCE)",
            "set(CMAKE_INSTALL_RPATH_USE_LINK_PATH ON CACHE BOOL \"\")",
        ] {
            assert!(shared.contains(&format!("{line}\n")), "missing `{line}` in\n{shared}");
        }

        let exported = ["-include", "/a/cfg.h", "-include", "/b/x.h"].map(str::to_owned);
        let link_flags = ["-framework", "Cocoa"].map(str::to_owned);
        let text = ToolchainFile {
            toolchain: &toolchain,
            position_independent: false,
            shared: false,
            cxx_std: Some(CxxStd::Cxx17),
            cxx_gnu: false,
            c_std_flag: None,
            flags: &["-O0", "-DCHECKED", "-fsanitize=address"].map(str::to_owned),
            link_flags: &["-fsanitize=address".to_owned()],
            exported_flags: &exported,
            exported_link_flags: &link_flags,
            prefix_path: &[],
            pkg_config_path: &[],
        }
        .render();
        for line in [
            "set(CMAKE_CXX_FLAGS \"-std=c++17 -include /a/cfg.h -include /b/x.h\" CACHE STRING \"\" FORCE)",
            "set(CMAKE_C_FLAGS \"-include /a/cfg.h -include /b/x.h\" CACHE STRING \"\" FORCE)",
            "set(CMAKE_C_STANDARD_LIBRARIES \"-framework Cocoa\" CACHE STRING \"\" FORCE)",
            "set(CMAKE_CXX_STANDARD_LIBRARIES \"-framework Cocoa\" CACHE STRING \"\" FORCE)",
            "set(CMAKE_CXX_FLAGS_RELEASE \"-O0 -DCHECKED -fsanitize=address\" CACHE STRING \"\" FORCE)",
            "set(CMAKE_EXE_LINKER_FLAGS_RELEASE \"-fsanitize=address\" CACHE STRING \"\" FORCE)",
            "set(CMAKE_SHARED_LINKER_FLAGS_RELEASE \"-fsanitize=address\" CACHE STRING \"\" FORCE)",
            "set(CMAKE_MODULE_LINKER_FLAGS_RELEASE \"-fsanitize=address\" CACHE STRING \"\" FORCE)",
        ] {
            assert!(text.contains(&format!("{line}\n")), "missing `{line}` in\n{text}");
        }
    }

    #[test]
    fn c_standard_goes_into_the_c_flags_and_no_cxx_standard_leaves_cmake_to_choose() {
        let toolchain = Toolchain {
            cxx: Driver::new("/tc/g++".into()),
            cc: Driver::new("/tc/gcc".into()),
            ar: "/tc/ar".into(),
            id: CompilerId { vendor: Vendor::Gcc, version: [13, 2, 0] },
            target: Triple::new("x86_64-pc-linux-gnu".to_owned()),
            cxx_std: None,
            cxx_std_gnu: None,
            c_stds: Default::default(),
        };
        let gnu99 = StdFlag { flag: "-std=gnu99".to_owned(), complete: true };
        let exported = ["-DZ".to_owned()];
        let text = ToolchainFile {
            toolchain: &toolchain,
            position_independent: false,
            shared: false,
            cxx_std: None,
            cxx_gnu: false,
            c_std_flag: Some(&gnu99),
            flags: &[],
            link_flags: &[],
            exported_flags: &exported,
            exported_link_flags: &[],
            prefix_path: &[],
            pkg_config_path: &[],
        }
        .render();
        assert!(
            text.contains("set(CMAKE_C_FLAGS \"-std=gnu99 -DZ\" CACHE STRING \"\" FORCE)\n"),
            "{text}"
        );
        assert!(text.contains("set(CMAKE_CXX_FLAGS \"-DZ\" CACHE STRING \"\" FORCE)\n"), "{text}");
        assert!(!text.contains("CMAKE_CXX_STANDARD"), "{text}");
    }

    #[test]
    fn gnu_dialect_turns_on_the_extensions_and_passes_the_gnu_flag() {
        let toolchain = Toolchain {
            cxx: Driver::new("/tc/g++".into()),
            cc: Driver::new("/tc/gcc".into()),
            ar: "/tc/ar".into(),
            id: CompilerId { vendor: Vendor::Gcc, version: [13, 2, 0] },
            target: Triple::new("x86_64-pc-linux-gnu".to_owned()),
            cxx_std: Some(StdFlag { flag: "-std=c++20".to_owned(), complete: true }),
            cxx_std_gnu: Some(StdFlag { flag: "-std=gnu++20".to_owned(), complete: true }),
            c_stds: Default::default(),
        };
        let file = |cxx_gnu| {
            ToolchainFile {
                toolchain: &toolchain,
                position_independent: false,
                shared: false,
                cxx_std: Some(CxxStd::Cxx20),
                cxx_gnu,
                c_std_flag: None,
                flags: &[],
                link_flags: &[],
                exported_flags: &[],
                exported_link_flags: &[],
                prefix_path: &[],
                pkg_config_path: &[],
            }
            .render()
        };
        let (strict, gnu) = (file(false), file(true));
        assert!(strict.contains("set(CMAKE_CXX_EXTENSIONS OFF)\n"), "{strict}");
        assert!(strict.contains("set(CMAKE_CXX_FLAGS \"-std=c++20\" CACHE STRING \"\" FORCE)\n"));
        assert!(gnu.contains("set(CMAKE_CXX_EXTENSIONS ON)\n"), "{gnu}");
        assert!(gnu.contains("set(CMAKE_CXX_FLAGS \"-std=gnu++20\" CACHE STRING \"\" FORCE)\n"));
        assert!(gnu.contains("set(CMAKE_CXX_STANDARD 20)\n"));
    }

    /// What an option may change: the defaults that keep a build hermetic.
    const DEFAULTS: [&str; 8] = [
        "CMAKE_EXPORT_NO_PACKAGE_REGISTRY",
        "CMAKE_FIND_PACKAGE_NO_PACKAGE_REGISTRY",
        "CMAKE_FIND_PACKAGE_NO_SYSTEM_PACKAGE_REGISTRY",
        "CMAKE_FIND_PACKAGE_PREFER_CONFIG",
        "CMAKE_FIND_ROOT_PATH_MODE_INCLUDE",
        "CMAKE_FIND_ROOT_PATH_MODE_LIBRARY",
        "CMAKE_FIND_ROOT_PATH_MODE_PACKAGE",
        "CMAKE_FIND_USE_PACKAGE_REGISTRY",
    ];

    #[test]
    fn everything_fracht_sets_is_forced_and_refused_as_an_option_but_the_defaults() {
        let toolchain = Toolchain {
            cxx: Driver::new("/tc/g++".into()),
            cc: Driver::new("/tc/gcc".into()),
            ar: "/tc/ar".into(),
            id: CompilerId { vendor: Vendor::Gcc, version: [13, 2, 0] },
            target: Triple::new("x86_64-pc-linux-gnu".to_owned()),
            cxx_std: Some(StdFlag { flag: "-std=c++17".to_owned(), complete: true }),
            cxx_std_gnu: None,
            c_stds: Default::default(),
        };
        let gnu99 = StdFlag { flag: "-std=gnu99".to_owned(), complete: true };
        let some = ["-x".to_owned()];
        let text = ToolchainFile {
            toolchain: &toolchain,
            position_independent: false,
            shared: false,
            cxx_std: Some(CxxStd::Cxx17),
            cxx_gnu: false,
            c_std_flag: Some(&gnu99),
            flags: &some,
            link_flags: &some,
            exported_flags: &some,
            exported_link_flags: &some,
            prefix_path: &["/p".into()],
            pkg_config_path: &[],
        }
        .render();
        let mut names = Vec::new();
        for line in text.lines().filter_map(|line| line.strip_prefix("set(")) {
            let name = line.split(' ').next().unwrap();
            let is_default = DEFAULTS.contains(&name);
            assert!(is_default || set_by_fracht(name).is_some(), "`{name}` is not refused");
            assert_eq!(
                line.ends_with(" FORCE)"),
                !is_default && line.contains(" CACHE "),
                "{line}"
            );
            names.push(name.to_owned());
        }
        for setting in configure_settings("/t.cmake", "/prefix") {
            let name = setting.strip_prefix("-D").unwrap().split('=').next().unwrap();
            assert!(set_by_fracht(name).is_some(), "`{name}` is not refused");
            names.push(name.to_owned());
        }
        for (name, _) in SET_BY_FRACHT {
            assert!(names.iter().any(|set| set == name), "fracht does not set `{name}`");
        }
        for name in DEFAULTS {
            assert!(OptionName::try_from(name.to_owned()).is_ok(), "{name}");
        }
    }

    #[test]
    fn option_names_are_variable_names_that_fracht_does_not_set() {
        let name = |text: &str| OptionName::try_from(text.to_owned());
        for good in ["FMT_DOC", "_X", "a.b-c+d", "CMAKE_POSITION_INDEPENDENT_CODE"] {
            assert_eq!(name(good).unwrap().as_str(), good);
        }
        for bad in ["", "A=B", "A:BOOL", "-DX", "1X", "A B", "A;B", "Ä"] {
            let error = name(bad).unwrap_err().to_string();
            assert!(error.starts_with(&format!("`{bad}` is not a CMake variable name")), "{error}");
        }
        let error = name("CMAKE_BUILD_TYPE").unwrap_err().to_string();
        assert!(error.starts_with("`CMAKE_BUILD_TYPE` is set by fracht and cannot be an option\n  the build type is always Release"), "{error}");
        assert!(name("cmake_build_type").is_ok());
    }

    #[test]
    fn imported_package_is_a_static_or_an_interface_target() {
        let package = ImportedPackage {
            name: "zlib",
            shared: false,
            library: Some(Path::new("/out/lib/libzlib.a")),
            include_dirs: &["/src/zlib/include".into()],
            defines: &["ZLIB_CONST".to_owned(), "M=\"a;b\"".to_owned()],
            links: &["/out/lib/libbase.a".to_owned(), "-pthread".to_owned()],
        };
        assert_eq!(
            package.render(),
            "# Written by fracht. Changes are overwritten.\n\
             if(NOT TARGET zlib::zlib)\n  \
             add_library(zlib::zlib STATIC IMPORTED)\n  \
             set_target_properties(zlib::zlib PROPERTIES\n    \
             IMPORTED_LOCATION \"/out/lib/libzlib.a\"\n    \
             INTERFACE_INCLUDE_DIRECTORIES \"/src/zlib/include\"\n    \
             INTERFACE_COMPILE_DEFINITIONS \"ZLIB_CONST;M=\\\"a\\\\;b\\\"\"\n    \
             INTERFACE_LINK_LIBRARIES \"/out/lib/libbase.a;-pthread\")\n\
             endif()\n\
             set(zlib_INCLUDE_DIRS \"/src/zlib/include\")\n\
             set(zlib_LIBRARIES zlib::zlib)\n"
        );

        let shared = ImportedPackage {
            library: Some(Path::new("/out/lib/libzlib.so.1")),
            shared: true,
            ..package
        };
        let text = shared.render();
        assert!(text.contains("add_library(zlib::zlib SHARED IMPORTED)"), "{text}");
        assert!(
            text.contains(
                "IMPORTED_LOCATION \"/out/lib/libzlib.so.1\"\n    IMPORTED_SONAME \"libzlib.so.1\"\n"
            ),
            "{text}"
        );

        let headers_only = ImportedPackage { library: None, defines: &[], links: &[], ..package };
        let text = headers_only.render();
        assert!(text.contains("add_library(zlib::zlib INTERFACE IMPORTED)"), "{text}");
        assert!(!text.contains("IMPORTED_LOCATION") && !text.contains("LINK_LIBRARIES"), "{text}");
        assert_eq!(
            ImportedPackage::path_below(Path::new("/p"), "zlib"),
            Path::new("/p/lib/cmake/zlib/zlib-config.cmake")
        );
    }

    #[test]
    fn flags_with_spaces_quotes_dollars_and_semicolons_stay_one_argument() {
        let toolchain = Toolchain {
            cxx: Driver { program: "/tc/g++".into(), args: vec!["--a;b".to_owned()] },
            cc: Driver::new("/tc/gcc".into()),
            ar: "/tc/ar".into(),
            id: CompilerId { vendor: Vendor::Gcc, version: [13, 2, 0] },
            target: Triple::new("x86_64-pc-linux-gnu".to_owned()),
            cxx_std: Some(StdFlag { flag: "-std=c++17".to_owned(), complete: true }),
            cxx_std_gnu: None,
            c_stds: Default::default(),
        };
        let text = ToolchainFile {
            toolchain: &toolchain,
            position_independent: false,
            shared: false,
            cxx_std: None,
            cxx_gnu: false,
            c_std_flag: None,
            flags: &["-O2", "-DMSG=\"a b\"", "-DD=$x", ""].map(str::to_owned),
            link_flags: &["-Wl,-rpath,/a b", "$x"].map(str::to_owned),
            exported_flags: &["-DE='q;r'".to_owned()],
            exported_link_flags: &["-L/x y".to_owned()],
            prefix_path: &["/p;q".into(), "/r".into()],
            pkg_config_path: &[],
        }
        .render();
        for line in [
            r#"set(CMAKE_CXX_COMPILER "/tc/g++" "--a\\;b")"#,
            r#"set(CMAKE_CXX_FLAGS_RELEASE "-O2 '-DMSG=\"a b\"' '-DD=\$\$x' ''" CACHE STRING "" FORCE)"#,
            r#"set(CMAKE_EXE_LINKER_FLAGS_RELEASE "'-Wl,-rpath,/a b' '\$x'" CACHE STRING "" FORCE)"#,
            r#"set(CMAKE_CXX_FLAGS "-std=c++17 '-DE='\\''q;r'\\'''" CACHE STRING "" FORCE)"#,
            r#"set(CMAKE_CXX_STANDARD_LIBRARIES "'-L/x y'" CACHE STRING "" FORCE)"#,
            r#"set(CMAKE_PREFIX_PATH "/p\\;q;/r")"#,
        ] {
            assert!(text.contains(&format!("{line}\n")), "missing `{line}` in\n{text}");
        }
    }

    #[test]
    fn shell_words_are_quoted_only_where_needed() {
        let plain = ["-O2", "-std=c++17", "-I/a/b", "-Wl,--as-needed"];
        assert_eq!(shell_words(plain), "-O2 -std=c++17 -I/a/b -Wl,--as-needed");
        let quoted = ["a b", "it's", "", "x*", "a\\b"];
        assert_eq!(shell_words(quoted), r#"'a b' 'it'\''s' '' 'x*' 'a\b'"#);
        assert_eq!(compile_flags(["$x", "a$"]), "'$$x' 'a$$'");
        assert_eq!(list(["a;b", "c"]), r"a\;b;c");
    }

    #[test]
    fn quoting_escapes_what_cmake_would_interpret() {
        assert_eq!(quoted(r#"C:\dir "x" ${y}"#), r#""C:\\dir \"x\" \${y}""#);
    }

    #[test]
    fn versions_are_parsed_and_compared_by_number() {
        let minimum = |text: &str| CMakeVersion::try_from(text.to_owned());
        let found = |text: &str| Version::parse(text).unwrap();
        assert!(minimum("3.8").unwrap().is_met_by(&found("3.28.1")));
        assert!(minimum("3.8.0").unwrap().is_met_by(&found("3.8.0")));
        assert!(minimum("3").unwrap().is_met_by(&found("3.0.0")));
        assert!(!minimum("3.0").unwrap().is_met_by(&found("2.8.12")));
        assert!(!minimum("3.28.2").unwrap().is_met_by(&found("3.28.1")));
        assert_eq!(minimum("3.10").unwrap().to_string(), "3.10");
        for wrong in ["", "3.x", "3..1", "v3.10", "3.10.1.2", "3.10-rc1", " 3.10", "+3"] {
            let error = minimum(wrong).unwrap_err().to_string();
            assert!(error.starts_with(&format!("`{wrong}` is not a CMake version")), "{error}");
        }
    }
}
