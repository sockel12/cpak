//! The environment of the compilers, the archiver and CMake during a build.
//!
//! Variables such as `CXXFLAGS`, `LDFLAGS`, `CPATH` or `CMAKE_GENERATOR`
//! change what a build produces, but the fingerprints that decide what is up
//! to date do not hold them. So a build step gets only what lets the tools
//! run at all and nothing that says how to build.

use std::ffi::OsString;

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

/// The variables of `environment` that a build step gets, in their order.
pub fn for_build_steps(
    environment: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    environment.into_iter().filter(|(name, _)| is_passed(&name.to_string_lossy())).collect()
}

/// What tells a build step how to build and is not passed: what the
/// manuals of GCC, Clang (`clang(1)`), GNU ld, CMake (`cmake-env-variables(7)`),
/// GNU make and pkg-config say the tools read, and the flags of Nix's compiler
/// wrapper. `CC`, `CXX` and `AR` are not among them: fracht reads them itself.
const BUILD_SETTINGS: [&str; 66] = [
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
    "PKG_CONFIG_LIBDIR",
    "PKG_CONFIG_PATH",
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

    #[test]
    fn build_settings_are_sorted_and_none_of_them_is_passed() {
        assert!(BUILD_SETTINGS.windows(2).all(|pair| pair[0] < pair[1]), "{BUILD_SETTINGS:?}");
        assert!(BUILD_SETTINGS.iter().all(|name| !is_passed(name)));
    }
}
