//! What fracht knows about the compiler it drives.

use std::fmt;
use std::path::PathBuf;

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
    pub fn parse(value: &str, find: impl Fn(&str) -> Option<PathBuf>) -> Result<Self, String> {
        if let Some(program) = find(value) {
            return Ok(Self::new(program));
        }
        let mut words = value.split_whitespace();
        let first = words.next().unwrap_or_default();
        let args: Vec<String> = words.map(str::to_owned).collect();
        match find(first) {
            Some(program) if !args.is_empty() => Ok(Self { program, args }),
            _ => Err(first.to_owned()),
        }
    }
}

impl fmt::Display for Driver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.program.display())?;
        self.args.iter().try_for_each(|arg| write!(f, " {arg}"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toolchain {
    pub cxx: PathBuf,
    /// Arguments from `CXX` that come before everything fracht adds.
    pub cxx_args: Vec<String>,
    pub cc: PathBuf,
    /// Arguments from `CC` that come before everything fracht adds.
    pub cc_args: Vec<String>,
    pub ar: PathBuf,
    pub id: CompilerId,
    pub target: String,
    /// The complete flag for the project's standard, e.g. `-std=c++17`.
    pub std_flag: String,
    /// False if the compiler only knows the standard under its draft name,
    /// which means its support is partial.
    pub std_complete: bool,
}

impl Toolchain {
    /// Changes whenever objects built earlier may no longer be compatible.
    pub fn identity(&self) -> String {
        let mut identity =
            format!("{} {} {} {}", self.id, self.target, self.cxx.display(), self.std_flag);
        for arg in self.cxx_args.iter().chain(&self.cc_args) {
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
        assert_eq!(parsed("distcc g++"), Err("distcc".to_owned()));
        assert_eq!(parsed("missing"), Err("missing".to_owned()));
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
