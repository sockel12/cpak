use std::path::PathBuf;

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
