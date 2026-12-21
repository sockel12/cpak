use fracht_testkit::fakecc::{self, FAILING_PROGRAMS};
use fracht_testkit::{Project, package, project};

const MANIFEST: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                        [dev-dependencies]\ngoogletest = \"1\"\n";
const PE_PACK: &str = "\n[[bin]]\nname = \"pe_pack\"\nsources = [\"tools/pack/**\"]\n";
const LONG: &str = "\n[[test]]\nname = \"long\"\nsources = [\"tests/long/**\"]\n";
const INCLUDE: &str = "#include \"app/app.hpp\"\n";

/// The package `app` with a program in `src/bin/zip.cpp`, one in
/// `src/bin/pack/`, one of `[[bin]]` in `tools/pack/` and a `[[test]]` `long`.
fn app_with_programs() -> Project {
    package("app")
        .file("Fracht.toml", &format!("{MANIFEST}{PE_PACK}{LONG}"))
        .file("src/bin/zip.cpp", &format!("{INCLUDE}int main() {{ return answer() - 42; }}\n"))
        .file("src/bin/pack/main.cpp", "#include \"util.hpp\"\nint main() { return util(); }\n")
        .file("src/bin/pack/util.hpp", "#pragma once\nint util();\n")
        .file("src/bin/pack/util.cpp", "int util() { return 0; }\n")
        .file("tools/pack/main.cpp", &format!("{INCLUDE}#include \"util.hpp\"\nint main() {{}}\n"))
        .file("tools/pack/util.hpp", "#pragma once\n")
        .file("tools/pack/util.cpp", "int util() { return 1; }\n")
        .file("tools/unrelated.cpp", "int unrelated() { return 2; }\n")
        .file("tests/long/long_test.cpp", &format!("{INCLUDE}#include <gtest/gtest.h>\n"))
        .build()
}

#[test]
fn build_links_every_program_with_the_library() {
    let p = app_with_programs();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling app src/bin/pack/util.cpp")
        .stderr_has("Compiling app tools/pack/util.cpp")
        .stderr_has("Linking app")
        .stderr_has("Linking pack")
        .stderr_has("Linking zip")
        .stderr_has("Linking pe_pack")
        .stderr_lacks("long_test")
        .stderr_lacks("unrelated");

    for name in ["app", "pack", "zip", "pe_pack"] {
        assert!(p.root().join("build/dev/bin").join(name).is_file(), "{name}");
        let link = gcc.link_of(&format!("build/dev/bin/{name}"));
        let library = p.root().join("build/dev/lib/libapp.a");
        assert!(link.has(library.to_str().unwrap()), "{name}: {:?}", link.args);
    }
    let archive = gcc.invocations().into_iter().find(|call| call.program == "ar").unwrap();
    assert_eq!(archive.args.len(), 3, "only src/app.cpp is library code: {:?}", archive.args);

    let objects: Vec<String> = gcc
        .compilations()
        .iter()
        .filter(|call| call.value_of("-c").is_some_and(|file| file.ends_with("util.cpp")))
        .map(|call| call.value_of("-o").unwrap().to_owned())
        .collect();
    assert_eq!(objects.len(), 2);
    assert_ne!(objects[0], objects[1], "two programs with a util.cpp each");

    let tool = gcc.compilation_of("tools/pack/main.cpp");
    assert!(tool.has("-Wall"), "{:?}", tool.args);
    let src = p.root().join("src");
    assert!(tool.args.iter().any(|arg| arg == src.to_str().unwrap()), "{:?}", tool.args);
}

#[test]
fn run_needs_a_choice_among_several_programs() {
    let p = app_with_programs();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("run")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: package `app` has several programs: app, pack, zip, pe_pack")
        .stderr_has("  choose one with `fracht run --bin <name>`");
    assert!(gcc.compilations().is_empty());

    p.fracht("run --bin zip -- one two")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Running build/dev/bin/zip")
        .stdout_has("fake program zip one two");
    p.fracht("run --bin app").toolchain(&gcc).assert().success().stdout_has("fake program app ");
    p.fracht("run --bin pe_pack")
        .toolchain(&gcc)
        .assert()
        .success()
        .stdout_has("fake program pe_pack ");
    p.fracht("run --bin zap")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: package `app` has no program `zap`")
        .stderr_has("  its programs: app, pack, zip, pe_pack");
}

#[test]
fn only_program_runs_whatever_its_origin_and_a_package_of_programs_needs_no_library() {
    let p = project()
        .file("Fracht.toml", MANIFEST)
        .file("include/.keep", "")
        .file("tests/.keep", "")
        .file("src/bin/tool.cpp", "int main() {}\n")
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("run -- x")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_lacks("Archiving")
        .stdout_has("fake program tool x");

    p.write("Fracht.toml", &format!("{MANIFEST}{PE_PACK}"));
    p.write("tools/pack/main.cpp", "int main() {}\n");
    std::fs::remove_file(p.root().join("src/bin/tool.cpp")).unwrap();
    p.fracht("run").toolchain(&gcc).assert().success().stdout_has("fake program pe_pack");

    std::fs::remove_dir_all(p.root().join("tools")).unwrap();
    p.write("Fracht.toml", MANIFEST);
    p.fracht("run")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: package `app` has no program to run")
        .stderr_has(
            "  add src/main.cpp or src/bin/<name>.cpp to get one; Fracht.toml needs no change",
        );
}

#[test]
fn test_runs_every_test_program_with_the_filter_and_the_arguments() {
    let p = app_with_programs();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test Answer -- --gtest_repeat=2")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Linking app-tests")
        .stderr_has("Linking app-long-tests")
        .stderr_has("Running build/dev/bin/app-tests")
        .stderr_has("Running build/dev/bin/app-long-tests")
        .stdout_has("fake program app-tests --gtest_filter=*Answer* --gtest_repeat=2")
        .stdout_has("fake program app-long-tests --gtest_filter=*Answer* --gtest_repeat=2");
    let link = gcc.link_of("build/dev/bin/app-long-tests");
    assert!(link.args.iter().any(|arg| arg.ends_with("/libapp.a")), "{:?}", link.args);
    assert!(link.args.iter().any(|arg| arg.ends_with("/libgoogletest.a")), "{:?}", link.args);
    let default = gcc.link_of("build/dev/bin/app-tests");
    assert!(!default.args.iter().any(|arg| arg.contains("long_test")), "{:?}", default.args);

    let run = p.fracht("test --test long").toolchain(&gcc).assert().success();
    let run = run.stdout_has("fake program app-long-tests").stdout_lacks("app-tests ");
    run.stderr_lacks("Running build/dev/bin/app-tests");
    p.fracht("test --test app")
        .toolchain(&gcc)
        .assert()
        .success()
        .stdout_has("fake program app-tests")
        .stdout_lacks("app-long-tests");
    p.fracht("test --test lang")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: package `app` has no test program `lang`")
        .stderr_has("  its test programs: app, long");
}

#[test]
fn test_runs_all_test_programs_before_it_fails() {
    let p = app_with_programs();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test")
        .toolchain(&gcc)
        .env(FAILING_PROGRAMS, "app-tests")
        .assert()
        .failure()
        .stdout_has("fake program app-tests")
        .stdout_has("fake program app-long-tests")
        .stderr_has("error: 1 of 2 test programs failed")
        .stderr_has("  build/dev/bin/app-tests (exit status: 3)");

    let failed = p.fracht("test --test app").toolchain(&gcc).env(FAILING_PROGRAMS, "app-tests");
    let status = failed.assert().failure();
    assert_eq!(status.code(), Some(3), "one test program passes its exit code through");
}

#[test]
fn compile_database_tidy_fmt_and_package_cover_every_program() {
    let p = app_with_programs();
    p.write("tools/pack/util.cpp", "// UNFORMATTED\nint util() { return 1; }\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("compdb").toolchain(&gcc).assert().success();
    let database = p.read("build/compile_commands.json");
    for file in [
        "src/bin/zip.cpp",
        "src/bin/pack/util.cpp",
        "tools/pack/main.cpp",
        "tests/long/long_test.cpp",
        "tests/app_test.cpp",
    ] {
        assert!(database.contains(&p.root().join(file).display().to_string()), "{file}");
    }
    assert!(!database.contains("unrelated.cpp"));

    let tools = p.install_tools(fakecc::clang_tools("18.1.8"));
    p.fracht("tidy").toolchain(&gcc).clang_tools(&tools).assert().success();
    let tidied = tools.tidied_sources();
    for file in ["zip.cpp", "long_test.cpp", "app_test.cpp"] {
        assert!(tidied.contains(&file.to_owned()), "{file}: {tidied:?}");
    }
    assert_eq!(tidied.iter().filter(|file| *file == "main.cpp").count(), 3, "{tidied:?}");
    assert_eq!(tidied.iter().filter(|file| *file == "util.cpp").count(), 2, "{tidied:?}");

    p.fracht("fmt --check")
        .clang_tools(&tools)
        .assert()
        .failure()
        .stdout_has("tools/pack/util.cpp");
    p.fracht("fmt").clang_tools(&tools).assert().success();
    assert!(!p.read("tools/pack/util.cpp").contains("UNFORMATTED"));

    let listed = p.fracht("package --list").assert().success();
    let listed = listed
        .stdout_has("src/bin/zip.cpp")
        .stdout_has("src/bin/pack/util.hpp")
        .stdout_has("tools/pack/main.cpp")
        .stdout_has("tools/pack/util.hpp")
        .stdout_has("tests/long/long_test.cpp");
    listed.stdout_lacks("tools/unrelated.cpp");
}

#[test]
fn include_rule_covers_programs_on_build_and_test_programs_on_test() {
    let p = app_with_programs();
    p.write("tools/pack/main.cpp", "#include <app/app.hpp>\nint main() {}\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().failure().stderr_has(
        "tools/pack/main.cpp:1: write #include \"app/app.hpp\" instead of <app/app.hpp>",
    );

    p.write("tools/pack/main.cpp", "int main() {}\n");
    p.write("tests/long/long_test.cpp", "#include <app/app.hpp>\n");
    p.fracht("build").toolchain(&gcc).assert().success();
    p.fracht("test").toolchain(&gcc).assert().failure().stderr_has(
        "tests/long/long_test.cpp:1: write #include \"app/app.hpp\" instead of <app/app.hpp>",
    );
}

#[test]
fn clashes_are_reported_with_both_sides() {
    let p = app_with_programs();
    p.write("src/bin/zip/main.cpp", "int main() {}\n");
    p.fracht("build").assert().failure().stderr_has(
        "error: package `app`: two programs are named `zip`: the program `zip` of src/bin/zip.cpp \
         and the program `zip` of src/bin/zip/",
    );
    std::fs::remove_dir_all(p.root().join("src/bin/zip")).unwrap();

    p.write(
        "Fracht.toml",
        &format!("{MANIFEST}{PE_PACK}\n[[bin]]\nname = \"tool\"\nsources = [\"tools/**\"]\n"),
    );
    p.fracht("build").assert().failure().stderr_has(
        "error: package `app`: tools/pack/main.cpp belongs to [[bin]] `pe_pack` and to [[bin]] `tool`",
    );

    p.write(
        "Fracht.toml",
        &format!("{MANIFEST}{}", PE_PACK.replace("tools/pack/**", "tool/pack/**")),
    );
    p.fracht("build").assert().failure().stderr_has(
        "error: package `app`: [[bin]] `pe_pack` has the pattern `tool/pack/**`, \
         which matches none of the package's source files",
    );
}

#[test]
fn a_pattern_full_of_stars_is_answered_at_once() {
    let pattern = format!("src/{}b.cpp", "*a".repeat(10));
    let p = package("app")
        .file(
            "Fracht.toml",
            &format!("{MANIFEST}\n[[bin]]\nname = \"tool\"\nsources = [\"{pattern}\"]\n"),
        )
        .file(&format!("src/{}.cpp", "a".repeat(40)), "int a() { return 0; }\n")
        .build();
    p.fracht("build").assert().failure().stderr_has(&format!(
        "error: package `app`: [[bin]] `tool` has the pattern `{pattern}`, \
         which matches none of the package's source files"
    ));
}

#[test]
fn programs_of_a_dependency_are_never_built() {
    let manifest = format!("{MANIFEST}\n[dependencies]\nlib = {{ path = \"../lib\" }}\n");
    let p = package("app").file("Fracht.toml", &manifest).build();
    p.write(
        "../lib/Fracht.toml",
        &format!(
            "[package]\nname = \"lib\"\nversion = \"1.0.0\"\ncxx-std = \"17\"\n\n\
             [[bin]]\nname = \"helper\"\nsources = [\"tools/helper.cpp\"]\n{LONG}"
        ),
    );
    p.write("../lib/include/lib/lib.hpp", "#pragma once\n");
    p.write("../lib/src/lib.cpp", "int lib() { return 0; }\n");
    p.write("../lib/src/main.cpp", "int main() {}\n");
    p.write("../lib/src/bin/tool.cpp", "int main() {}\n");
    p.write("../lib/tools/helper.cpp", "int main() {}\n");
    p.write("../lib/tests/lib_test.cpp", "\n");
    p.write("../lib/tests/long/long_test.cpp", "\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Archiving liblib.a")
        .stderr_lacks("Linking tool")
        .stderr_lacks("Linking helper")
        .stderr_lacks("Linking lib")
        .stderr_lacks("Linking lib-");
    let compiled: Vec<String> = gcc
        .compilations()
        .iter()
        .filter_map(|call| call.value_of("-c").map(str::to_owned))
        .filter(|file| file.contains("/lib/"))
        .collect();
    assert_eq!(compiled.len(), 1, "{compiled:?}");
    assert!(compiled[0].ends_with("/lib/src/lib.cpp"), "{compiled:?}");
    let archive = gcc
        .invocations()
        .into_iter()
        .find(|call| call.program == "ar" && call.args.iter().any(|arg| arg.ends_with("liblib.a")));
    assert_eq!(archive.unwrap().args.len(), 3, "the programs are no library code");
}

#[test]
fn links_to_nothing_and_link_loops_do_not_stop_the_build() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [[bin]]\nname = \"tool\"\nsources = [\"tools/*.cpp\"]\n\n\
                    [[bin]]\nname = \"top\"\nsources = [\"top.cpp\"]\n";
    let p = package("app")
        .file("Fracht.toml", manifest)
        .file("tools/t.cpp", "int main() {}\n")
        .file("top.cpp", "int main() {}\n")
        .build();
    let link = |target: &str, link: &str| {
        std::os::unix::fs::symlink(target, p.root().join(link)).unwrap();
    };
    link("build/compile_commands.json", "compile_commands.json");
    link("elsewhere", "src/notes.txt");
    link("../src", "src/loop");
    link("../tools", "tools/again");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Linking tool")
        .stderr_has("Linking top")
        .stderr_lacks("loop/");
    p.fracht("compdb").toolchain(&gcc).assert().success();
    assert!(p.root().join("compile_commands.json").is_file());
}

#[test]
fn program_written_in_c_is_linked_with_the_c_compiler() {
    let manifest =
        "[package]\nname = \"cjson\"\nversion = \"1.7.18\"\ncxx-std = \"11\"\nc-std = \"99\"\n";
    let p = project()
        .file("Fracht.toml", manifest)
        .file("include/cjson/cjson.h", "int parse(void);\n")
        .file("src/cjson.c", "int parse(void) { return 0; }\n")
        .file("src/main.c", "int main(void) { return 0; }\n")
        .file("src/bin/dump.c", "int main(void) { return 0; }\n")
        .file("tests/.keep", "")
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("Linking cjson");

    for name in ["cjson", "dump"] {
        let link = gcc.link_of(&format!("build/dev/bin/{name}"));
        assert_eq!(link.program, "gcc", "{name}: no C++ runtime for C");
    }
    let archive = gcc.invocations().into_iter().find(|call| call.program == "ar").unwrap();
    assert_eq!(archive.args.len(), 3, "main.c is not library code: {:?}", archive.args);

    p.write("src/main.cpp", "int main() {}\n");
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("src/main.c and src/main.cpp are both the main source of the program `cjson`");
}
