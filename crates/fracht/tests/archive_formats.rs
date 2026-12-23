//! Recipe sources and `url` dependencies in every archive format. The
//! archives in `tests/archives/` were made from invented files with the system
//! tools, as `crates/fracht-core/src/archive/format_tests.rs` describes:
//! `tar --format ustar`, then `xz -9e`, `bzip2 -9` and `zstd -19 -C` of that
//! tar, and `zip -X`. `tiny-1.0` is C source for a recipe, `casey-1.0.0` a
//! package for a `url` dependency.

use fracht_core::checksum::Sha256;
use fracht_testkit::{Project, fakecc, package, registry};

macro_rules! archives {
    ($name:literal) => {
        [
            ("tar", include_bytes!(concat!("archives/", $name, ".tar")) as &[u8]),
            ("tar.xz", include_bytes!(concat!("archives/", $name, ".tar.xz")) as &[u8]),
            ("tar.bz2", include_bytes!(concat!("archives/", $name, ".tar.bz2")) as &[u8]),
            ("tar.zst", include_bytes!(concat!("archives/", $name, ".tar.zst")) as &[u8]),
            ("zip", include_bytes!(concat!("archives/", $name, ".zip")) as &[u8]),
        ]
    };
}

const TINY: [(&str, &[u8]); 5] = archives!("tiny-1.0");
const CASEY: [(&str, &[u8]); 5] = archives!("casey-1.0.0");
const EVIL_XZ: &[u8] = include_bytes!("../../fracht-core/tests/archives/evil.tar.xz");
const EVIL_ZIP: &[u8] = include_bytes!("../../fracht-core/tests/archives/evil.zip");
const MANIFEST: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n";

fn bytes_of(table: &[(&'static str, &'static [u8]); 5], extension: &str) -> &'static [u8] {
    table.iter().find(|(ext, _)| *ext == extension).map(|(_, bytes)| *bytes).unwrap_or_default()
}

/// A recipe `tiny` whose source is `bytes`, served as `file_name`.
fn recipe_project(file_name: &str, bytes: &[u8]) -> Project {
    let p = package("app")
        .file("Fracht.toml", &format!("{MANIFEST}[dependencies]\ntiny = \"1\"\n"))
        .build();
    p.write_bytes(format!("../{file_name}"), bytes);
    let path = p.root().with_file_name(file_name);
    let recipe = format!(
        "\n[source]\nurl = \"file://{}\"\nsha256 = \"{}\"\n\n\
         [build]\nsources = [\"src/*.c\"]\ninclude-dirs = [\".\"]\n",
        path.display(),
        Sha256::of(bytes)
    );
    registry().package("tiny", "1.0.0").c_std("99").manifest_tables(&recipe).publish(&p);
    p
}

fn recipe_builds(extension: &str, served_as: &str) {
    let bytes = bytes_of(&TINY, extension);
    let p = recipe_project(served_as, bytes);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("Compiling tiny src/tiny.c");
    let upstream = format!(".fracht/src/upstream/{}", Sha256::of(bytes));
    let compile = gcc.compilation_of("src/tiny.c");
    let include = compile.value_of("-I").map(|dir| dir.ends_with(&upstream));
    assert_eq!(include, Some(true), "{:?}", compile.args);
}

fn url_dependency_builds(extension: &str, served_as: &str) {
    let bytes = bytes_of(&CASEY, extension);
    let p = package("app").file("Fracht.toml", MANIFEST).build();
    p.write_bytes(format!("../{served_as}"), bytes);
    let path = p.root().with_file_name(served_as);
    let dependency = format!(
        "[dependencies]\ncasey = {{ url = \"file://{}\", sha256 = \"{}\" }}\n",
        path.display(),
        Sha256::of(bytes)
    );
    p.write("Fracht.toml", &format!("{MANIFEST}{dependency}"));
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling casey src/casey.cpp");
}

#[test]
fn recipe_source_as_tar_xz_is_built() {
    recipe_builds("tar.xz", "tiny-1.0.tar.xz");
}

#[test]
fn recipe_source_as_zip_is_built() {
    recipe_builds("zip", "tiny-1.0.zip");
}

#[test]
fn recipe_source_as_tar_bz2_is_built() {
    recipe_builds("tar.bz2", "tiny-1.0.tar.bz2");
}

#[test]
fn recipe_source_as_tar_zst_is_built() {
    recipe_builds("tar.zst", "tiny-1.0.tar.zst");
}

#[test]
fn recipe_source_as_plain_tar_is_built() {
    recipe_builds("tar", "tiny-1.0.tar");
}

#[test]
fn the_format_comes_from_the_content_not_from_the_name() {
    recipe_builds("tar.xz", "tiny-1.0.tar.gz");
    recipe_builds("zip", "tiny-1.0.tgz");
}

#[test]
fn url_dependency_as_tar_xz_is_built() {
    url_dependency_builds("tar.xz", "casey-1.0.0.tar.xz");
}

#[test]
fn url_dependency_as_zip_is_built() {
    url_dependency_builds("zip", "casey-1.0.0.zip");
}

#[test]
fn url_dependency_as_tar_bz2_is_built() {
    url_dependency_builds("tar.bz2", "casey-1.0.0.tar.bz2");
}

#[test]
fn url_dependency_as_tar_zst_is_built() {
    url_dependency_builds("tar.zst", "casey-1.0.0.tar.zst");
}

#[test]
fn url_dependency_as_plain_tar_is_built() {
    url_dependency_builds("tar", "casey-1.0.0.tar");
}

#[test]
fn archive_that_would_unpack_outside_the_directory_is_refused_in_any_format() {
    for (served_as, bytes) in [("evil.tar.xz", EVIL_XZ), ("evil.zip", EVIL_ZIP)] {
        let p = recipe_project(served_as, bytes);
        let gcc = p.install(fakecc::gcc("13.2.0"));
        p.fracht("build")
            .toolchain(&gcc)
            .assert()
            .failure()
            .stderr_has("error: the source of `tiny`: file://[..]")
            .stderr_has("the archive contains `widget-1.0/../../escape.txt`, which would unpack outside the package directory");
    }
}
