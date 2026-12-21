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
}
