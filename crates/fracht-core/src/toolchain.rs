//! What fracht knows about the compiler it drives.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use crate::c_std::CStd;
use crate::compiler::{self, CompilerFamily};
use crate::target::Triple;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    Gcc,
    Clang,
    AppleClang,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompilerId {
    pub vendor: Vendor,
    pub version: [u32; 3],
}

impl fmt::Display for CompilerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let vendor = match self.vendor {
            Vendor::Gcc => "GCC",
            Vendor::Clang => "Clang",
            Vendor::AppleClang => "Apple Clang",
        };
        let [major, minor, patch] = self.version;
        write!(f, "{vendor} {major}.{minor}.{patch}")
    }
}

/// Input for the compiler's preprocessor. Macros the compiler defines come
/// back as numbers; the others come back unchanged. This identifies the
/// compiler without parsing `--version` text, which vendors and distributions
/// format freely.
pub const PROBE: &str = "\
fracht_clang __clang_major__ __clang_minor__ __clang_patchlevel__
fracht_gnuc __GNUC__ __GNUC_MINOR__ __GNUC_PATCHLEVEL__
fracht_apple __apple_build_version__
";

pub fn identify(preprocessed_probe: &str) -> Option<CompilerId> {
    let numbers = |key: &str| -> Option<Vec<u32>> {
        let line = preprocessed_probe.lines().find_map(|line| line.trim().strip_prefix(key))?;
        line.split_whitespace().map(|word| word.parse().ok()).collect()
    };
    let version = |numbers: Vec<u32>| <[u32; 3]>::try_from(numbers).ok();

    // Clang also defines the GCC macros, so it is checked first.
    if let Some(version) = numbers("fracht_clang").and_then(version) {
        let apple = numbers("fracht_apple").is_some_and(|build| !build.is_empty());
        let vendor = if apple { Vendor::AppleClang } else { Vendor::Clang };
        return Some(CompilerId { vendor, version });
    }
    let version = numbers("fracht_gnuc").and_then(version)?;
    Some(CompilerId { vendor: Vendor::Gcc, version })
}

/// A compiler as `CXX` or `CC` name it: a program, and arguments that come
/// before everything fracht adds, as in `ccache g++` or `clang++ -stdlib=libc++`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Driver {
    pub program: PathBuf,
    pub args: Vec<String>,
}

impl Driver {
    pub fn new(program: PathBuf) -> Self {
        Self { program, args: Vec::new() }
    }

    /// A value that `find` resolves as a whole names the program, even with
    /// spaces in its path. Otherwise the first word is the program and the
    /// others are its arguments. The error is the word that was not found.
    pub fn parse(
        value: &str,
        find: impl Fn(&str) -> Option<PathBuf>,
    ) -> Result<Self, DriverNotFound> {
        if let Some(program) = find(value) {
            return Ok(Self::new(program));
        }
        let mut words = value.split_whitespace();
        let first = words.next().unwrap_or_default();
        let args: Vec<String> = words.map(str::to_owned).collect();
        match find(first) {
            Some(program) if !args.is_empty() => Ok(Self { program, args }),
            _ => Err(DriverNotFound { word: first.to_owned() }),
        }
    }
}

/// The word of a `CXX` or `CC` value that names no program.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{word}")]
pub struct DriverNotFound {
    pub word: String,
}

impl fmt::Display for Driver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.program.display())?;
        self.args.iter().try_for_each(|arg| write!(f, " {arg}"))
    }
}

/// How a compiler is asked for a standard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StdFlag {
    /// The complete flag, as the compiler family spells it, e.g. `-std=c++17`.
    pub flag: String,
    /// False if the compiler only knows the standard under its draft name,
    /// which means its support is partial.
    pub complete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toolchain {
    pub cxx: Driver,
    pub cc: Driver,
    pub ar: PathBuf,
    pub id: CompilerId,
    pub target: Triple,
    /// The C++ standard of the whole graph; `None` if the root package sets none.
    pub cxx_std: Option<StdFlag>,
    /// The same level in the GNU dialect, if a package asks for it.
    pub cxx_std_gnu: Option<StdFlag>,
    /// The C standards the packages ask for, each package its own.
    pub c_stds: BTreeMap<CStd, StdFlag>,
}

impl Toolchain {
    pub fn family(&self) -> &'static dyn CompilerFamily {
        compiler::family_of(self.id.vendor)
    }

    /// The C compiler for C, the C++ compiler for anything else.
    pub fn driver(&self, c: bool) -> &Driver {
        if c { &self.cc } else { &self.cxx }
    }

    /// Changes whenever objects built earlier may no longer be compatible.
    pub fn identity(&self) -> String {
        let cxx = self.cxx.program.display();
        let std_flag = self.cxx_std.as_ref().map_or("", |std| std.flag.as_str());
        let mut identity = format!("{} {} {cxx} {std_flag}", self.id, self.target);
        for arg in self.cxx.args.iter().chain(&self.cc.args) {
            identity.push(' ');
            identity.push_str(arg);
        }
        identity
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn driver_is_the_whole_value_if_that_exists_and_else_its_first_word() {
        let find = |name: &str| {
            ["/opt/my tools/g++", "ccache", "clang++"]
                .contains(&name)
                .then(|| PathBuf::from(format!("/bin/{name}")))
        };
        let parsed = |value| Driver::parse(value, find).map(|driver| driver.to_string());
        assert_eq!(parsed("/opt/my tools/g++").as_deref(), Ok("/bin//opt/my tools/g++"));
        assert_eq!(parsed("ccache  g++").as_deref(), Ok("/bin/ccache g++"));
        assert_eq!(parsed("clang++ -stdlib=libc++").as_deref(), Ok("/bin/clang++ -stdlib=libc++"));
        assert_eq!(parsed("distcc g++"), Err(DriverNotFound { word: "distcc".to_owned() }));
        assert_eq!(parsed("missing"), Err(DriverNotFound { word: "missing".to_owned() }));
    }

    #[test]
    fn c_is_compiled_by_cc_and_the_rest_by_cxx() {
        let toolchain = Toolchain {
            cxx: Driver::new("/bin/g++".into()),
            cc: Driver { program: "/bin/ccache".into(), args: vec!["gcc".to_owned()] },
            ar: "/bin/ar".into(),
            id: CompilerId { vendor: Vendor::Gcc, version: [13, 2, 0] },
            target: Triple::new(" x86_64-pc-linux-gnu".to_owned()),
            cxx_std: Some(StdFlag { flag: "-std=c++17".to_owned(), complete: true }),
            cxx_std_gnu: None,
            c_stds: BTreeMap::new(),
        };
        assert_eq!(toolchain.driver(true).to_string(), "/bin/ccache gcc");
        assert_eq!(toolchain.driver(false).to_string(), "/bin/g++");
        assert_eq!(toolchain.target.as_str(), " x86_64-pc-linux-gnu", "kept as printed");
        assert_eq!(toolchain.target.target().os, Some(crate::target::Os::Linux));
    }

    #[test]
    fn gcc_leaves_clang_macros_unexpanded() {
        let output = "# 1 \"<stdin>\"\nfracht_clang __clang_major__ __clang_minor__ __clang_patchlevel__\nfracht_gnuc 4 4 7\nfracht_apple __apple_build_version__\n";
        assert_eq!(identify(output), Some(CompilerId { vendor: Vendor::Gcc, version: [4, 4, 7] }));
    }

    #[test]
    fn clang_is_recognized_although_it_also_claims_to_be_gcc() {
        let output =
            "fracht_clang 18 1 0\nfracht_gnuc 4 2 1\nfracht_apple __apple_build_version__\n";
        assert_eq!(
            identify(output),
            Some(CompilerId { vendor: Vendor::Clang, version: [18, 1, 0] })
        );
    }

    #[test]
    fn apple_clang_is_told_apart_by_its_build_number() {
        let output = "fracht_clang 21 0 0\nfracht_gnuc 4 2 1\nfracht_apple 21000101\n";
        let id = identify(output).unwrap();
        assert_eq!(id.vendor, Vendor::AppleClang);
        assert_eq!(id.to_string(), "Apple Clang 21.0.0");
    }

    #[test]
    fn output_of_something_that_is_no_compiler_is_rejected() {
        assert_eq!(identify("hello\n"), None);
        assert_eq!(identify(PROBE), None);
    }
}
