use fracht_testkit::fakecc;
use fracht_testkit::{machine, package, project};

#[test]
fn build_compiles_archives_and_links() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling app src/app.cpp")
        .stderr_has("Archiving libapp.a")
        .stderr_has("Linking app")
        .stderr_has("Finished dev profile in [..]s");

    let compile = gcc.compilation_of("src/app.cpp");
    assert!(
        compile.has("-std=c++17")
            && compile.has("-O0")
            && compile.has("-g")
            && compile.has("-Wall")
    );
    assert_eq!(compile.value_of("-iquote"), Some(p.root().join("include").to_str().unwrap()));
    assert_eq!(compile.cwd, p.root());
    assert!(p.root().join("build/dev/bin/app").is_file());
    assert_eq!(gcc.compiled_sources(), ["app.cpp", "main.cpp"], "`build` leaves the tests alone");
}

#[test]
fn run_passes_arguments_and_the_exit_code_through() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("run -- one two")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Running build/dev/bin/app")
        .stdout_has("fake program app one two");
}

#[test]
fn library_has_nothing_to_run() {
    let p = package("app").build();
    std::fs::remove_file(p.root().join("src/main.cpp")).unwrap();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("run")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("package `app` has no program to run");
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("Archiving libapp.a");
}

#[test]
fn test_builds_googletest_in_the_project_and_runs_the_test_program() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test Answer")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling googletest googletest/src/gtest-all.cc")
        .stdout_has("fake program app-tests --gtest_filter=*Answer*");

    let test = gcc.compilation_of("tests/app_test.cpp");
    let is_gtest_include = |arg: &String| {
        arg.contains("/src/builtin/googletest-1.18.0-") && arg.ends_with("/googletest/include")
    };
    assert!(test.args.iter().any(is_gtest_include), "{:?}", test.args);
    assert!(gcc.compilation_of("gtest-all.cc").has("-w"), "a dependency's warnings are not shown");

    let object = gcc.compilation_of("gtest-all.cc").value_of("-o").unwrap().to_owned();
    assert!(object.contains("/project/build/dev/deps/googletest-1.18.0-"), "{object}");

    gcc.clear_invocations();
    p.fracht("test -- --gtest_repeat=2")
        .toolchain(&gcc)
        .assert()
        .success()
        .stdout_has("fake program app-tests --gtest_repeat=2");
    assert!(gcc.compilations().is_empty(), "{:?}", gcc.compiled_sources());

    p.fracht("clean").assert().success();
    p.fracht("test").toolchain(&gcc).assert().success();
    assert!(gcc.compiled_sources().contains(&"gtest-all.cc".to_owned()));
}

#[test]
fn second_build_does_nothing_and_a_changed_header_rebuilds_its_users() {
    let p = package("app")
        .file("src/detail.hpp", "#pragma once\n")
        .file(
            "src/app.cpp",
            "#include \"app/app.hpp\"\n#include \"detail.hpp\"\nint answer() { return 42; }\n",
        )
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();

    gcc.clear_invocations();
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_lacks("Compiling")
        .stderr_lacks("Linking");
    assert!(gcc.compilations().is_empty());

    p.write("src/detail.hpp", "#pragma once\n// changed\n");
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("Linking app");
    assert_eq!(gcc.compiled_sources(), ["app.cpp"], "only the file that includes the header");

    gcc.clear_invocations();
    p.write("include/app/app.hpp", "#pragma once\nint answer();\n// changed\n");
    p.fracht("build").toolchain(&gcc).assert().success();
    assert_eq!(gcc.compiled_sources(), ["app.cpp", "main.cpp"]);
}

#[test]
fn a_fake_compiler_installed_twice_still_runs() {
    let p = package("app").build();
    p.install(fakecc::gcc("13.2.0"));
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
}

fn edited_while_compiling() -> fracht_testkit::Project {
    project()
        .file("Fracht.toml", "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n")
        .file("include/app/app.hpp", "#pragma once\n")
        .file("src/main.cpp", "#include \"app/app.hpp\"\nint main() {}\n")
        .file("tests/.keep", "")
        .build()
}

#[test]
fn a_source_edited_while_it_is_compiled_is_compiled_again() {
    let p = edited_while_compiling();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let source = p.root().join("src/main.cpp");
    gcc.edit_while_compiling(&source);
    p.fracht("build").toolchain(&gcc).assert().success();
    gcc.stop_editing();

    gcc.clear_invocations();
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("Compiling app");
    assert_eq!(gcc.compiled_sources(), ["main.cpp"]);

    gcc.clear_invocations();
    p.fracht("build").toolchain(&gcc).assert().success();
    assert!(gcc.compilations().is_empty());
}

#[test]
fn a_header_edited_while_its_user_is_compiled_compiles_the_user_again() {
    let header = |p: &fracht_testkit::Project| p.root().join("include/app/app.hpp");
    // The first build learns of the header only from the compiler; the second knows it already.
    let p = edited_while_compiling();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    gcc.edit_while_compiling(&header(&p));
    p.fracht("build").toolchain(&gcc).assert().success();
    gcc.stop_editing();
    gcc.clear_invocations();
    p.fracht("build").toolchain(&gcc).assert().success();
    assert_eq!(gcc.compiled_sources(), ["main.cpp"], "a header the build did not know");

    p.write("src/main.cpp", "#include \"app/app.hpp\"\nint main() { return 0; }\n");
    gcc.edit_while_compiling(&header(&p));
    p.fracht("build").toolchain(&gcc).assert().success();
    gcc.stop_editing();
    gcc.clear_invocations();
    p.fracht("build").toolchain(&gcc).assert().success();
    assert_eq!(gcc.compiled_sources(), ["main.cpp"], "a header the build knew");

    gcc.clear_invocations();
    p.fracht("build").toolchain(&gcc).assert().success();
    assert!(gcc.compilations().is_empty());
}

#[test]
fn deleted_source_leaves_the_library() {
    let p = package("app").file("src/extra.cpp", "int extra() { return 1; }\n").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    std::fs::remove_file(p.root().join("src/extra.cpp")).unwrap();

    gcc.clear_invocations();
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("Archiving libapp.a");
    let archive = gcc.invocations().into_iter().find(|call| call.program == "ar").unwrap();
    assert!(!archive.args.iter().any(|arg| arg.contains("extra")), "{:?}", archive.args);
}

#[test]
fn compiler_error_fails_the_build_and_shows_the_diagnostic() {
    let p = package("app").file("src/app.cpp", "#error this cannot work\n").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("src/app.cpp:1:2: error: this cannot work")
        .stderr_has("error: Compiling app src/app.cpp failed (exit status: 1)")
        .stderr_lacks("Finished");
    assert!(!p.root().join("build/dev/bin/app").exists());
}

#[test]
fn compiler_warning_is_shown_and_verbose_shows_commands() {
    let p = package("app").file("src/main.cpp", "#warning be careful\nint main() {}\n").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build -v")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("src/main.cpp:1:2: warning: be careful")
        .stderr_has("Running `[..]g++ -std=c++17 [..] -c [..]src/main.cpp -o [..]main.cpp.o`");
}

#[test]
fn own_header_in_angle_brackets_is_rejected_before_compiling() {
    let p = package("app")
        .file("src/main.cpp", "#include <vector>\n#include <app/app.hpp>\nint main() {}\n")
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: headers of the package itself must be included with quotes")
        .stderr_has("src/main.cpp:2: write #include \"app/app.hpp\" instead of <app/app.hpp>");
    assert!(gcc.invocations().is_empty());
}

#[test]
fn own_header_in_angle_brackets_in_a_comment_or_disabled_code_is_no_error() {
    let main = "#include \"app/app.hpp\"\n/*\n#include <app/app.hpp>\n*/\n\
                #if 0\n#include <app/app.hpp>\n#endif\nint main() {}\n";
    let p = package("app").file("src/main.cpp", main).build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
}

#[test]
fn own_header_in_angle_brackets_in_a_test_concerns_only_the_commands_that_compile_tests() {
    let p = package("app").file("tests/app_test.cpp", "#include <app/app.hpp>\n").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    p.fracht("compdb").toolchain(&gcc).assert().success();

    gcc.clear_invocations();
    p.fracht("test")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: headers of the package itself must be included with quotes")
        .stderr_has(
            "tests/app_test.cpp:1: write #include \"app/app.hpp\" instead of <app/app.hpp>",
        );
    assert!(gcc.compilations().is_empty());

    let tools = p.install_tools(fakecc::clang_tools("18.1.8"));
    p.fracht("tidy").toolchain(&gcc).clang_tools(&tools).assert().failure().stderr_has(
        "tests/app_test.cpp:1: write #include \"app/app.hpp\" instead of <app/app.hpp>",
    );
    assert!(tools.runs().is_empty());
}

#[test]
fn package_without_the_fixed_directories_is_rejected() {
    let p = project()
        .file("Fracht.toml", "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n")
        .file("src/main.cpp", "int main() {}\n")
        .file("include/app/app.hpp", "")
        .build();
    p.fracht("build")
        .assert()
        .failure()
        .stderr_has("package `app` has no `tests/` directory")
        .stderr_has("`fracht init` creates what is missing");
    p.fracht("init").assert().success();
    assert!(p.root().join("tests").is_dir());
}

#[test]
fn commands_work_from_a_subdirectory_and_outside_a_package_they_explain() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("-C src build").toolchain(&gcc).assert().success();
    assert!(p.root().join("build/dev/bin/app").is_file());

    project()
        .build()
        .fracht("build")
        .assert()
        .failure()
        .stderr_has("error: no Fracht.toml in [..] or any directory above it");
}

#[test]
fn manifest_error_names_file_and_line() {
    let p = package("app")
        .file("Fracht.toml", "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"15\"\n")
        .build();
    p.fracht("build")
        .assert()
        .failure()
        .stderr_has("Fracht.toml: [..]")
        .stderr_has("unknown C++ standard `15`");
}

#[test]
fn compiler_too_old_for_the_standard_is_explained() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("4.4.7"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has(
            "error: GCC 4.4.7 ([..]g++) does not support C++17, which this package requires",
        )
        .stderr_has("the newest standard it accepts is C++11, and that only partially")
        .stderr_has("set CXX to a newer compiler or lower `cxx-std` in the manifest");
    assert!(gcc.compilations().is_empty());
}

#[test]
fn draft_standard_is_used_with_a_warning() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"11\"\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    let gcc = p.install(fakecc::gcc("4.4.7"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("warning: GCC 4.4.7 knows C++11 only as a draft (-std=c++0x)")
        .stderr_has("an older release of it can be chosen with a range such as \"~1.8\"");
    assert!(gcc.compilation_of("src/app.cpp").has("-std=c++0x"));

    p.write("Fracht.toml", &format!("{manifest}\n[dev-dependencies]\ngoogletest = \"~1.8\"\n"));
    p.fracht("test").toolchain(&gcc).assert().success();
    for file in ["gtest-all.cc", "tests/app_test.cpp"] {
        let compile = gcc.compilation_of(file);
        assert!(compile.has("-DGTEST_LANG_CXX11=0"), "{:?}", compile.args);
    }
}

#[test]
fn clang_is_recognized_and_missing_compilers_are_reported() {
    let p = package("app").build();
    let clang = p.install(fakecc::clang("18.1.0"));
    p.fracht("build").toolchain(&clang).assert().success();
    assert_eq!(clang.compilation_of("src/app.cpp").program, "clang++");

    p.fracht("build")
        .env("CXX", "no-such-compiler")
        .assert()
        .failure()
        .stderr_has("error: CXX is set to `no-such-compiler`, which does not exist");
    p.fracht("build")
        .env("PATH", p.root())
        .assert()
        .failure()
        .stderr_has("error: no C++ compiler found");
    p.fracht("build")
        .env("CXX", fracht_testkit::fracht_program())
        .assert()
        .failure()
        .stderr_has("error: [..]/fracht does not behave like a C++ compiler");
}

#[test]
fn release_profile_and_build_settings_reach_the_command_lines() {
    let manifest = r#"
[package]
name = "app"
version = "0.1.0"
cxx-std = "20"

[build]
defines = ["APP_FAST=1"]
flags = ["-fno-rtti"]
link-flags = ["-rdynamic"]

[exports]
system-libs = ["m"]

[profile.release]
opt-level = 3
link = "static"
"#;
    let p = package("app").file("Fracht.toml", manifest).build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build --release -j 1")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Finished release profile");

    let compile = gcc.compilation_of("src/app.cpp");
    for expected in ["-std=c++20", "-O3", "-DNDEBUG", "-DAPP_FAST=1", "-fno-rtti"] {
        assert!(compile.has(expected), "{expected} is missing from {:?}", compile.args);
    }
    assert!(!compile.has("-g"));
    let link = gcc.invocations().into_iter().rfind(|call| call.program == "g++").unwrap();
    assert_eq!(link.value_of("-o"), Some(p.root().join("build/release/bin/app").to_str().unwrap()));
    for expected in ["-static", "-rdynamic", "-lm"] {
        assert!(link.has(expected), "{expected} is missing from {:?}", link.args);
    }
}

#[test]
fn compdb_describes_every_source_without_compiling() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("compdb")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Wrote [..]build/compile_commands.json");
    assert!(gcc.compilations().is_empty());

    let database: serde_json::Value =
        serde_json::from_str(&p.read("build/compile_commands.json")).unwrap();
    let entries = database.as_array().unwrap();
    let files: Vec<&str> = entries.iter().map(|entry| entry["file"].as_str().unwrap()).collect();
    for expected in ["src/app.cpp", "src/main.cpp", "tests/app_test.cpp", "gtest-all.cc"] {
        assert!(
            files.iter().any(|file| file.ends_with(expected)),
            "{expected} is missing from {files:?}"
        );
    }
    let test = entries
        .iter()
        .find(|entry| entry["file"].as_str().unwrap().ends_with("app_test.cpp"))
        .unwrap();
    assert_eq!(test["directory"].as_str().unwrap(), p.root().to_str().unwrap());
    let arguments: Vec<&str> =
        test["arguments"].as_array().unwrap().iter().map(|arg| arg.as_str().unwrap()).collect();
    assert_eq!(arguments[0], gcc.cxx().to_str().unwrap());
    assert!(arguments.contains(&"-isystem") && arguments.contains(&"-std=c++17"), "{arguments:?}");
}

#[test]
fn clean_removes_the_build_directory() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    p.fracht("clean").assert().success().stderr_has("Removed [..]build");
    assert!(!p.root().join("build").exists());
    p.fracht("clean").assert().success();
}

#[test]
fn clean_keeps_a_cmake_project_and_user_files_below_build() {
    let manifest = "[package]\nname = \"zs\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
                    [build]\nsystem = \"cmake\"\n\n[build.cmake]\nsource-dir = \"build/cmake\"\n\n\
                    [exports]\nlibs = [\"zs\"]\n";
    let lists = "project(zs C)\n# installs: lib/libzs.a\n# installs: include/zs.h\n";
    let p = project()
        .file("Fracht.toml", manifest)
        .file("build/cmake/CMakeLists.txt", lists)
        .file("build/notes.txt", "mine\n")
        .file("lib/zs.c", "int zs(void) { return 1; }\n")
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success();
    p.fracht("package").assert().success();
    for output in ["dev", "compile_commands.json", ".lock", "package"] {
        assert!(p.root().join("build").join(output).exists(), "{output}");
    }

    p.fracht("clean").assert().success().stderr_has(
        "Removed the build output in [..]build; kept cmake, notes.txt, which fracht did not write",
    );
    assert_eq!(p.read("build/cmake/CMakeLists.txt"), lists);
    assert_eq!(p.read("build/notes.txt"), "mine\n");
    for output in ["dev", "compile_commands.json", ".lock", "package"] {
        assert!(!p.root().join("build").join(output).exists(), "{output}");
    }
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success().stderr_has("Configuring zs");
}

#[test]
fn clean_does_not_follow_build_out_of_the_package() {
    let p = package("app").build();
    p.write("../elsewhere/dev/keep.txt", "kept\n");
    std::os::unix::fs::symlink(p.root().join("../elsewhere"), p.root().join("build")).unwrap();
    p.fracht("clean").assert().success().stderr_has(
        "warning: [..]build leads out of the package, so fracht did not write it; left it alone",
    );
    assert_eq!(p.read("../elsewhere/dev/keep.txt"), "kept\n");

    std::fs::remove_file(p.root().join("build")).unwrap();
    p.write("build", "a file\n");
    p.fracht("clean")
        .assert()
        .failure()
        .stderr_has("[..]build is not a directory, but fracht keeps");
    assert_eq!(p.read("build"), "a file\n");

    std::fs::remove_file(p.root().join("build")).unwrap();
    p.write("out/dev/old.o", "");
    std::os::unix::fs::symlink("out", p.root().join("build")).unwrap();
    p.fracht("clean").assert().success().stderr_has("Removed the build output in [..]build");
    assert!(p.root().join("build").is_symlink() && !p.root().join("out/dev").exists());
}

#[test]
fn dry_run_prints_the_commands_and_runs_none() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build --dry-run")
        .toolchain(&gcc)
        .assert()
        .success()
        .stdout_has("[..]/g++ -std=c++17 -O0 -g -Wall -Wextra [..] -c [..]/src/app.cpp -o [..]")
        .stdout_has("[..]/ar rcs [..]/build/dev/lib/libapp.a [..]")
        .stdout_has("[..]/g++ [..] -o [..]/build/dev/bin/app");
    assert!(gcc.compilations().is_empty());
    assert!(!p.root().join("build/dev").exists());
}

#[test]
fn excluded_files_are_packaged_and_formatted_but_not_compiled_or_checked() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dev-dependencies]\ngoogletest = \"1\"\n\n\
                    [build]\nexclude = [\"src/legacy/**\", \"tests/slow_test.cpp\"]\n";
    let p = package("app")
        .file("Fracht.toml", manifest)
        .file("src/legacy/old.cpp", "#include <app/app.hpp>\n// UNFORMATTED\n")
        .file("tests/slow_test.cpp", "#include <app/app.hpp>\n")
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test").toolchain(&gcc).assert().success().stderr_lacks("old.cpp");
    let compiled = gcc.compiled_sources();
    assert!(compiled.contains(&"app_test.cpp".to_owned()), "{compiled:?}");
    assert!(!compiled.iter().any(|file| file == "old.cpp" || file == "slow_test.cpp"));

    let database = p.read("build/compile_commands.json");
    assert!(database.contains("app_test.cpp"), "{database}");
    assert!(!database.contains("old.cpp") && !database.contains("slow_test.cpp"), "{database}");

    let tools = p.install_tools(fakecc::clang_tools("18.1.8"));
    p.fracht("tidy").toolchain(&gcc).clang_tools(&tools).assert().success();
    assert_eq!(tools.tidied_sources(), ["app.cpp", "app_test.cpp", "main.cpp"]);
    p.fracht("fmt").clang_tools(&tools).assert().success();
    assert!(p.read("src/legacy/old.cpp").contains("FORMATTED"));
    assert!(!p.read("src/legacy/old.cpp").contains("UNFORMATTED"));

    p.fracht("package --list")
        .assert()
        .success()
        .stdout_has("src/legacy/old.cpp")
        .stdout_has("tests/slow_test.cpp");
}

#[test]
fn exclude_pattern_that_matches_no_source_is_an_error() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [build]\nexclude = [\"src/*.cpp\", \"src/legasy/**\"]\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has(
            "error: `exclude` under [build] of package `app` has the pattern `src/legasy/**`, \
             which matches none of its sources",
        )
        .stderr_has("  patterns are relative to [..]/project, [..]");
    assert!(gcc.invocations().is_empty());

    p.write("Fracht.toml", &manifest.replace("src/legasy/**", "../src/app.cpp"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("Fracht.toml: TOML parse error at line 7[..]")
        .stderr_has("`../src/app.cpp` leaves the package through `..`");
}

#[test]
fn clean_and_compdb_wait_for_a_build_that_uses_the_directory() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    for command in ["compdb", "clean"] {
        let lock = std::fs::File::open(p.root().join("build/.lock")).unwrap();
        lock.lock().unwrap();
        let mut waiting = p.fracht(command).toolchain(&gcc).spawn();
        waiting.wait_for_stderr("Blocking waiting for another build of this directory");
        drop(lock);
        waiting.finish().success();
    }
    assert!(!p.root().join("build").exists());
}

#[test]
fn a_build_that_waited_while_clean_removed_the_lock_file_locks_the_new_one() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    let lock_path = p.root().join("build/.lock");
    let lock = std::fs::File::open(&lock_path).unwrap();
    lock.lock().unwrap();
    let mut waiting = p.fracht("build").toolchain(&gcc).spawn();
    waiting.wait_for_stderr("Blocking waiting for another build of this directory");
    // What `fracht clean` does while it holds the lock.
    std::fs::remove_file(&lock_path).unwrap();
    drop(lock);
    waiting.finish().success();
    assert!(lock_path.is_file(), "the build locked a file that no other build can see");
}

#[test]
fn upper_case_and_plus_extensions_are_compiled_as_cpp() {
    let manifest =
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\nc-std = \"99\"\n";
    let p = package("app")
        .file("Fracht.toml", manifest)
        .file("src/Upper.C", "int up() { return 1; }\n")
        .file("src/plus.c++", "int pp() { return 1; }\n")
        .file("src/LOUD.CPP", "int loud() { return 1; }\n")
        .file("src/plain.c", "int plain(void) { return 1; }\n")
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("Compiling app src/Upper.C");
    for source in ["src/Upper.C", "src/plus.c++", "src/LOUD.CPP"] {
        let compile = gcc.compilation_of(source);
        assert!(compile.program.ends_with("g++") && compile.has("-std=c++17"), "{source}");
    }
    let plain = gcc.compilation_of("src/plain.c");
    assert!(plain.program.ends_with("gcc") && plain.has("-std=c99"), "{:?}", plain.args);
}

#[test]
fn static_runtime_is_refused_when_building_for_macos() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [profile.release]\nlink = \"static-runtime\"\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    let mac = p.install(fakecc::clang("17.0.0").target("arm64-apple-darwin25.1.0"));
    p.fracht("build").toolchain(&mac).assert().success();
    p.fracht("build --release").toolchain(&mac).assert().failure().stderr_has(
        "error: `link = \"static-runtime\"` under [profile.release] is for GNU toolchains, \
             but this build is for macOS",
    );

    let linux = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build --release").toolchain(&linux).assert().success();
    assert!(linux.link_of("bin/app").has("-static-libstdc++"));
}

#[test]
fn empty_define_is_a_manifest_error() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [build]\ndefines = [\"\"]\nflags = [\"-DFROM_FLAGS\"]\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("`defines` under [build] has an empty entry");
    assert!(gcc.invocations().is_empty());
}

#[test]
fn llvm_ar_next_to_a_clang_is_its_archiver() {
    let p = project().build();
    let clang = p.install(fakecc::clang("18.1.8"));
    let llvm_ar = clang.cxx().with_file_name("llvm-ar");
    std::fs::rename(clang.ar(), &llvm_ar).unwrap();
    let doctor = |cxx: &str, path: &str| {
        let doctor = p.fracht("doctor").env("CXX", cxx).env("PATH", path);
        doctor.assert().success().stdout().to_owned()
    };
    let expected = format!("  ar         {}\n", llvm_ar.display());
    let (cxx, path) = (clang.cxx().display().to_string(), "/usr/bin:/bin");
    let shown = doctor(&cxx, path);
    assert!(shown.contains(&expected), "{shown}");

    // `env` stands in for a launcher such as ccache: the archiver is that of the
    // compiler it launches, also when that is named without its directory.
    if machine::env() {
        let shown = doctor(&format!("/usr/bin/env {cxx}"), path);
        assert!(shown.contains(&expected), "{shown}");
        let dir = clang.cxx().parent().unwrap().display().to_string();
        let shown = doctor("/usr/bin/env clang++", &format!("{dir}:/usr/bin:/bin"));
        assert!(shown.contains(&expected), "{shown}");
    }

    let gcc = p.install(fakecc::gcc("13.2.0"));
    std::fs::remove_file(gcc.ar()).unwrap();
    std::fs::write(gcc.cxx().with_file_name("gcc-ar"), "").unwrap();
    let shown = doctor(&gcc.cxx().display().to_string(), "/usr/bin:/bin");
    let ar_line = shown.lines().find(|line| line.starts_with("  ar ")).unwrap_or_default();
    assert!(!ar_line.contains("gcc-ar"), "a GCC without a prefix keeps `ar`: {shown}");
}

#[test]
fn test_passes_the_filter_unchanged_without_googletest() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n";
    let p = package("app")
        .file("Fracht.toml", manifest)
        .file("tests/app_test.cpp", "int main(int, char**) { return 0; }\n")
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test LexicalCast -- --durations yes")
        .toolchain(&gcc)
        .assert()
        .success()
        .stdout_has("fake program app-tests LexicalCast --durations yes")
        .stdout_lacks("gtest");
}

#[test]
fn test_refuses_a_filter_given_twice() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    for args in ["--gtest_filter=Other.*", "--gtest_filter Other.*"] {
        p.fracht(&format!("test Greeting -- {args}"))
            .toolchain(&gcc)
            .assert()
            .failure()
            .stderr_has("error: the test filter was given twice: as `Greeting` and as --gtest_filter after `--`")
            .stderr_lacks("Compiling");
    }
}

/// A source outside the package would put its object, depfile and
/// fingerprint outside the build directory, next to the source.
#[test]
fn a_dependency_cannot_compile_files_outside_itself() {
    let p = package("app")
        .file(
            "Fracht.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
             [dependencies]\ndep = { path = \"../dep\" }\n",
        )
        .build();
    let outside = p.root().with_file_name("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("evil.cpp"), "int evil() { return 1; }\n").unwrap();
    for (key, value) in [
        ("sources", "../outside/evil.cpp".to_owned()),
        ("sources", outside.join("evil.cpp").display().to_string()),
        ("include-dirs", "../outside".to_owned()),
        ("private-include-dirs", outside.display().to_string()),
    ] {
        let list = if key == "sources" {
            format!("[\"a.cpp\", {value:?}]")
        } else {
            format!("[{value:?}]")
        };
        let sources =
            if key == "sources" { String::new() } else { "sources = [\"a.cpp\"]\n".to_owned() };
        p.write(
            "../dep/Fracht.toml",
            &format!(
                "[package]\nname = \"dep\"\nversion = \"1.0.0\"\ncxx-std = \"17\"\n\n\
                 [build]\n{sources}{key} = {list}\n"
            ),
        );
        p.write("../dep/a.cpp", "int a() { return 0; }\n");
        let gcc = p.install(fakecc::gcc("13.2.0"));
        p.fracht("build")
            .toolchain(&gcc)
            .assert()
            .failure()
            .stderr_has(&format!(
                "error: [..]/dep/Fracht.toml: TOML parse error at line {}, column [..]",
                if key == "sources" { 7 } else { 8 }
            ))
            .stderr_has(&format!("[..]`{value}` [..]"));
        let mut left: Vec<_> =
            std::fs::read_dir(&outside).unwrap().map(|e| e.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["evil.cpp"], "{key}");
    }
}

#[test]
fn links_that_multiply_the_sources_are_followed_once_per_directory() {
    let p = package("app").file("n6/deep.cpp", "int deep() { return 0; }\n").build();
    for level in 0..6 {
        let dir =
            if level == 0 { p.root().join("src") } else { p.root().join(format!("n{level}")) };
        std::fs::create_dir_all(&dir).unwrap();
        for link in 0..10 {
            let target = p.root().join(format!("n{}", level + 1));
            std::os::unix::fs::symlink(target, dir.join(format!("l{link}"))).unwrap();
        }
    }
    let gcc = p.install(fakecc::gcc("13.2.0"));

    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling app src/l0/l0/l0/l0/l0/l0/deep.cpp")
        .stderr_lacks("src/l1");
}

#[test]
fn a_link_out_of_the_package_is_not_followed_for_sources() {
    let p = package("app")
        .file("shared/inside.cpp", "int inside() { return 0; }\n")
        .file("../outside/stolen.cpp", "int stolen() { return 0; }\n")
        .build();
    std::os::unix::fs::symlink(p.root().join("shared"), p.root().join("src/shared")).unwrap();
    std::os::unix::fs::symlink(p.root().join("../outside"), p.root().join("src/out")).unwrap();
    std::os::unix::fs::symlink("/", p.root().join("src/root")).unwrap();
    std::os::unix::fs::symlink(
        p.root().join("../outside/stolen.cpp"),
        p.root().join("src/one.cpp"),
    )
    .unwrap();
    let gcc = p.install(fakecc::gcc("13.2.0"));

    let built = p
        .fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling app src/shared/inside.cpp")
        .stderr_lacks("stolen.cpp")
        .stderr_lacks("`src/shared`");
    assert!(!gcc.compiled_sources().iter().any(|source| source.contains("stolen")));
    let stderr = built.stderr();
    for link in ["src/one.cpp", "src/out", "src/root"] {
        let note = format!(
            "note: `{link}` of package `app` is a symbolic link that leads out of the package and \
             is not followed; the files behind it are not compiled\n  move them into the \
             package, or make them a package of their own that `app` uses with \
             `{{ path = \"…\" }}`\n"
        );
        assert_eq!(stderr.matches(&note).count(), 1, "{link}: {stderr}");
    }

    p.fracht("compdb")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("note: `src/out` of package `app`[..]");
    let json = p.fracht("build --message-format json").toolchain(&gcc).assert().success();
    assert!(!json.stderr().contains("symbolic link"), "{}", json.stderr());
    assert!(
        json.stdout().lines().any(|line| line.contains("\"severity\":\"note\"")
            && line.contains("`src/out` of package `app` is a symbolic link")),
        "{}",
        json.stdout()
    );
    for quiet in ["metadata", "tree"] {
        p.fracht(quiet).assert().success().stderr_lacks("symbolic link");
    }
}

#[test]
fn a_link_out_of_a_member_or_path_dependency_is_named_in_a_note() {
    let p = project()
        .file("Fracht.toml", "[workspace]\nmembers = [\"app\", \"util\"]\n")
        .file(
            "app/Fracht.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n[dependencies]\n\
             util = { path = \"../util\" }\nhelper = { path = \"../helper\" }\n",
        )
        .file("app/src/main.cpp", "int main() { return 0; }\n")
        .file("app/include/.keep", "")
        .file("app/tests/.keep", "")
        .file(
            "util/Fracht.toml",
            "[package]\nname = \"util\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n",
        )
        .file("util/src/util.cpp", "int util() { return 0; }\n")
        .file("util/include/util.hpp", "")
        .file("util/tests/.keep", "")
        .file(
            "helper/Fracht.toml",
            "[package]\nname = \"helper\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n",
        )
        .file("helper/src/helper.cpp", "int helper() { return 0; }\n")
        .file("helper/include/helper.hpp", "")
        .file("helper/tests/.keep", "")
        .file("common/common.cpp", "int common() { return 0; }\n")
        .build();
    std::os::unix::fs::symlink("../../common", p.root().join("util/src/common")).unwrap();
    std::os::unix::fs::symlink("../../common", p.root().join("helper/src/common")).unwrap();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let built = p.fracht("build").toolchain(&gcc).assert().success();
    let stderr = built.stderr();
    for name in ["util", "helper"] {
        let note = format!(
            "note: `src/common` of package `{name}` is a symbolic link that leads out of the package"
        );
        assert_eq!(stderr.matches(&note).count(), 1, "{name}: {stderr}");
    }
    assert!(!gcc.compiled_sources().iter().any(|source| source.contains("common.cpp")));
}

#[test]
fn a_relative_or_empty_entry_of_path_finds_no_program_in_the_project() {
    use std::os::unix::fs::PermissionsExt;
    if !machine::shell() {
        return;
    }
    let p = package("app").build();
    let marker = p.root().join("marker");
    for program in ["c++", "tools/c++", "g++", "cc"] {
        p.write(program, &format!("#!/bin/sh\necho ran > '{}'\n", marker.display()));
        let path = p.root().join(program);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    p.fracht("build")
        .env("PATH", ":.:tools")
        .assert()
        .failure()
        .stderr_has("error: no C++ compiler found");
    p.fracht("doctor").env("PATH", "tools::.").assert();
    assert!(!marker.exists(), "a program of the project ran");
}
