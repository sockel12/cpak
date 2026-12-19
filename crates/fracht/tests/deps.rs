use fracht_testkit::fakecc;
use fracht_testkit::{ProjectBuilder, package};

fn manifest(cxx_std: &str, tables: &str) -> String {
    format!("[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"{cxx_std}\"\n{tables}")
}

/// An application next to a library `mathlib` that it can depend on by path.
fn app_beside_mathlib(app_tables: &str) -> ProjectBuilder {
    package("app")
        .file("Fracht.toml", &manifest("17", app_tables))
        .file(
            "../mathlib/Fracht.toml",
            "[package]\nname = \"mathlib\"\nversion = \"2.1.0\"\ncxx-std = \"14\"\n",
        )
        .file("../mathlib/include/mathlib/mathlib.hpp", "#pragma once\nint twice(int);\n")
        .file(
            "../mathlib/src/mathlib.cpp",
            "#include \"mathlib/mathlib.hpp\"\nint twice(int x) { return 2 * x; }\n",
        )
        .file(
            "../mathlib/tests/mathlib_test.cpp",
            "#error the tests of a dependency are not built\n",
        )
}

#[test]
fn path_dependency_is_built_and_linked_after_its_user() {
    let p = app_beside_mathlib("[dependencies]\nmathlib = { path = \"../mathlib\" }\n").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling mathlib src/mathlib.cpp");

    let mathlib = p.root().parent().unwrap().join("mathlib");
    let compile_app = gcc
        .compilations()
        .into_iter()
        .find(|call| call.value_of("-c").unwrap().ends_with("src/app.cpp"))
        .unwrap();
    assert_eq!(compile_app.value_of("-isystem"), Some(mathlib.join("include").to_str().unwrap()));
    let compile_lib = gcc
        .compilations()
        .into_iter()
        .find(|call| call.value_of("-c").unwrap().ends_with("mathlib.cpp"))
        .unwrap();
    assert!(compile_lib.has("-std=c++17"), "the whole graph uses the project's standard");
    assert!(compile_lib.has("-w") && !compile_lib.has("-Wall"));

    let link = gcc.link_of("bin/app");
    let position = |name: &str| link.args.iter().position(|arg| arg.ends_with(name)).unwrap();
    assert!(
        position("main.cpp.o") < position("libapp.a")
            && position("libapp.a") < position("libmathlib.a")
    );

    assert_eq!(
        p.read("Fracht.lock"),
        "# Written by fracht. Commit this file; do not edit it by hand.\nversion = 1\n\n\
         [[package]]\nname = \"mathlib\"\nversion = \"2.1.0\"\n"
    );
}

#[test]
fn tree_shows_origins_and_marks_development_dependencies() {
    let tables = "[dependencies]\nmathlib = { path = \"../mathlib\" }\n[dev-dependencies]\ngoogletest = \"1\"\n";
    let p = app_beside_mathlib(tables).build();
    p.fracht("tree")
        .assert()
        .success()
        .stdout_has("app 0.1.0")
        .stdout_has("├── mathlib 2.1.0 ([..]/mathlib)")
        .stdout_has("└── googletest 1.18.0 (builtin) [dev]");
}

#[test]
fn newest_googletest_the_standard_allows_is_chosen() {
    for (cxx_std, version) in
        [("98", "1.8.1"), ("11", "1.12.1"), ("14", "1.16.0"), ("17", "1.18.0"), ("23", "1.18.0")]
    {
        let p = package("app")
            .file("Fracht.toml", &manifest(cxx_std, "[dev-dependencies]\ngoogletest = \"1\"\n"))
            .build();
        p.fracht("tree")
            .assert()
            .success()
            .stdout_has(&format!("googletest {version} (builtin) [dev]"));
    }
}

#[test]
fn dependency_needing_a_newer_standard_is_explained() {
    let p = package("app")
        .file("Fracht.toml", &manifest("14", "[dev-dependencies]\ngoogletest = \"=1.18.0\"\n"))
        .build();
    p.fracht("build")
        .assert()
        .failure()
        .stderr_has("error: no combination of versions satisfies every requirement")
        .stderr_has("Because app depends on googletest =1.18.0 and googletest 1.18.0 requires C++17, but the project is set to C++14, the dependencies of app cannot be satisfied.");
}

#[test]
fn unknown_package_and_unmatched_version_are_explained() {
    let p = package("app")
        .file("Fracht.toml", &manifest("17", "[dependencies]\nfmtt = \"10\"\n"))
        .build();
    p.fracht("build").assert().failure().stderr_has("fmtt was not found in any source");

    let p = app_beside_mathlib(
        "[dependencies]\nmathlib = { path = \"../mathlib\", version = \"^3\" }\n",
    )
    .build();
    p.fracht("build")
        .assert()
        .failure()
        .stderr_has("mathlib has no matching version (available: 2.1.0)");
}

#[test]
fn path_must_hold_the_named_package() {
    let p = app_beside_mathlib("[dependencies]\nalgebra = { path = \"../mathlib\" }\n").build();
    p.fracht("build")
        .assert()
        .failure()
        .stderr_has("error: the dependency `algebra` of `app` points to [..]/mathlib, which holds the package `mathlib`");

    let p = app_beside_mathlib("[dependencies]\nmathlib = { path = \"../nowhere\" }\n").build();
    p.fracht("build")
        .assert()
        .failure()
        .stderr_has("error: cannot read [..]/nowhere/Fracht.toml: [..]");
}

#[test]
fn lockfile_keeps_versions_until_update_and_locked_refuses_changes() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build --locked")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: Fracht.lock is out of date and `--locked` forbids changing it");
    assert!(!p.root().join("Fracht.lock").exists());

    let older = "version = 1\n\n[[package]]\nname = \"googletest\"\nversion = \"1.16.0\"\nsource = \"builtin\"\n";
    p.write("Fracht.lock", older);
    p.fracht("build --locked").toolchain(&gcc).assert().success();
    p.fracht("tree").assert().success().stdout_has("googletest 1.16.0 (builtin) [dev]");

    p.fracht("update nothing")
        .assert()
        .failure()
        .stderr_has("error: there is no package `nothing` among the dependencies");
    p.fracht("update").assert().success().stderr_has("Updating googletest 1.16.0 -> 1.18.0");
    p.fracht("update")
        .assert()
        .success()
        .stderr_has("note: every dependency is already at the newest version");
    assert!(p.read("Fracht.lock").contains("version = \"1.18.0\""));
}
