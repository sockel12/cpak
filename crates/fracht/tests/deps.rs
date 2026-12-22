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

fn library(name: &str, dependencies: &[&str]) -> (String, String) {
    let paths: String =
        dependencies.iter().map(|dep| format!("{dep} = {{ path = \"../{dep}\" }}\n")).collect();
    let table = if paths.is_empty() { String::new() } else { format!("\n[dependencies]\n{paths}") };
    (
        format!("../{name}/Fracht.toml"),
        format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\ncxx-std = \"14\"\n{table}"),
    )
}

#[test]
fn tree_prints_a_shared_subtree_once() {
    let app = manifest(
        "17",
        "\n[dependencies]\nleft = { path = \"../left\" }\nright = { path = \"../right\" }\n",
    );
    let mut builder = package("app").file("Fracht.toml", &app);
    for (name, dependencies) in
        [("left", &["base"][..]), ("right", &["base"]), ("base", &["leaf"]), ("leaf", &[])]
    {
        let (path, text) = library(name, dependencies);
        builder = builder.file(&path, &text);
    }
    let p = builder.build();
    let output = p.fracht("tree").assert().success();
    let lines: Vec<&str> = output.stdout().lines().collect();
    let expected = [
        "app 0.1.0",
        "├── left 1.0.0 (",
        "│   └── base 1.0.0 (",
        "│       └── leaf 1.0.0 (",
        "└── right 1.0.0 (",
        "    └── base 1.0.0 (",
        "",
        "(*) the dependencies of this package are listed above",
    ];
    assert_eq!(lines.len(), expected.len(), "{lines:#?}");
    for (line, start) in lines.iter().zip(expected) {
        assert!(line.starts_with(start), "{line} does not start with {start}");
    }
    assert!(lines[5].ends_with("/base) (*)") && !lines[2].contains("(*)"), "{lines:#?}");
    let no_repeat =
        app_beside_mathlib("[dependencies]\nmathlib = { path = \"../mathlib\" }\n").build();
    no_repeat.fracht("tree").assert().success().stdout_lacks("(*)");
}

#[test]
fn tree_stays_small_where_diamonds_are_stacked() {
    let layers = 14;
    let name = |layer: usize, side: char| format!("l{layer}{side}");
    let top: String = ['a', 'b']
        .iter()
        .map(|side| format!("{0} = {{ path = \"../{0}\" }}\n", name(0, *side)))
        .collect();
    let mut builder =
        package("app").file("Fracht.toml", &manifest("17", &format!("\n[dependencies]\n{top}")));
    for layer in 0..layers {
        let below = [name(layer + 1, 'a'), name(layer + 1, 'b')];
        let below: Vec<&str> = if layer + 1 == layers {
            Vec::new()
        } else {
            below.iter().map(String::as_str).collect()
        };
        for side in ['a', 'b'] {
            let (path, text) = library(&name(layer, side), &below);
            builder = builder.file(&path, &text);
        }
    }
    let p = builder.build();
    let output = p.fracht("tree").assert().success();
    let lines = output.stdout().lines().count();
    assert!(lines < 4 * layers + 8, "{lines} lines");
}

#[test]
fn a_manifest_or_lockfile_that_is_no_regular_file_or_too_large_is_refused_at_once() {
    let p = app_beside_mathlib("[dependencies]\nmathlib = { path = \"../mathlib\" }\n").build();
    let manifest = p.root().join("../mathlib/Fracht.toml");
    std::fs::remove_file(&manifest).unwrap();
    std::os::unix::fs::symlink("/dev/zero", &manifest).unwrap();
    let started = std::time::Instant::now();
    p.fracht("tree").assert().failure().stderr_has(
        "error: cannot read [..]mathlib/Fracht.toml: it is a character device, not a regular \
         file; fracht reads a manifest only from a regular file",
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(20), "{:?}", started.elapsed());

    std::fs::remove_file(&manifest).unwrap();
    let large = format!(
        "[package]\nname = \"mathlib\"\nversion = \"2.1.0\"\n{}",
        "# padding\n".repeat(110_000)
    );
    std::fs::write(&manifest, large).unwrap();
    p.fracht("tree").assert().failure().stderr_has(
        "error: cannot read [..]mathlib/Fracht.toml: it is larger than 1 MiB, the most fracht \
         reads of a manifest; check that it is the file meant, and make it smaller",
    );

    std::fs::write(&manifest, "[package]\nname = \"mathlib\"\nversion = \"2.1.0\"\n").unwrap();
    p.fracht("tree").assert().success();
    std::fs::remove_file(p.root().join("Fracht.lock")).unwrap();
    std::os::unix::fs::symlink("/dev/zero", p.root().join("Fracht.lock")).unwrap();
    p.fracht("tree").assert().failure().stderr_has(
        "error: cannot read [..]Fracht.lock: it is a character device, not a regular file[..]",
    );
}
