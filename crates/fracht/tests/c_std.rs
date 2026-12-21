use fracht_testkit::{Project, fakecc, package, project, registry};

const C_PACKAGE: &str = "[package]\nname = \"cjson\"\nversion = \"0.1.0\"\nc-std = \"99\"\n";

/// A program in C with a library part, and nothing in C++.
fn c_package(manifest: &str) -> Project {
    project()
        .file("Fracht.toml", manifest)
        .file("include/cjson/cjson.h", "int parse(void);\n")
        .file("src/cjson.c", "#include \"cjson/cjson.h\"\nint parse(void) { return 0; }\n")
        .file("src/main.c", "#include \"cjson/cjson.h\"\nint main(void) { return parse(); }\n")
        .file("tests/.keep", "")
        .build()
}

#[test]
fn c_package_without_cxx_std_builds_and_is_linked_with_the_c_compiler() {
    let p = c_package(C_PACKAGE);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("Linking cjson");

    for source in ["src/cjson.c", "src/main.c"] {
        let compile = gcc.compilation_of(source);
        assert!(compile.program.ends_with("gcc") && compile.has("-std=c99"), "{source}");
    }
    assert_eq!(gcc.link_of("bin/cjson").program, "gcc");
    let cxx_standard =
        |call: &fakecc::Invocation| call.args.iter().any(|a| a.starts_with("-std=c++"));
    assert!(!gcc.invocations().iter().any(cxx_standard), "nothing asks for a C++ standard");
    let commands = p.read("build/compile_commands.json");
    assert!(commands.contains("-std=c99"), "{commands}");
}

#[test]
fn c_files_get_the_c_standard_and_cxx_files_the_cxx_standard() {
    let manifest =
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"14\"\nc-std = \"gnu11\"\n";
    let p = package("app")
        .file("Fracht.toml", manifest)
        .file("src/legacy.c", "int legacy(void) { return 0; }\n")
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();

    let c = gcc.compilation_of("src/legacy.c");
    assert!(c.has("-std=gnu11") && !c.has("-std=c++14"), "{:?}", c.args);
    let cxx = gcc.compilation_of("src/app.cpp");
    assert!(cxx.has("-std=c++14") && !cxx.has("-std=gnu11"), "{:?}", cxx.args);
}

#[test]
fn a_missing_standard_names_a_file_and_the_line_to_add() {
    let p = c_package("[package]\nname = \"cjson\"\nversion = \"0.1.0\"\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: package `cjson` has the C source src/cjson.c, but no C standard")
        .stderr_has("  add c-std = \"11\" to [package] in its Fracht.toml, or the standard");
    assert!(gcc.compilations().is_empty());

    p.write("src/extra.cpp", "int extra() { return 0; }\n");
    p.write("Fracht.toml", C_PACKAGE);
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: package `cjson` has the C++ source src/extra.cpp, but no C++ standard")
        .stderr_has("  add cxx-std = \"17\" to [package] in its Fracht.toml");
}

#[test]
fn a_standard_the_c_compiler_lacks_stops_the_build_and_a_draft_one_warns() {
    let p = c_package(&C_PACKAGE.replace("\"99\"", "\"11\""));
    let old = p.install(fakecc::gcc("4.4.7"));
    p.fracht("build")
        .toolchain(&old)
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: GCC 4.4.7 ({}) does not support C11, which package `cjson` requires",
            old.cc().display()
        ))
        .stderr_has("  the newest C standard it accepts is C99")
        .stderr_has("  set CC to a newer compiler or lower `c-std` in the manifest of `cjson`");
    assert!(old.compilations().is_empty());

    let draft = p.install(fakecc::gcc("4.6.4"));
    p.fracht("build").toolchain(&draft).assert().success().stderr_has(
        "warning: GCC 4.6.4 knows C11 only as a draft (-std=c1x); parts of the standard may be missing",
    );
    assert!(draft.compilation_of("src/cjson.c").has("-std=c1x"));

    p.write("Fracht.toml", &C_PACKAGE.replace("\"99\"", "\"gnu90\""));
    p.fracht("build").toolchain(&old).assert().success();
    assert!(old.compilation_of("src/cjson.c").has("-std=gnu89"), "GCC 4.4 knows C90 as c89");
}

#[test]
fn a_dependency_is_compiled_with_its_own_c_standard() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nc-std = \"11\"\n\n\
                    [dependencies]\nzlib = { path = \"../zlib\" }\n";
    let p = c_package(manifest);
    p.write(
        "../zlib/Fracht.toml",
        "[package]\nname = \"zlib\"\nversion = \"1.3.1\"\nc-std = \"gnu90\"\n",
    );
    p.write("../zlib/include/zlib.h", "int adler(void);\n");
    p.write("../zlib/src/adler32.c", "int adler(void) { return 1; }\n");
    p.write("../zlib/tests/.keep", "");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();

    let zlib = gcc.compilation_of("src/adler32.c");
    assert!(zlib.has("-std=gnu89") && !zlib.has("-std=c11"), "{:?}", zlib.args);
    assert!(gcc.compilation_of("src/cjson.c").has("-std=c11"));
}

#[test]
fn changing_c_std_recompiles_the_c_files_only() {
    let manifest =
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\nc-std = \"99\"\n";
    let p = package("app")
        .file("Fracht.toml", manifest)
        .file("src/legacy.c", "int legacy(void) { return 0; }\n")
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    p.fracht("build").toolchain(&gcc).assert().success().stderr_lacks("Compiling");

    p.write("Fracht.toml", &manifest.replace("\"99\"", "\"11\""));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling app src/legacy.c")
        .stderr_lacks("Compiling app src/app.cpp");
}

#[test]
fn a_root_without_cxx_std_cannot_build_cxx_dependencies() {
    let manifest = format!("{C_PACKAGE}\n[dev-dependencies]\ngoogletest = \"1\"\n");
    let p = c_package(&manifest);
    p.write("tests/cjson_test.c", "int main(void) { return 0; }\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has(
            "error: package `googletest` is compiled as C++ and needs C++17, \
             but package `cjson` names no C++ standard, \
             and the whole build uses the C++ standard of `cjson`",
        )
        .stderr_has("  add cxx-std = \"17\" to [package] in the Fracht.toml of `cjson`");

    std::fs::remove_file(p.root().join("tests/cjson_test.c")).unwrap();
    p.write("tests/cjson_test.cpp", "#include <gtest/gtest.h>\n");
    p.fracht("build").toolchain(&gcc).assert().failure().stderr_has(
        "error: package `cjson` has the C++ source tests/cjson_test.cpp, but no C++ standard",
    );
    p.write("Fracht.toml", &manifest.replace("c-std", "cxx-std = \"11\"\nc-std"));
    p.fracht("test").toolchain(&gcc).assert().success();
    assert!(gcc.compilation_of("tests/cjson_test.cpp").has("-std=c++11"));
    assert!(gcc.compilation_of("src/cjson.c").has("-std=c99"));
}

#[test]
fn a_c_library_whose_only_cxx_is_its_tests_and_programs_fits_an_older_cxx_project() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"11\"\n\n\
                    [dependencies]\nzlib = \"1\"\ncheck = { path = \"../check\" }\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    registry()
        .package("zlib", "1.3.1")
        .written_in_c("99")
        .cxx_std("17")
        .file("tests/zlib_test.cpp", "#include <gtest/gtest.h>\n")
        .file("src/main.cpp", "int main() {}\n")
        .publish(&p);
    p.write(
        "../check/Fracht.toml",
        "[package]\nname = \"check\"\nversion = \"1.0.0\"\ncxx-std = \"17\"\nc-std = \"99\"\n",
    );
    p.write("../check/include/check.h", "int check(void);\n");
    p.write("../check/src/check.c", "int check(void) { return 1; }\n");
    p.write("../check/tests/check_test.cpp", "#include <gtest/gtest.h>\n");
    p.write("../check/src/bin/tool.cpp", "int main() {}\n");

    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    assert!(gcc.compilation_of("src/zlib.c").has("-std=c99"));
    assert!(gcc.compilation_of("src/check.c").has("-std=c99"));
    assert!(gcc.compilation_of("src/app.cpp").has("-std=c++11"));
}

#[test]
fn cmake_gets_the_c_standard_of_its_package_in_the_c_flags() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nc-std = \"11\"\n\n\
                    [dependencies]\ntiny = { path = \"../tiny\" }\n";
    let p = c_package(manifest);
    p.write(
        "../tiny/Fracht.toml",
        "[package]\nname = \"tiny\"\nversion = \"1.0.0\"\nc-std = \"gnu99\"\n\n\
         [build]\nsystem = \"cmake\"\n\n[exports]\nlibs = [\"tiny\"]\n",
    );
    p.write("../tiny/CMakeLists.txt", "project(tiny C)\n# installs: lib/libtiny.a\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success();

    let toolchain = p.read("build/dev/cmake/tiny/toolchain.cmake");
    assert!(
        toolchain.contains("set(CMAKE_C_FLAGS \"-std=gnu99\" CACHE STRING \"\" FORCE)"),
        "{toolchain}"
    );
    assert!(!toolchain.contains("CMAKE_CXX_STANDARD"), "no C++ standard in the graph: {toolchain}");
    assert!(gcc.compilation_of("src/cjson.c").has("-std=c11"));
}

#[test]
fn doctor_shows_the_c_standards_and_the_packages_own() {
    let p = c_package(&C_PACKAGE.replace("\"99\"", "\"gnu11\""));
    let gcc = p.install(fakecc::gcc("4.6.4"));
    p.fracht("doctor")
        .toolchain(&gcc)
        .assert()
        .success()
        .stdout_has("             C90, C99, C11 (draft only, -std=c1x)")
        .stdout_has("  c-std    GNU C11, supported by GCC 4.6.4 only as a draft (-std=gnu1x)")
        .stdout_lacks("cxx-std");
}

#[test]
fn c_package_builds_where_there_is_no_cxx_compiler() {
    let p = c_package(C_PACKAGE);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    std::fs::remove_file(gcc.cxx()).unwrap();
    p.fracht("build").on_path_only(&[&gcc]).assert().success().stderr_has("Linking cjson");
    assert_eq!(gcc.link_of("bin/cjson").program, "gcc");
    assert_eq!(gcc.compiled_sources(), ["cjson.c", "main.c"]);

    let arm = "aarch64-fake-linux-gnu";
    let cross = p.install(fakecc::gcc("13.2.0").cross(arm));
    std::fs::remove_file(cross.cxx()).unwrap();
    p.fracht(&format!("build --target {arm}")).on_path_only(&[&cross]).assert().success();
    assert_eq!(cross.link_of("bin/cjson").program, format!("{arm}-gcc"));
    let archive = cross.invocations().into_iter().find(|call| call.has("rcs")).unwrap();
    assert_eq!(archive.program, format!("{arm}-ar"));
}

#[test]
fn cxx_compiler_is_missed_once_something_is_compiled_as_cxx() {
    let p = c_package(&format!("{C_PACKAGE}cxx-std = \"17\"\n"));
    p.write("src/extra.cpp", "int extra() { return 1; }\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    std::fs::remove_file(gcc.cxx()).unwrap();
    p.fracht("build")
        .on_path_only(&[&gcc])
        .assert()
        .failure()
        .stderr_has("error: no C++ compiler found")
        .stderr_has("  looked for c++, g++ and clang++ in PATH; set CXX to choose one");
    assert!(gcc.compilations().is_empty());
}
