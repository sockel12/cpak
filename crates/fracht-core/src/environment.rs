//! The environment of the compilers, the archiver and CMake during a build,
//! and that of the tools of `[[generate]]` steps.
//!
//! Variables such as `CXXFLAGS`, `LDFLAGS`, `CPATH` or `CMAKE_GENERATOR`
//! change what a build produces, but the fingerprints that decide what is up
//! to date do not hold them. So a build step gets only what lets the tools
//! run at all and nothing that says how to build.

use std::collections::BTreeMap;
use std::ffi::OsString;

use crate::checksum::Sha256;
use crate::script_env::{self, Applied};

/// Where programs and the libraries the compilers load are found, where
/// temporary files go, the language of messages, and where a tool built
/// with coverage instrumentation, such as one under test, writes its profile.
const PASSED: [&str; 8] =
    ["PATH", "LD_LIBRARY_PATH", "HOME", "TMPDIR", "TMP", "TEMP", "LANG", "LLVM_PROFILE_FILE"];

/// The time that `__DATE__` and `__TIME__` give in a reproducible build: it
/// says what time it is, not how to build, so a change of it rebuilds nothing.
const SOURCE_DATE_EPOCH: &str = "SOURCE_DATE_EPOCH";

/// The locale categories, and the compiler launchers that `CC` and `CXX` can
/// name, which promise the compiler's output.
const PASSED_PREFIXES: [&str; 4] = ["LC_", "CCACHE_", "SCCACHE_", "DISTCC_"];

/// On macOS the SDK and the Xcode that `/usr/bin/cc` and its kin use; on
/// Windows what a process needs to start.
const PASSED_FOR_THE_SYSTEM: [&str; 6] =
    ["SDKROOT", "DEVELOPER_DIR", "SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT"];

/// The directories of a `PATH` value that a program is looked for in: only
/// absolute ones. An empty or relative entry means the current directory,
/// which for fracht is the project, so a checkout could put a `cc` or
/// `conan` there.
pub fn program_dirs(path: &std::ffi::OsStr) -> Vec<std::path::PathBuf> {
    std::env::split_paths(path).filter(|dir| dir.is_absolute()).collect()
}

/// The variables of `environment` that a build step gets, in their order.
pub fn for_build_steps(
    environment: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    environment.into_iter().filter(|(name, _)| is_passed(&name.to_string_lossy())).collect()
}

/// What the tool of a `[[generate]]` step gets on top of what a build step
/// gets: the variables that a package manager's scripts set, such as Conan's
/// run and build environments, which tools such as `moc` need to find
/// their libraries and which name the directories of tools such as `protoc`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolEnvironment {
    pub variables: Vec<(OsString, OsString)>,
    /// Changes when what the scripts set changes, whatever fracht's own
    /// environment holds; empty without scripts.
    pub fingerprint: String,
}

impl ToolEnvironment {
    /// From what sourcing the scripts made of fracht's environment; `os`
    /// gives a variable as the system holds it.
    pub fn new(applied: &Applied, os: impl Fn(&[u8]) -> OsString) -> Self {
        if applied.variables.is_empty() && applied.known.is_empty() {
            return Self::default();
        }
        let variables =
            applied.variables.iter().map(|(name, value)| (os(name), os(value))).collect();
        let fingerprint = Sha256::of(&script_env::dump(applied.known.clone())).to_string();
        Self { variables, fingerprint }
    }

    /// The `PATH` a tool is searched for in: this environment's, else `own`.
    pub fn path(&self, own: Option<OsString>) -> Option<OsString> {
        let path = self.variables.iter().find(|(name, _)| name == "PATH");
        path.map(|(_, value)| value.clone()).or(own)
    }
}

/// The environment of a `[[generate]]` tool: what a build step gets from
/// `environment`, with `tools` over it, whose values win.
pub fn for_tools(
    environment: impl IntoIterator<Item = (OsString, OsString)>,
    tools: &ToolEnvironment,
) -> Vec<(OsString, OsString)> {
    let mut variables: BTreeMap<OsString, OsString> =
        for_build_steps(environment).into_iter().collect();
    variables.extend(tools.variables.iter().cloned());
    variables.into_iter().collect()
}

/// What tells a build step how to build and is not passed: what the
/// manuals of GCC, Clang (`clang(1)`), GNU ld, CMake (`cmake-env-variables(7)`),
/// GNU make and pkg-config say the tools read, and the flags of Nix's compiler
/// wrapper. `CC`, `CXX`, `AR`, `PKG_CONFIG_PATH` and `PKG_CONFIG_LIBDIR` are
/// not among them: fracht reads them itself.
const BUILD_SETTINGS: [&str; 64] = [
    "ASM",
    "ASMFLAGS",
    "CFLAGS",
    "CMAKE_APPBUNDLE_PATH",
    "CMAKE_APPLE_SILICON_PROCESSOR",
    "CMAKE_BUILD_TYPE",
    "CMAKE_CONFIGURATION_TYPES",
    "CMAKE_CROSSCOMPILING_EMULATOR",
    "CMAKE_CXX_COMPILER_LAUNCHER",
    "CMAKE_CXX_IMPLICIT_LINK_DIRECTORIES_EXCLUDE",
    "CMAKE_CXX_IMPLICIT_LINK_LIBRARIES_EXCLUDE",
    "CMAKE_CXX_LINKER_LAUNCHER",
    "CMAKE_C_COMPILER_LAUNCHER",
    "CMAKE_C_IMPLICIT_LINK_DIRECTORIES_EXCLUDE",
    "CMAKE_C_IMPLICIT_LINK_LIBRARIES_EXCLUDE",
    "CMAKE_C_LINKER_LAUNCHER",
    "CMAKE_DISABLE_PRECOMPILE_HEADERS",
    "CMAKE_FRAMEWORK_PATH",
    "CMAKE_GENERATOR",
    "CMAKE_GENERATOR_INSTANCE",
    "CMAKE_GENERATOR_PLATFORM",
    "CMAKE_GENERATOR_TOOLSET",
    "CMAKE_INCLUDE_PATH",
    "CMAKE_INSTALL_MODE",
    "CMAKE_INSTALL_PREFIX",
    "CMAKE_LIBRARY_PATH",
    "CMAKE_MAXIMUM_RECURSION_DEPTH",
    "CMAKE_OSX_ARCHITECTURES",
    "CMAKE_POLICY_VERSION_MINIMUM",
    "CMAKE_PREFIX_PATH",
    "CMAKE_PROGRAM_PATH",
    "CMAKE_TOOLCHAIN_FILE",
    "COMPILER_PATH",
    "CPATH",
    "CPLUS_INCLUDE_PATH",
    "CPPFLAGS",
    "CXXFLAGS",
    "C_INCLUDE_PATH",
    "DEPENDENCIES_OUTPUT",
    "DESTDIR",
    "GCC_COMPARE_DEBUG",
    "GCC_EXEC_PREFIX",
    "GNUMAKEFLAGS",
    "GNUTARGET",
    "LDEMULATION",
    "LDFLAGS",
    "LD_RUN_PATH",
    "LIBRARY_PATH",
    "MACOSX_DEPLOYMENT_TARGET",
    "MAKEFILES",
    "MAKEFLAGS",
    "MFLAGS",
    "NIX_CFLAGS_COMPILE",
    "NIX_CFLAGS_LINK",
    "NIX_LDFLAGS",
    "OBJC",
    "OBJCFLAGS",
    "OBJCPLUS_INCLUDE_PATH",
    "OBJCXX",
    "OBJCXXFLAGS",
    "OBJC_INCLUDE_PATH",
    "PKG_CONFIG",
    "PKG_CONFIG_SYSROOT_DIR",
    "SUNPRO_DEPENDENCIES",
];

/// The names of the variables of `environment` that a compiler, linker,
/// CMake or make would read to decide how to build, but that a build step
/// does not get, sorted. An empty one counts as not set.
pub fn withheld_build_settings(
    environment: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<String> {
    let mut withheld: Vec<String> = environment
        .into_iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .filter(|name| BUILD_SETTINGS.contains(&name.as_str()) && !is_passed(name))
        .collect();
    withheld.sort();
    withheld.dedup();
    withheld
}

fn is_passed(name: &str) -> bool {
    // Windows spells its variables in any case.
    let name = name.to_ascii_uppercase();
    PASSED.contains(&name.as_str())
        || name == SOURCE_DATE_EPOCH
        || PASSED_FOR_THE_SYSTEM.contains(&name.as_str())
        || PASSED_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_looked_for_only_in_absolute_directories() {
        let dirs = program_dirs(std::ffi::OsStr::new("/usr/bin::bin:./tools:/opt/x/bin:"));
        assert_eq!(dirs, [std::path::PathBuf::from("/usr/bin"), "/opt/x/bin".into()]);
        assert!(program_dirs(std::ffi::OsStr::new("")).is_empty());
    }

    #[test]
    fn only_what_lets_the_tools_run_is_passed() {
        let environment = [
            ("PATH", "/usr/bin"),
            ("CXXFLAGS", "-O3"),
            ("LDFLAGS", "-L/x"),
            ("CPPFLAGS", "-DX"),
            ("CFLAGS", "-g"),
            ("CPATH", "/x/include"),
            ("LIBRARY_PATH", "/x/lib"),
            ("CMAKE_GENERATOR", "Ninja"),
            ("CMAKE_PREFIX_PATH", "/x"),
            ("CMAKE_BUILD_PARALLEL_LEVEL", "64"),
            ("MAKEFLAGS", "-n"),
            ("DESTDIR", "/x"),
            ("PKG_CONFIG_PATH", "/x"),
            ("CC", "gcc"),
            ("MACOSX_DEPLOYMENT_TARGET", "10.9"),
            ("HOME", "/home/you"),
            ("TMPDIR", "/tmp"),
            ("LC_ALL", "de_DE.UTF-8"),
            ("LANG", "de_DE.UTF-8"),
            ("CCACHE_DIR", "/cache"),
            ("LD_LIBRARY_PATH", "/opt/rh/lib"),
            ("SystemRoot", "C:\\Windows"),
            ("SOURCE_DATE_EPOCH", "1700000000"),
        ];
        let passed = for_build_steps(
            environment.iter().map(|(name, value)| (OsString::from(name), OsString::from(value))),
        );
        let names: Vec<String> =
            passed.iter().map(|(name, _)| name.to_string_lossy().into_owned()).collect();
        assert_eq!(
            names,
            [
                "PATH",
                "HOME",
                "TMPDIR",
                "LC_ALL",
                "LANG",
                "CCACHE_DIR",
                "LD_LIBRARY_PATH",
                "SystemRoot",
                "SOURCE_DATE_EPOCH"
            ]
        );
        assert_eq!(passed[0].1, "/usr/bin");
    }

    #[test]
    fn withheld_build_settings_are_named_sorted_without_their_values() {
        let environment = [
            ("PATH", "/usr/bin"),
            ("CXXFLAGS", "-O3"),
            ("CPATH", "/secret/include"),
            ("CMAKE_GENERATOR", "Ninja"),
            ("CMAKE_CXX_COMPILER_LAUNCHER", "ccache"),
            ("CMAKE_SOMETHING_ELSE", "x"),
            ("NIX_CFLAGS_COMPILE", "-isystem /nix"),
            ("CFLAGS", ""),
            ("SOURCE_DATE_EPOCH", "1"),
            ("CC", "gcc"),
            ("cflags", "-g"),
            ("EDITOR", "vi"),
        ];
        let withheld = withheld_build_settings(
            environment.iter().map(|(name, value)| (OsString::from(name), OsString::from(value))),
        );
        assert_eq!(
            withheld,
            [
                "CMAKE_CXX_COMPILER_LAUNCHER",
                "CMAKE_GENERATOR",
                "CPATH",
                "CXXFLAGS",
                "NIX_CFLAGS_COMPILE"
            ]
        );
        let none = withheld_build_settings([(OsString::from("PATH"), OsString::from("/bin"))]);
        assert!(none.is_empty());
    }

    fn applied(variables: &[(&str, &str)], known: &[(&str, &str)]) -> Applied {
        let bytes = |list: &[(&str, &str)]| {
            list.iter().map(|(n, v)| (n.as_bytes().to_vec(), v.as_bytes().to_vec())).collect()
        };
        Applied { variables: bytes(variables), known: bytes(known) }
    }

    fn os(bytes: &[u8]) -> OsString {
        OsString::from(String::from_utf8_lossy(bytes).into_owned())
    }

    #[test]
    fn a_tool_gets_what_a_build_step_gets_with_the_scripts_variables_over_it() {
        let tools = ToolEnvironment::new(
            &applied(
                &[("PATH", "/c/bin:/usr/bin"), ("LD_LIBRARY_PATH", "/c/lib"), ("QT_X", "1")],
                &[("PATH", "/c/bin:/usr/bin:/bin")],
            ),
            os,
        );
        let environment = [("PATH", "/usr/bin"), ("CXXFLAGS", "-O3"), ("HOME", "/h")]
            .map(|(name, value)| (OsString::from(name), OsString::from(value)));
        let shown: Vec<(String, String)> = for_tools(environment, &tools)
            .into_iter()
            .map(|(n, v)| (n.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
            .collect();
        let expected = [
            ("HOME", "/h"),
            ("LD_LIBRARY_PATH", "/c/lib"),
            ("PATH", "/c/bin:/usr/bin"),
            ("QT_X", "1"),
        ]
        .map(|(n, v)| (n.to_owned(), v.to_owned()));
        assert_eq!(shown, expected);
        assert_eq!(tools.path(Some("/usr/bin".into())), Some(OsString::from("/c/bin:/usr/bin")));
        assert_eq!(ToolEnvironment::default().path(Some("/own".into())), Some("/own".into()));
    }

    #[test]
    fn the_fingerprint_follows_what_the_scripts_set_in_the_known_environment() {
        let fingerprint = |variables: &[(&str, &str)], known: &[(&str, &str)]| {
            ToolEnvironment::new(&applied(variables, known), os).fingerprint
        };
        let known = [("PATH", "/c/bin:/usr/bin:/bin"), ("QT_X", "1")];
        let one = fingerprint(&[("PATH", "/c/bin:/a"), ("QT_X", "1")], &known);
        assert_eq!(one, fingerprint(&[("PATH", "/c/bin:/b"), ("QT_X", "1")], &known));
        assert_ne!(one, fingerprint(&[("PATH", "/c/bin:/a")], &[("PATH", "/d/bin:/usr/bin:/bin")]));
        assert_eq!(fingerprint(&[], &[]), "", "without scripts nothing changes for a tool");
    }

    #[test]
    fn build_settings_are_sorted_and_none_of_them_is_passed() {
        assert!(BUILD_SETTINGS.windows(2).all(|pair| pair[0] < pair[1]), "{BUILD_SETTINGS:?}");
        assert!(BUILD_SETTINGS.iter().all(|name| !is_passed(name)));
    }
}
