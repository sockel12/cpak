//! The programs of this machine that some tests use. A test without one skips,
//! and says so on the real standard error, which libtest does not capture, as
//! `SKIPPED <test>: <reason>`. Where `FRACHT_TEST_REQUIRE` names the
//! requirement, comma-separated, the test fails instead.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const REQUIRE_ENV: &str = "FRACHT_TEST_REQUIRE";

/// What `FRACHT_TEST_REQUIRE` may name.
pub const REQUIREMENTS: [&str; 9] =
    ["clang-format", "cmake", "cross-compiler", "cxx", "env", "git", "linux", "macos", "sh"];

const TOOL_DIRS: [&str; 3] = ["/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"];

/// A C++ compiler in `/usr/bin` that answers `--version`, with an `ar` next to
/// it. Requirement `cxx`.
pub fn cxx() -> Option<PathBuf> {
    let works = |path: &PathBuf| {
        path.is_file()
            && Command::new(path)
                .arg("--version")
                .output()
                .is_ok_and(|output| output.status.success())
    };
    // `ar` has no option that every implementation answers, so its presence has to do.
    let found = ["c++", "g++", "clang++"]
        .into_iter()
        .map(|program| Path::new("/usr/bin").join(program))
        .find(works)
        .filter(|_| Path::new("/usr/bin/ar").is_file());
    found.or_else(|| skipped("cxx", "no C++ compiler and ar in /usr/bin"))
}

/// Requirement `git`.
pub fn git() -> Option<PathBuf> {
    let path = PathBuf::from("/usr/bin/git");
    present("git", &path, "no git in /usr/bin").then_some(path)
}

/// Requirement `sh`; the kernel-smoke guest has none.
pub fn shell() -> bool {
    present("sh", Path::new("/bin/sh"), "no /bin/sh")
}

/// Requirement `linux`: the system runs ELF programs with a dynamic loader
/// that reads run paths, as Linux does.
pub fn linux() -> bool {
    let linux = cfg!(target_os = "linux");
    if !linux {
        skip("linux", "this is not Linux");
    }
    linux
}

/// Requirement `macos`: the system runs Mach-O programs with dyld, and has
/// the Xcode command line tools that came with the compiler.
pub fn macos() -> bool {
    let macos = cfg!(target_os = "macos");
    if !macos {
        skip("macos", "this is not macOS");
    }
    macos
}

/// Whether `fracht bundle` bundles shared libraries for this system:
/// Linux, requirement `linux`, or macOS.
pub fn bundles_libraries() -> bool {
    cfg!(target_os = "macos") || linux()
}

/// Requirement `env`; the kernel-smoke guest has none.
pub fn env() -> bool {
    present("env", Path::new("/usr/bin/env"), "no /usr/bin/env")
}

/// A tool that is not part of every system, looked for where package managers
/// put it. The requirement is the program's name.
pub fn tool(program: &str) -> Option<PathBuf> {
    installed(program)
        .or_else(|| skipped(program, &format!("no {program} in {}", TOOL_DIRS.join(", "))))
}

/// [`tool`] without the skip, for a test that names its own requirement.
pub fn installed(program: &str) -> Option<PathBuf> {
    TOOL_DIRS.iter().map(|dir| Path::new(dir).join(program)).find(|path| path.is_file())
}

/// Reports that the running test skips, or fails it if the requirement is required.
pub fn skip(requirement: &str, reason: &str) {
    let test = std::thread::current().name().unwrap_or("a test").to_owned();
    assert!(
        !required(requirement),
        "{REQUIRE_ENV} names {requirement}, but {test} skipped: {reason}"
    );
    let _ = writeln!(std::io::stderr(), "SKIPPED {test}: {reason}");
}

fn present(requirement: &str, path: &Path, reason: &str) -> bool {
    let found = path.is_file();
    if !found {
        skip(requirement, reason);
    }
    found
}

fn skipped<T>(requirement: &str, reason: &str) -> Option<T> {
    skip(requirement, reason);
    None
}

/// Whether `FRACHT_TEST_REQUIRE` names the requirement.
pub fn required(requirement: &str) -> bool {
    let names = std::env::var(REQUIRE_ENV).unwrap_or_default();
    let names: Vec<&str> =
        names.split(',').map(str::trim).filter(|name| !name.is_empty()).collect();
    if let Some(unknown) = names.iter().find(|name| !REQUIREMENTS.contains(name)) {
        panic!("{REQUIRE_ENV} names {unknown}, which is none of {}", REQUIREMENTS.join(", "));
    }
    names.contains(&requirement)
}
