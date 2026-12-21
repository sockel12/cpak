use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use fracht_core::brand;

/// Directory holding `fracht` and `fakecc`, for running tests without cargo,
/// for example inside a container or VM.
const BIN_DIR_ENV: &str = "FRACHT_TEST_BIN_DIR";

pub fn fracht() -> PathBuf {
    existing(match std::env::var_os(BIN_DIR_ENV) {
        Some(dir) => PathBuf::from(dir).join(brand::TOOL_NAME),
        None => fracht_built_by_cargo(),
    })
}

pub fn fakecc() -> PathBuf {
    existing(match std::env::var_os(BIN_DIR_ENV) {
        Some(dir) => PathBuf::from(dir).join("fakecc"),
        // Cargo puts examples in a directory next to the binaries.
        None => fracht_built_by_cargo().with_file_name("examples").join("fakecc"),
    })
}

fn fracht_built_by_cargo() -> PathBuf {
    // Cargo sets this for integration tests of the package that owns the binary.
    let variable = format!("CARGO_BIN_EXE_{}", brand::TOOL_NAME);
    let path = std::env::var_os(&variable)
        .unwrap_or_else(|| panic!("{variable} is not set; run through cargo or set {BIN_DIR_ENV}"));
    PathBuf::from(path)
}

fn existing(path: PathBuf) -> PathBuf {
    assert!(path.is_file(), "{} does not exist; has it been built?", path.display());
    path
}

/// Only Linux refuses to run a file that is open for writing, so only there a
/// link is needed. macOS kills, now and then, a program run through many hard
/// links to one file (SIGKILL, seen in about a third of the runs of the CMake
/// tests), so it keeps the copy.
const LINKS_ARE_SAFE: bool = cfg!(target_os = "linux");

/// Puts the fake program at `destination` without opening any file for writing
/// in this process. A test thread that writes a copy leaves its descriptor in
/// every child that another thread forks meanwhile, and `exec` of the copy
/// fails with "Text file busy" until such a child has run `exec` itself. A hard
/// link has no such window. It also keeps the path the program is started by as
/// its own path, which the program reads its identity from; a symbolic link
/// would not, since the system resolves it.
pub(crate) fn install_fakecc(destination: &Path) {
    let built = fakecc();
    if !LINKS_ARE_SAFE {
        fs::copy(&built, destination).expect("copy fake program");
        return;
    }
    if fs::hard_link(&built, destination).is_ok() {
        return;
    }
    // The sandbox is on another file system than the build. Copy once per
    // process, long before any test runs the copy, and link to that.
    if let Some(shared) = shared_copy()
        && fs::hard_link(shared, destination).is_ok()
    {
        return;
    }
    fs::copy(&built, destination).expect("copy fake program");
}

fn shared_copy() -> Option<&'static Path> {
    static COPY: OnceLock<Option<PathBuf>> = OnceLock::new();
    COPY.get_or_init(|| {
        let dir = std::env::temp_dir().join("fracht-testkit");
        fs::create_dir_all(&dir).ok()?;
        let path = dir.join(format!("fakecc-{}", std::process::id()));
        let _ = fs::remove_file(&path);
        fs::copy(fakecc(), &path).ok()?;
        Some(path)
    })
    .as_deref()
}

/// Links the fake program to the program it "linked". This runs in the fake
/// compiler, which has no thread that forks.
pub(crate) fn link_fakecc(source: &Path, destination: &Path) {
    if !LINKS_ARE_SAFE || fs::hard_link(source, destination).is_err() {
        fs::copy(source, destination).expect("write fake program");
    }
}
