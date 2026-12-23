//! How a family of compilers is driven. The planner and everything else
//! say what they want in domain values and get the programs, arguments and
//! file names of the family back; only an implementation of
//! [`CompilerFamily`] spells a flag.
//!
//! Adding a family is a module with its implementation, a vendor in
//! [`crate::toolchain::Vendor`] and its arm in [`family_of`]; the compiler
//! then points to every other place that has to decide something for it.

pub mod gnu;

use std::path::{Path, PathBuf};

use crate::c_std::CStd;
use crate::cxx_std::CxxStandard;
use crate::libraries::Soversion;
use crate::manifest::{LinkMode, Lists, OptLevel, Profile};
use crate::pkg_config::LinkItem;
use crate::target::Os;
use crate::toolchain::{StdFlag, Toolchain, Vendor};

/// The family that drives the compilers of `vendor`.
pub fn family_of(vendor: Vendor) -> &'static dyn CompilerFamily {
    match vendor {
        Vendor::Gcc | Vendor::Clang | Vendor::AppleClang => &gnu::Gnu,
    }
}

/// What fracht needs to know of a family of compilers: how its programs
/// are run for each kind of step, and how it names their files.
pub trait CompilerFamily {
    /// The arguments that may select `standard`, the final name first and
    /// then the names of drafts, which older compilers know it by.
    fn standard_flags(&self, standard: Standard) -> Vec<String>;

    /// The object file of the source `source`, a path relative to a unit.
    fn object_file(&self, source: &str) -> String;

    /// The file name of the static library `name`.
    fn static_library(&self, name: &str) -> String;

    /// The name of the static library in the file `file`, if it is one.
    fn static_library_name<'f>(&self, file: &'f str) -> Option<&'f str>;

    /// The file of the shared library `name`, which is also what it is loaded by.
    fn shared_library(&self, name: &str, soversion: &Soversion, os: Option<Os>) -> String;

    /// The file through which users link the shared library `name` that
    /// another build system installed.
    fn linker_name(&self, name: &str, os: Option<Os>) -> String;

    /// The arguments for optimization, debug information and assertions.
    fn code_generation(&self, code: CodeGeneration) -> Vec<String>;

    /// The arguments that define the macros `defines`, each `NAME` or `NAME=value`.
    fn defines(&self, defines: &[&str]) -> Vec<String>;

    fn compile(&self, toolchain: &Toolchain, compile: &Compile<'_>) -> CompileCommand;

    /// Makes the static library `output` of `objects`.
    fn archive(&self, toolchain: &Toolchain, output: &Path, objects: &[PathBuf]) -> Invocation;

    fn link(&self, toolchain: &Toolchain, link: &Link<'_>) -> Invocation;

    /// What a user of a library links besides its own code, for another
    /// build system that links it: `libraries` by path, then the system's.
    fn link_interface(
        &self,
        libraries: &[PathBuf],
        system: &SystemLibraries<'_>,
        run_paths: &[PathBuf],
    ) -> Vec<String>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    C,
    Cxx,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standard {
    C(CStd),
    Cxx(CxxStandard),
}

/// A program with its arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    pub program: PathBuf,
    pub args: Vec<String>,
}

/// What a profile asks of the generated code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodeGeneration {
    pub opt_level: OptLevel,
    pub debug_info: bool,
    /// Whether `assert` is compiled in.
    pub assertions: bool,
}

impl CodeGeneration {
    /// Assertions stay in unoptimized code only.
    pub fn of(profile: &Profile) -> Self {
        Self {
            opt_level: profile.opt_level,
            debug_info: profile.debug,
            assertions: profile.opt_level == OptLevel::O0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Warnings {
    Shown,
    /// For code that is not the user's to fix.
    Suppressed,
}

/// A directory that headers are searched in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IncludeDir<'a> {
    /// For `#include <…>` and `#include "…"`.
    Searched(&'a Path),
    /// For `#include "…"` only.
    QuotesOnly(&'a Path),
    /// Of code that is not the user's: searched like [`Self::Searched`],
    /// after it, and without warnings for what its headers contain.
    System(&'a Path),
}

pub struct Compile<'a> {
    pub language: Language,
    /// As the family gave it when the compiler was detected.
    pub standard: Option<&'a StdFlag>,
    pub code: CodeGeneration,
    pub position_independent: bool,
    pub warnings: Warnings,
    pub include_dirs: &'a [IncludeDir<'a>],
    /// The compile flags of the system dependencies, as their `.pc` files give them.
    pub system_flags: &'a [String],
    pub defines: &'a [&'a str],
    /// Macros that stand for a C string literal holding a path, by name.
    pub path_defines: &'a [PathDefine<'a>],
    /// Whether the code uses threads, as `pthread` among the system libraries says.
    pub threads: bool,
    /// The flags of the manifests, passed on as they are written.
    pub flags: &'a [&'a str],
    pub source: &'a Path,
    pub object: &'a Path,
}

/// A macro defined as a string literal that holds `path`, however the
/// family has to write it for the path to arrive intact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathDefine<'a> {
    pub name: &'a str,
    pub path: &'a Path,
}

/// `value` as a C string literal, with the characters that would end it or
/// be read differently escaped.
pub fn c_string_literal(value: &str) -> String {
    let mut literal = String::with_capacity(value.len() + 2);
    literal.push('"');
    for c in value.chars() {
        match c {
            '\\' | '"' | '?' => {
                literal.push('\\');
                literal.push(c);
            }
            c if c.is_control() => {
                let mut buffer = [0; 4];
                for byte in c.encode_utf8(&mut buffer).bytes() {
                    literal.push_str(&format!("\\{byte:03o}"));
                }
            }
            c => literal.push(c),
        }
    }
    literal.push('"');
    literal
}

pub struct CompileCommand {
    pub invocation: Invocation,
    pub headers: HeaderReport,
}

/// How a compilation reports the headers it read, which make the object
/// stale when they change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeaderReport {
    /// A make rule in this file, written by the compiler.
    Depfile(PathBuf),
}

pub struct Link<'a> {
    pub kind: LinkKind<'a>,
    /// C links without the C++ runtime.
    pub language: Language,
    /// The objects, then the libraries that fracht built, in link order.
    pub inputs: &'a [PathBuf],
    /// The link flags of the manifests and the profile, passed on as they are written.
    pub flags: &'a [&'a str],
    pub system: SystemLibraries<'a>,
    pub run_paths: RunPaths<'a>,
    pub output: &'a Path,
}

pub enum LinkKind<'a> {
    Program {
        mode: LinkMode,
    },
    /// Has no undefined symbols of its own, unless the profile asks for a
    /// runtime, such as a sanitizer's, that only programs link.
    SharedLibrary {
        /// The file name it is loaded by.
        file_name: &'a str,
        profile: &'a Lists<String>,
    },
}

/// The libraries of the system that a link needs, after those fracht built.
pub struct SystemLibraries<'a> {
    /// Directories searched for libraries named without a path.
    pub search_dirs: &'a [PathBuf],
    /// What the `.pc` files of the system dependencies give, in link order.
    pub link: &'a [LinkItem],
    /// `system-libs` of the manifests, by name, in link order.
    pub names: &'a [&'a str],
}

/// Where a program or library finds the shared libraries it loads.
pub enum RunPaths<'a> {
    /// In these directories.
    Absolute(&'a [PathBuf]),
    /// Beside the program in a bundle. `link_dirs` are where the linker
    /// finds what the libraries need; `libraries` are named on the link
    /// line so that each is loaded as the program's own.
    Bundle { link_dirs: &'a [PathBuf], libraries: &'a [PathBuf] },
}

#[cfg(test)]
mod tests {
    use super::c_string_literal;

    #[test]
    fn a_c_string_literal_escapes_what_would_end_or_change_it() {
        assert_eq!(c_string_literal("/a b/app"), r#""/a b/app""#);
        assert_eq!(c_string_literal(r#"a"b\c"#), r#""a\"b\\c""#);
        assert_eq!(c_string_literal("a??/b"), r#""a\?\?/b""#);
        assert_eq!(c_string_literal("a\nb\tc"), r#""a\012b\011c""#);
        assert_eq!(c_string_literal("ä"), "\"ä\"");
    }
}
