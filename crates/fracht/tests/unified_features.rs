//! In a workspace every package is built with the features that all members
//! ask of it, whichever members a command selects.

use fracht_testkit::fakecc::{self, Toolchain};
use fracht_testkit::{Project, project, registry};

const TOP: &str = "[workspace]\nmembers = [\"a\", \"b\", \"core\"]\n";

const ZIP: &str = "gz = { version = \"1\", optional = true }\n\n\
[features]\ndefault = []\nfast = []\nsmall = []\ntiny = []\npacked = [\"dep:gz\"]\n\n\
[target.'cfg(feature = \"fast\")'.build]\ndefines = [\"ZIP_FAST\"]\n\n\
[target.'cfg(feature = \"small\")'.build]\ndefines = [\"ZIP_SMALL\"]\n\n\
[target.'cfg(feature = \"tiny\")'.build]\ndefines = [\"ZIP_TINY\"]\n";

fn member(name: &str, tables: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\ncxx-std = \"17\"\n\n{tables}")
}

/// `a` asks `zip` for `fast` and uses `core` with `quick`, `b` asks `zip`
/// for `small` and `packed`, which switches on `gz`; the tests of `b` want
/// `tiny` too.
fn workspace() -> Project {
    let p = project()
        .file("Fracht.toml", TOP)
        .file(
            "a/Fracht.toml",
            &member(
                "a",
                "[features]\ntiny = [\"zip/tiny\"]\n\n[dependencies]\n\
                 zip = { version = \"1\", features = [\"fast\"] }\n\
                 core = { path = \"../core\", features = [\"quick\"] }\n",
            ),
        )
        .file("a/src/main.cpp", "int main() {}\n")
        .file("a/include/a/a.hpp", "#pragma once\n")
        .file("a/tests/a_test.cpp", "int main() {}\n")
        .file(
            "b/Fracht.toml",
            &member(
                "b",
                "[dependencies]\nzip = { version = \"1\", features = [\"small\", \"packed\"] }\n\n\
                 [dev-dependencies]\nmock = \"1\"\n",
            ),
        )
        .file("b/src/main.cpp", "int main() {}\n")
        .file("b/include/b/b.hpp", "#pragma once\n")
        .file("b/tests/b_test.cpp", "int main() {}\n")
        .file(
            "core/Fracht.toml",
            &member(
                "core",
                "[features]\nquick = []\n\n\
                 [target.'cfg(feature = \"quick\")'.build]\ndefines = [\"CORE_QUICK\"]\n",
            ),
        )
        .file("core/include/core/core.hpp", "#pragma once\nint core();\n")
        .file("core/src/core.cpp", "int core() { return 1; }\n")
        .file("core/tests/.keep", "")
        .build();
    registry()
        .package("zip", "1.0.0")
        .manifest_tables(ZIP)
        .package("gz", "1.0.0")
        .package("mock", "1.0.0")
        .manifest_tables("zip = { version = \"1\", features = [\"tiny\"] }\n")
        .publish(&p);
    p
}

fn gcc(p: &Project) -> Toolchain {
    p.install(fakecc::gcc("13.2.0"))
}

/// The compilations of `source` since the invocations were last cleared,
/// each with its defines.
fn compiled(gcc: &Toolchain, source: &str) -> Vec<String> {
    let calls = gcc.compilations().into_iter();
    let of = calls.filter(|call| call.value_of("-c").is_some_and(|c| c.ends_with(source)));
    of.map(|call| {
        let defines = call.args.iter().filter(|arg| arg.starts_with("-D"));
        defines.cloned().collect::<Vec<_>>().join(" ")
    })
    .collect()
}

#[test]
fn a_package_two_members_ask_different_features_of_is_compiled_once_with_both() {
    let p = workspace();
    let gcc = gcc(&p);
    p.fracht("build --workspace").toolchain(&gcc).assert().success();
    assert_eq!(compiled(&gcc, "/zip.cpp"), ["-DZIP_FAST -DZIP_SMALL"]);
    assert_eq!(compiled(&gcc, "/core.cpp"), ["-DCORE_QUICK"]);
    assert_eq!(compiled(&gcc, "/gz.cpp").len(), 1);
}

#[test]
fn the_selection_of_members_does_not_rebuild_what_they_share() {
    let p = workspace();
    let gcc = gcc(&p);
    let mut locks = Vec::new();
    for command in ["build -p a", "build -p b", "build --workspace", "build -p core", "build -p a"]
    {
        p.fracht(command).toolchain(&gcc).assert().success();
        locks.push(p.read("Fracht.lock"));
    }
    assert_eq!(compiled(&gcc, "/zip.cpp"), ["-DZIP_FAST -DZIP_SMALL"], "one build for all");
    assert_eq!(compiled(&gcc, "/core.cpp"), ["-DCORE_QUICK"], "`core` as `a` uses it");
    assert_eq!(compiled(&gcc, "/gz.cpp").len(), 1);
    assert!(locks.iter().all(|lock| *lock == locks[0]), "{locks:#?}");
    assert!(p.root().join("build/dev/core/lib/libcore.a").is_file());
    assert!(!p.files_below("build/dev/core").iter().any(|path| path.contains("as-")));
}

#[test]
fn an_optional_dependency_one_member_switches_on_is_there_for_the_others() {
    let p = workspace();
    let gcc = gcc(&p);
    p.fracht("build -p a").toolchain(&gcc).assert().success();
    assert_eq!(compiled(&gcc, "/gz.cpp").len(), 1, "`b` switches on `packed` of `zip`");
    p.fracht("tree -p a")
        .assert()
        .success()
        .stdout_has("└── zip 1.0.0 (default) features: default, fast, packed, small")
        .stdout_has("    └── gz 1.0.0 (default)");
}

#[test]
fn command_line_features_build_apart_and_leave_the_plain_build_in_place() {
    let p = workspace();
    let gcc = gcc(&p);
    p.fracht("build --workspace").toolchain(&gcc).assert().success();
    gcc.clear_invocations();
    p.fracht("build -p a --features tiny").toolchain(&gcc).assert().success();
    assert_eq!(compiled(&gcc, "/zip.cpp"), ["-DZIP_FAST -DZIP_SMALL -DZIP_TINY"]);
    gcc.clear_invocations();
    for command in ["build -p b", "build -p a --features tiny", "build -p core"] {
        p.fracht(command).toolchain(&gcc).assert().success();
    }
    p.fracht("build -p a").toolchain(&gcc).assert().success();
    assert_eq!(compiled(&gcc, "/zip.cpp"), Vec::<String>::new());
    assert_eq!(compiled(&gcc, "/core.cpp"), Vec::<String>::new());
}

#[test]
fn the_dev_dependencies_of_a_member_change_its_own_tests_only() {
    let p = workspace();
    let gcc = gcc(&p);
    p.fracht("build --workspace").toolchain(&gcc).assert().success();
    gcc.clear_invocations();
    p.fracht("test -p a").toolchain(&gcc).assert().success();
    assert_eq!(compiled(&gcc, "/zip.cpp"), Vec::<String>::new(), "not the tests of `b`");
    p.fracht("test -p b").toolchain(&gcc).assert().success();
    assert_eq!(compiled(&gcc, "/zip.cpp"), ["-DZIP_FAST -DZIP_SMALL -DZIP_TINY"]);
    gcc.clear_invocations();
    p.fracht("build --workspace").toolchain(&gcc).assert().success();
    p.fracht("test --workspace").toolchain(&gcc).assert().success();
    assert_eq!(compiled(&gcc, "/zip.cpp"), Vec::<String>::new());
}

#[test]
fn metadata_and_the_compile_database_show_the_unified_features() {
    let p = workspace();
    let gcc = gcc(&p);
    p.fracht("build -p core").toolchain(&gcc).assert().success();
    assert_eq!(compiled(&gcc, "/core.cpp"), ["-DCORE_QUICK"], "`a` asks for `quick`");
    let database = p.read("build/compile_commands.json");
    assert!(database.contains("CORE_QUICK"), "{database}");
    let core = p.fracht("metadata").dir(p.root().join("core")).assert().success().stdout_json();
    assert_eq!(core["build"]["features"], serde_json::json!(["quick"]));
}
