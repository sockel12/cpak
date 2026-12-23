//! The same commands with the compiler and tools of this machine. Skipped,
//! visibly, where they are missing.

use fracht_testkit::{fakecc, machine, package, project, registry};

#[test]
fn new_package_builds_runs_and_passes_its_test() {
    if machine::cxx().is_none() {
        return;
    }
    let p = project().build();
    p.fracht("new hello-world").assert().success();
    p.fracht("-C hello-world run").assert().success().stdout_has("Hello from hello-world!");
    p.fracht("-C hello-world test")
        .assert()
        .success()
        .stdout_has("[       OK ] Greeting.NamesThePackage[..]")
        .stdout_has("[  PASSED  ] 1 test.");
    p.fracht("-C hello-world build --release").assert().success();

    p.write(
        "hello-world/src/hello-world.cpp",
        &p.read("hello-world/src/hello-world.cpp").replace("Hello", "Bye"),
    );
    p.fracht("-C hello-world test Greeting")
        .assert()
        .failure()
        .stderr_lacks("Compiling googletest")
        .stdout_has("[  FAILED  ] Greeting.NamesThePackage[..]");
}

#[test]
fn headers_are_tracked_and_own_headers_need_quotes() {
    if machine::cxx().is_none() {
        return;
    }
    let p = project().build();
    p.fracht("new app --lib").assert().success();
    p.fracht("-C app build").assert().success().stderr_has("Compiling app src/app.cpp");
    p.fracht("-C app build").assert().success().stderr_lacks("Compiling");

    p.write("app/include/app/app.hpp", &(p.read("app/include/app/app.hpp") + "\n// changed\n"));
    p.fracht("-C app build").assert().success().stderr_has("Compiling app src/app.cpp");

    p.write("app/src/app.cpp", "#include <app/app.hpp>\n");
    p.fracht("-C app build")
        .assert()
        .failure()
        .stderr_has("src/app.cpp:1: write #include \"app/app.hpp\" instead of <app/app.hpp>");
}

#[test]
fn path_dependency_links_into_the_program() {
    if machine::cxx().is_none() {
        return;
    }
    let p = project().build();
    p.fracht("new mathlib --lib").assert().success();
    p.fracht("new app").assert().success();
    p.write("mathlib/include/mathlib/mathlib.hpp", "#pragma once\nint twice(int value);\n");
    p.write(
        "mathlib/src/mathlib.cpp",
        "#include \"mathlib/mathlib.hpp\"\nint twice(int value) { return 2 * value; }\n",
    );
    p.write(
        "app/Fracht.toml",
        &p.read("app/Fracht.toml")
            .replace("[dependencies]\n", "[dependencies]\nmathlib = { path = \"../mathlib\" }\n"),
    );
    p.write("app/src/main.cpp", "#include <mathlib/mathlib.hpp>\n#include <iostream>\nint main() { std::cout << twice(21) << '\\n'; }\n");
    p.fracht("-C app run").assert().success().stdout_has("42");
}

#[test]
fn a_workspace_builds_and_runs_from_the_top_and_from_a_member() {
    if machine::cxx().is_none() {
        return;
    }
    let p = project().file("Fracht.toml", "[workspace]\nmembers = [\"*\"]\n").build();
    p.fracht("new mathlib --lib")
        .assert()
        .success()
        .stderr_has("note: `mathlib` is a member of the workspace in [..]; it shares its Fracht.lock and build/");
    p.fracht("new app").assert().success();
    let header = p.read("mathlib/include/mathlib/mathlib.hpp") + "int twice(int value);\n";
    p.write("mathlib/include/mathlib/mathlib.hpp", &header);
    let source = p.read("mathlib/src/mathlib.cpp") + "int twice(int value) { return 2 * value; }\n";
    p.write("mathlib/src/mathlib.cpp", &source);
    p.write(
        "app/Fracht.toml",
        &p.read("app/Fracht.toml")
            .replace("[dependencies]\n", "[dependencies]\nmathlib = { path = \"../mathlib\" }\n"),
    );
    p.write("app/src/main.cpp", "#include <mathlib/mathlib.hpp>\n#include <iostream>\nint main() { std::cout << twice(21) << '\\n'; }\n");
    p.fracht("run").assert().success().stdout_has("42");
    p.fracht("-C app run").assert().success().stdout_has("42").stderr_lacks("Compiling");
    p.fracht("test")
        .assert()
        .success()
        .stdout_has("[  PASSED  ] 1 test.")
        .stderr_has("[..]Testing member `mathlib`[..]");
    assert!(p.root().join("build/dev/app/bin/app").is_file());
    assert!(!p.root().join("app/build").exists() && !p.root().join("app/Fracht.lock").exists());
}

#[test]
fn a_feature_adds_a_source_and_a_define_and_a_dependency_gets_its_defaults() {
    if machine::cxx().is_none() {
        return;
    }
    let p = project().build();
    p.fracht("new tone --lib").assert().success();
    p.fracht("new app").assert().success();
    p.write(
        "tone/Fracht.toml",
        &(p.read("tone/Fracht.toml")
            + "\n[features]\ndefault = [\"warm\"]\nwarm = []\n\n\
               [target.'cfg(feature = \"warm\")'.exports]\ndefines = [\"TONE_WARM\"]\n"),
    );
    p.write(
        "app/Fracht.toml",
        &(p.read("app/Fracht.toml")
            .replace("[dependencies]\n", "[dependencies]\ntone = { path = \"../tone\" }\n")
            + "\n[features]\nshout = []\n\n\
               [target.'cfg(feature = \"shout\")'.build]\ndefines = [\"APP_SHOUT\"]\n\n\
               [target.'cfg(not(feature = \"shout\"))'.build]\nexclude = [\"src/shout.cpp\"]\n"),
    );
    p.write("app/src/shout.cpp", "const char* shout() { return \"LOUD\"; }\n");
    p.write(
        "app/src/main.cpp",
        "#include <iostream>\nconst char* shout();\nint main() {\n\
         #ifdef APP_SHOUT\n  std::cout << shout() << '\\n';\n#else\n  std::cout << \"quiet\\n\";\n#endif\n\
         #ifdef TONE_WARM\n  std::cout << \"warm\\n\";\n#endif\n}\n",
    );
    p.fracht("-C app run").assert().success().stdout_has("quiet").stdout_has("warm");
    p.fracht("-C app run --features shout")
        .assert()
        .success()
        .stdout_has("LOUD")
        .stdout_has("warm")
        .stderr_has("Compiling app src/shout.cpp");
}

#[test]
fn exported_link_flags_come_after_the_library_that_needs_them() {
    let Some(cxx) = machine::cxx() else { return };
    let p = project().build();
    // An archive that only the exported link flags bring in. A single-pass
    // linker finds `extra_value` only if `-lextra` follows libwrapper.a.
    p.write("prebuilt/extra.cpp", "extern \"C\" int extra_value() { return 21; }\n");
    p.command(&cxx).args("-c prebuilt/extra.cpp -o prebuilt/extra.o").assert().success();
    p.command("/usr/bin/ar").args("rcs prebuilt/libextra.a prebuilt/extra.o").assert().success();

    p.fracht("new wrapper --lib").assert().success();
    let link_flags = format!("[\"-L\", {:?}, \"-lextra\"]", p.root().join("prebuilt").display());
    p.write(
        "wrapper/Fracht.toml",
        &format!("{}\n[exports]\nlink-flags = {link_flags}\n", p.read("wrapper/Fracht.toml")),
    );
    p.write("wrapper/include/wrapper/wrapper.hpp", "#pragma once\nint doubled();\n");
    p.write(
        "wrapper/src/wrapper.cpp",
        "#include \"wrapper/wrapper.hpp\"\nextern \"C\" int extra_value();\n\
         int doubled() { return 2 * extra_value(); }\n",
    );
    p.fracht("new app").assert().success();
    p.write(
        "app/Fracht.toml",
        &p.read("app/Fracht.toml")
            .replace("[dependencies]\n", "[dependencies]\nwrapper = { path = \"../wrapper\" }\n"),
    );
    p.write(
        "app/src/main.cpp",
        "#include <wrapper/wrapper.hpp>\n#include <iostream>\n\
         int main() { std::cout << doubled() << '\\n'; }\n",
    );
    p.fracht("-C app run").assert().success().stdout_has("42");
}

#[test]
fn target_tables_follow_the_machine_the_compiler_builds_for() {
    if machine::cxx().is_none() {
        return;
    }
    let p = project().build();
    p.fracht("new app").assert().success();
    let tables = "\n[target.'cfg(os = \"macos\")'.build]\ndefines = [\"APP_SYSTEM=\\\"macos\\\"\"]\n\
                  [target.'cfg(os = \"macos\")'.exports]\nlink-flags = [\"-framework\", \"CoreFoundation\"]\n\
                  [target.'cfg(os = \"linux\")'.build]\ndefines = [\"APP_SYSTEM=\\\"linux\\\"\"]\n\
                  [target.'cfg(os = \"linux\")'.exports]\nsystem-libs = [\"m\", \"dl\"]\n\
                  [target.'cfg(not(any(os = \"macos\", os = \"linux\")))'.build]\n\
                  defines = [\"APP_SYSTEM=\\\"other\\\"\"]\n";
    p.write("app/Fracht.toml", &(p.read("app/Fracht.toml") + tables));
    p.write(
        "app/src/main.cpp",
        "#include <iostream>\nint main() { std::cout << \"built for \" << APP_SYSTEM << '\\n'; }\n",
    );
    let expected = match std::env::consts::OS {
        os @ ("macos" | "linux") => os,
        _ => "other",
    };
    p.fracht("-C app run").assert().success().stdout_has(&format!("built for {expected}"));
}

#[test]
fn new_package_is_formatted_the_way_its_own_style_asks() {
    let Some(clang_format) = machine::tool("clang-format") else { return };
    let p = project().build();
    p.fracht("new app").assert().success();
    p.fracht("-C app fmt --check")
        .env("CLANG_FORMAT", clang_format)
        .assert()
        .success()
        .stderr_has("Checked 4 files; none needs formatting");
}

/// `fracht build`, `fracht test` and `fracht build` again, where a
/// dev-dependency asks for one more feature of a dependency the program uses
/// too: the third command compiles nothing, and the program and the test
/// program see different defines.
#[test]
fn the_tests_see_a_feature_that_only_a_dev_dependency_asks_for() {
    if machine::cxx().is_none() {
        return;
    }
    let p = project().build();
    for (name, kind) in [("tone", "--lib"), ("probe", "--lib"), ("app", "")] {
        p.fracht(&format!("new {name} {kind}")).assert().success();
    }
    p.write(
        "tone/Fracht.toml",
        &(p.read("tone/Fracht.toml")
            + "\n[features]\ndefault = [\"warm\"]\nwarm = []\nbright = []\n\n\
               [target.'cfg(feature = \"warm\")'.exports]\ndefines = [\"TONE_WARM\"]\n\n\
               [target.'cfg(feature = \"bright\")'.exports]\ndefines = [\"TONE_BRIGHT\"]\n"),
    );
    p.write(
        "probe/Fracht.toml",
        &p.read("probe/Fracht.toml").replace(
            "[dependencies]\n",
            "[dependencies]\ntone = { path = \"../tone\", features = [\"bright\"] }\n",
        ),
    );
    p.write(
        "app/Fracht.toml",
        &p.read("app/Fracht.toml")
            .replace("[dependencies]\n", "[dependencies]\ntone = { path = \"../tone\" }\n")
            .replace(
                "[dev-dependencies]\n",
                "[dev-dependencies]\nprobe = { path = \"../probe\" }\n",
            ),
    );
    p.write(
        "app/src/main.cpp",
        "#include <iostream>\nint main() {\n\
         #ifdef TONE_BRIGHT\n  std::cout << \"bright\\n\";\n#else\n  std::cout << \"dim\\n\";\n#endif\n\
         #ifdef TONE_WARM\n  std::cout << \"warm\\n\";\n#endif\n}\n",
    );
    p.write(
        "app/tests/app_test.cpp",
        "#include <gtest/gtest.h>\n\
         TEST(Tone, IsBrightInTheTests) {\n#ifndef TONE_BRIGHT\n  FAIL() << \"no TONE_BRIGHT\";\n#endif\n}\n\
         TEST(Tone, IsWarmEverywhere) {\n#ifndef TONE_WARM\n  FAIL() << \"no TONE_WARM\";\n#endif\n}\n",
    );

    p.fracht("-C app build").assert().success();
    p.fracht("-C app test").assert().success().stdout_has("[  PASSED  ] 2 tests.");
    p.fracht("-C app build").assert().success().stderr_lacks("Compiling").stderr_lacks("Linking");
    p.fracht("-C app run")
        .assert()
        .success()
        .stderr_lacks("Compiling")
        .stdout_has("dim")
        .stdout_has("warm");
    p.fracht("-C app test").assert().success().stderr_lacks("Compiling");
}

/// A recipe's CMake option follows a feature, and the optional dependency
/// that the feature switches on is what CMake finds; without the feature,
/// CMake finds nothing of it.
#[test]
fn a_cmake_option_and_an_optional_dependency_follow_a_feature() {
    let Some(cmake) = machine::tool("cmake") else { return };
    if machine::cxx().is_none() {
        return;
    }
    let p = project().build();
    p.fracht("new app").assert().success();
    p.fracht("new base --lib").assert().success();
    p.write(
        "greet/Fracht.toml",
        "[package]\nname = \"greet\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
         [features]\nfancy = [\"dep:base\"]\n\n\
         [dependencies]\nbase = { path = \"../base\", optional = true }\n\n\
         [build]\nsystem = \"cmake\"\n\n[build.cmake]\noptions = { GREET_FANCY = \"OFF\" }\n\n\
         [target.'cfg(feature = \"fancy\")'.build.cmake]\noptions = { GREET_FANCY = \"ON\" }\n\n\
         [exports]\nlibs = [\"greet\"]\n",
    );
    p.write(
        "greet/CMakeLists.txt",
        "cmake_minimum_required(VERSION 3.5)\nproject(greet CXX)\n\
         add_library(greet src/greet.cpp)\n\
         target_include_directories(greet PUBLIC include)\n\
         if(GREET_FANCY)\n  find_package(base REQUIRED)\n\
         \x20 target_link_libraries(greet PRIVATE base::base)\n\
         \x20 target_compile_definitions(greet PRIVATE GREET_FANCY)\n\
         else()\n  find_package(base QUIET)\n\
         \x20 if(base_FOUND)\n    message(FATAL_ERROR \"base is offered although it is off\")\n  endif()\n\
         endif()\n\
         install(TARGETS greet ARCHIVE DESTINATION ${CMAKE_INSTALL_LIBDIR})\n\
         install(DIRECTORY include/ DESTINATION include)\n",
    );
    p.write(
        "greet/include/greet/greet.h",
        "#pragma once\n#include <string>\nstd::string greet();\n",
    );
    p.write(
        "greet/src/greet.cpp",
        "#include \"greet/greet.h\"\n#ifdef GREET_FANCY\n#include <base/base.hpp>\n\
         std::string greet() { return base::greeting() + \" fancy\"; }\n\
         #else\nstd::string greet() { return \"plain\"; }\n#endif\n",
    );
    p.write(
        "app/Fracht.toml",
        &p.read("app/Fracht.toml")
            .replace("[dependencies]\n", "[dependencies]\ngreet = { path = \"../greet\" }\n"),
    );
    p.write(
        "app/src/main.cpp",
        "#include <greet/greet.h>\n#include <iostream>\nint main() { std::cout << greet() << '\\n'; }\n",
    );
    p.fracht("-C app run").env("CMAKE", &cmake).assert().success().stdout_has("plain");
    p.write(
        "app/Fracht.toml",
        &p.read("app/Fracht.toml").replace(
            "greet = { path = \"../greet\" }",
            "greet = { path = \"../greet\", features = [\"fancy\"] }",
        ),
    );
    p.fracht("-C app run")
        .env("CMAKE", &cmake)
        .assert()
        .success()
        .stderr_has("Configuring greet")
        .stderr_has("Compiling base src/base.cpp")
        .stdout_has("Hello from base! fancy");
}

#[test]
fn library_built_by_cmake_links_into_the_program() {
    let Some(cmake) = machine::tool("cmake") else { return };
    if machine::cxx().is_none() {
        return;
    }
    let p = project().build();
    p.fracht("new app").assert().success();
    p.fracht("new base --lib").assert().success();
    p.write(
        "greet/Fracht.toml",
        "[package]\nname = \"greet\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
         [dependencies]\nbase = { path = \"../base\" }\n\n\
         [build]\nsystem = \"cmake\"\n\n[build.cmake]\noptions = { GREET_MARK = \"!\" }\n\n\
         [exports]\nlibs = [\"greet\"]\n",
    );
    p.write(
        "greet/CMakeLists.txt",
        "cmake_minimum_required(VERSION 3.5)\nproject(greet CXX)\n\
         find_package(base REQUIRED)\n\
         find_package(GTest QUIET)\n\
         if(GTest_FOUND)\n  message(FATAL_ERROR \"found a package of this machine\")\nendif()\n\
         add_library(greet src/greet.cpp)\n\
         target_include_directories(greet PUBLIC include)\n\
         target_link_libraries(greet PRIVATE base::base)\n\
         target_compile_definitions(greet PRIVATE GREET_MARK=\"${GREET_MARK}\")\n\
         install(TARGETS greet ARCHIVE DESTINATION ${CMAKE_INSTALL_LIBDIR})\n\
         install(DIRECTORY include/ DESTINATION include)\n",
    );
    p.write(
        "greet/include/greet/greet.h",
        "#pragma once\n#include <string>\nstd::string greet();\n",
    );
    p.write(
        "greet/src/greet.cpp",
        "#include \"greet/greet.h\"\n#include <base/base.hpp>\n\
         std::string greet() { return base::greeting() + GREET_MARK; }\n",
    );
    p.write(
        "app/Fracht.toml",
        &p.read("app/Fracht.toml")
            .replace("[dependencies]\n", "[dependencies]\ngreet = { path = \"../greet\" }\n"),
    );
    p.write(
        "app/src/main.cpp",
        "#include <greet/greet.h>\n#include <iostream>\nint main() { std::cout << greet() << '\\n'; }\n",
    );
    p.fracht("-C app run")
        .env("CMAKE", &cmake)
        .assert()
        .success()
        .stderr_has("Configuring greet")
        .stdout_has("Hello from base!!");
    p.fracht("-C app build").env("CMAKE", &cmake).assert().success().stderr_lacks("greet");

    // As in zstd, whose CMake project lies in build/cmake.
    std::fs::remove_file(p.root().join("greet/CMakeLists.txt")).unwrap();
    p.write(
        "greet/build/cmake/CMakeLists.txt",
        "cmake_minimum_required(VERSION 3.5)\nproject(greet CXX)\n\
         set(ROOT ${PROJECT_SOURCE_DIR}/../..)\n\
         find_package(base REQUIRED)\n\
         add_library(greet ${ROOT}/src/greet.cpp)\n\
         target_include_directories(greet PUBLIC ${ROOT}/include)\n\
         target_link_libraries(greet PRIVATE base::base)\n\
         target_compile_definitions(greet PRIVATE GREET_MARK=\"${GREET_MARK}\")\n\
         install(TARGETS greet ARCHIVE DESTINATION ${CMAKE_INSTALL_LIBDIR})\n\
         install(DIRECTORY ${ROOT}/include/ DESTINATION include)\n",
    );
    p.write(
        "greet/Fracht.toml",
        &p.read("greet/Fracht.toml")
            .replace("[build.cmake]\n", "[build.cmake]\nsource-dir = \"build/cmake\"\n"),
    );
    p.fracht("-C app run")
        .env("CMAKE", &cmake)
        .assert()
        .success()
        .stderr_has("Configuring greet")
        .stdout_has("Hello from base!!");
}

#[test]
fn defines_with_spaces_quotes_and_semicolons_reach_a_cmake_build_intact() {
    let Some(cmake) = machine::tool("cmake") else { return };
    if machine::cxx().is_none() {
        return;
    }
    let app = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
               [dependencies]\ngreet = { path = \"../greet\" }\n\n\
               [profile.dev]\ndefines = ['GREETING=\"a \\\"b\\\" c\"']\n";
    let p = package("app")
        .file("Fracht.toml", app)
        .file(
            "src/main.cpp",
            "#include <greet/greet.h>\n#include <iostream>\n\
             int main() { std::cout << greet() << '\\n'; }\n",
        )
        .build();
    p.write(
        "../base/Fracht.toml",
        "[package]\nname = \"base\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
         [exports]\nflags = ['-DFLAG_MARK=\"p q\"']\ndefines = [\"DEFINE_MARK=\\\"r;s it's\\\"\"]\n",
    );
    p.write("../base/include/base/base.h", "#pragma once\n");
    p.write(
        "../greet/Fracht.toml",
        "[package]\nname = \"greet\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
         [dependencies]\nbase = { path = \"../base\" }\n\n\
         [build]\nsystem = \"cmake\"\n\n[exports]\nlibs = [\"greet\"]\n",
    );
    p.write(
        "../greet/CMakeLists.txt",
        "cmake_minimum_required(VERSION 3.5)\nproject(greet CXX)\n\
         find_package(base REQUIRED)\n\
         add_library(greet src/greet.cpp)\n\
         target_include_directories(greet PUBLIC include)\n\
         target_link_libraries(greet PRIVATE base::base)\n\
         install(TARGETS greet ARCHIVE DESTINATION ${CMAKE_INSTALL_LIBDIR})\n\
         install(DIRECTORY include/ DESTINATION include)\n",
    );
    p.write(
        "../greet/include/greet/greet.h",
        "#pragma once\n#include <string>\nstd::string greet();\n",
    );
    p.write(
        "../greet/src/greet.cpp",
        "#include \"greet/greet.h\"\n\
         std::string greet() { return GREETING \"|\" FLAG_MARK \"|\" DEFINE_MARK; }\n",
    );
    p.fracht("run").env("CMAKE", &cmake).assert().success().stdout_has("a \"b\" c|p q|r;s it's");
}

#[test]
fn building_dependencies_changes_nothing_in_the_home_directory() {
    let Some(cmake) = machine::tool("cmake") else { return };
    if machine::cxx().is_none() {
        return;
    }
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dependencies]\ngreet = \"1\"\nplain = \"1\"\n\n\
                    [dev-dependencies]\ngoogletest = \"1\"\n";
    let p = package("app")
        .file("Fracht.toml", manifest)
        .file(
            "src/app.cpp",
            "#include \"app/app.hpp\"\n#include <greet/greet.hpp>\n#include <plain/plain.hpp>\n\
             int answer() { return 40 + greet_version() + plain_version(); }\n",
        )
        .build();
    registry()
        .package("plain", "1.0.0")
        .package("greet", "1.0.0")
        .file(
            "CMakeLists.txt",
            "cmake_minimum_required(VERSION 3.5)\nproject(greet CXX)\n\
             add_library(greet src/greet.cpp)\n\
             target_include_directories(greet PUBLIC include)\n\
             install(TARGETS greet ARCHIVE DESTINATION ${CMAKE_INSTALL_LIBDIR})\n\
             install(DIRECTORY include/ DESTINATION include)\n",
        )
        .manifest_tables("\n[build]\nsystem = \"cmake\"\n\n[exports]\nlibs = [\"greet\"]\n")
        .publish(&p);

    p.fracht("fetch").assert().success();
    let fetched = p.home_files();
    p.fracht("test")
        .env("CMAKE", &cmake)
        .assert()
        .success()
        .stderr_has("Configuring greet")
        .stderr_has("Compiling plain src/plain.cpp")
        .stderr_has("Compiling googletest [..]")
        .stdout_has("[  PASSED  ] 1 test.");
    p.fracht("build --release").env("CMAKE", &cmake).assert().success();
    assert_eq!(p.home_files(), fetched);

    p.fracht("clean").assert().success();
    p.fracht("test")
        .env("CMAKE", &cmake)
        .assert()
        .success()
        .stderr_has("Configuring greet")
        .stderr_has("Compiling googletest [..]");
    assert_eq!(p.home_files(), fetched);
}

#[test]
fn programs_of_src_bin_and_test_programs_of_test_tables_build_and_run() {
    if machine::cxx().is_none() {
        return;
    }
    let p = project().build();
    p.fracht("new app").assert().success();
    p.write(
        "app/Fracht.toml",
        &(p.read("app/Fracht.toml")
            + "\n[[test]]\nname = \"long\"\nsources = [\"tests/long/**\"]\n"),
    );
    p.write("app/src/twice.hpp", "#pragma once\nint twice(int value);\n");
    p.write(
        "app/src/twice.cpp",
        "#include \"twice.hpp\"\nint twice(int value) { return 2 * value; }\n",
    );
    p.write(
        "app/src/bin/twice.cpp",
        "#include \"twice.hpp\"\n#include <iostream>\nint main() { std::cout << twice(21) << '\\n'; }\n",
    );
    p.write(
        "app/tests/long/twice_test.cpp",
        "#include \"twice.hpp\"\n#include <gtest/gtest.h>\nTEST(Twice, Doubles) { EXPECT_EQ(42, twice(21)); }\n",
    );

    p.fracht("-C app build").assert().success().stderr_has("Linking twice");
    p.fracht("-C app run")
        .assert()
        .failure()
        .stderr_has("error: package `app` has several programs: app, twice");
    p.fracht("-C app run --bin twice").assert().success().stdout_has("42");
    p.fracht("-C app run --bin app").assert().success().stdout_has("Hello from app!");
    p.fracht("-C app test")
        .assert()
        .success()
        .stderr_has("Running build/dev/bin/app-tests")
        .stderr_has("Running build/dev/bin/app-long-tests")
        .stdout_has("[       OK ] Greeting.NamesThePackage[..]")
        .stdout_has("[       OK ] Twice.Doubles[..]");
    p.fracht("-C app test --test long Twice")
        .assert()
        .success()
        .stdout_has("[  PASSED  ] 1 test.")
        .stdout_lacks("Greeting");
}

#[test]
fn program_knows_its_version_and_tests_find_their_helpers_and_data() {
    if machine::cxx().is_none() {
        return;
    }
    let p = project().build();
    p.fracht("new app").assert().success();
    p.write(
        "app/Fracht.toml",
        &(p.read("app/Fracht.toml").replace("version = \"0.1.0\"", "version = \"1.4.2\"")
            + "\n[build]\ndefines = [\"APP_VERSION=\\\"${version}\\\"\"]\n"),
    );
    p.write(
        "app/src/main.cpp",
        "#include <iostream>\nint main() { std::cout << \"app \" << APP_VERSION << '\\n'; }\n",
    );
    p.fracht("-C app run").assert().success().stdout_has("app 1.4.2");

    // In a directory with a space, which the path in the define has to survive. C++98, for
    // which GCC 4.4.7 gets a googletest it can compile; for C++11 it would need "~1.8".
    let manifest = "[package]\nname = \"reader\"\nversion = \"0.1.0\"\ncxx-std = \"98\"\n\n\
                    [dev-dependencies]\ngoogletest = \"1\"\n\n\
                    [build.test]\ndefines = [\"READER_TEST_DATA=\\\"${package-dir}/tests/data\\\"\"]\n";
    p.write("with space/reader/Fracht.toml", manifest);
    p.write(
        "with space/reader/include/reader/reader.hpp",
        "#pragma once\n#include <string>\nstd::string first_line(const std::string& path);\n",
    );
    p.write(
        "with space/reader/src/reader.cpp",
        "#include \"reader/reader.hpp\"\n#include <fstream>\n\
         std::string first_line(const std::string& path) {\n  std::ifstream in(path.c_str());\n  \
         std::string line;\n  std::getline(in, line);\n  return line;\n}\n",
    );
    p.write("with space/reader/tests/data/greeting.txt", "hello from the data\n");
    p.write(
        "with space/reader/tests/support/data_path.hpp",
        "#pragma once\n#include <string>\n\
         inline std::string data_path(const char* name) { return std::string(READER_TEST_DATA) + \"/\" + name; }\n",
    );
    p.write(
        "with space/reader/tests/reader_test.cpp",
        "#include \"reader/reader.hpp\"\n#include \"support/data_path.hpp\"\n#include <gtest/gtest.h>\n\
         TEST(Reader, ReadsTheData) { EXPECT_EQ(\"hello from the data\", first_line(data_path(\"greeting.txt\"))); }\n",
    );
    p.fracht("test")
        .dir(p.root().join("with space/reader"))
        .assert()
        .success()
        .stdout_has("[       OK ] Reader.ReadsTheData[..]");
}

#[test]
fn c_program_that_init_finds_builds_with_the_gnu_dialect_and_runs() {
    if machine::cxx().is_none() {
        return;
    }
    let p = project()
        .file(
            "legacy/src/main.c",
            "#include <stdio.h>\n#include <stdlib.h>\n#include <string.h>\n\
             int main(void) { char *copy = strdup(\"from C\"); puts(copy); free(copy); return 0; }\n",
        )
        .build();
    p.fracht("init --vcs none legacy").assert().success();
    p.fracht("-C legacy run").assert().success().stdout_has("from C");
}

#[test]
fn target_is_built_by_the_cross_compiler_for_its_processor() {
    // The `e_machine` numbers of the ELF format.
    let (triple, machine) = match std::env::consts::ARCH {
        "x86_64" => ("aarch64-linux-gnu", 183),
        _ => ("x86_64-linux-gnu", 62),
    };
    let program = format!("{triple}-g++");
    let cross = if std::env::consts::OS == "linux" {
        machine::installed(&program).ok_or_else(|| format!("no {program} found"))
    } else {
        Err("cross compiling is tested on Linux".to_owned())
    };
    let cross = match cross {
        Ok(cross) => cross,
        Err(reason) => return machine::skip("cross-compiler", &reason),
    };
    if machine::cxx().is_none() {
        return;
    }
    let mut path = std::env::split_paths("/usr/bin:/bin").collect::<Vec<_>>();
    path.insert(0, cross.parent().unwrap().to_owned());
    let path = std::env::join_paths(path).unwrap();
    let p = project().build();
    p.fracht("new app").assert().success();

    p.fracht(&format!("-C app build --target {triple}"))
        .env("PATH", &path)
        .assert()
        .success()
        .stderr_has(&format!("Finished dev profile for {triple} in [..]"));
    let program = p.root().join(format!("app/build/target/{triple}/dev/bin/app"));
    assert_eq!(fakecc::elf_machine(&program), Some(machine), "{program:?}");

    // A machine with an emulator registered for the processor runs the program.
    let run = p.fracht(&format!("-C app run --target {triple}")).env("PATH", &path).assert();
    // The CI job that requires the cross compiler has no emulator.
    if machine::required("cross-compiler") || !run.succeeded() {
        run.failure()
            .stderr_has(&format!(
                "error: cannot run [..]/build/target/{triple}/dev/bin/app: Exec format error (os error 8)"
            ))
            .stderr_has(&format!(
                "  it was built for {triple} and cannot run on this machine; [..]"
            ));
    }
}

/// A library of the machine, built here with the real compiler and described
/// by a `.pc` file: the program starts from `fracht run` and `fracht test`
/// with no `LD_LIBRARY_PATH` or `DYLD_LIBRARY_PATH`, because fracht gives it
/// the library's directory as run path.
#[test]
fn a_shared_system_library_is_found_at_run_time_without_a_library_path() {
    let Some(cxx) = machine::cxx() else { return };
    let p = project()
        .file(
            "Fracht.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"11\"\n\n\
             [system-dependencies]\ngreet = \">=1.2\"\n",
        )
        .file(
            "src/main.cpp",
            "#include <greet.h>\n#include <cstdio>\nint main() { std::printf(\"%s %d\\n\", greet(), GREET_SHARED); }\n",
        )
        .file("tests/app_test.cpp", "#include <greet.h>\n#include <cstring>\nint main() { return std::strcmp(greet(), \"hello from greet\"); }\n")
        .file("include/app/app.hpp", "#pragma once\n")
        .file("../sys/include/greet.h", "#pragma once\nconst char *greet();\n")
        .file("../sys/greet.cpp", "#include \"greet.h\"\nconst char *greet() { return \"hello from greet\"; }\n")
        .build();
    let sys = p.root().with_file_name("sys");
    let shared = if cfg!(target_os = "macos") {
        "-dynamiclib -install_name @rpath/libgreet.dylib -o lib/libgreet.dylib"
    } else {
        "-shared -fPIC -Wl,-soname,libgreet.so -o lib/libgreet.so"
    };
    p.write(
        "../sys/lib/pkgconfig/greet.pc",
        &format!(
            "prefix={}\nlibdir=${{prefix}}/lib\n\
         Name: greet\nVersion: 1.2.11\n\
         Cflags: -I\"${{prefix}}/include\" -DGREET_SHARED=1\n\
         Libs: -L\"${{libdir}}\" -lgreet -Wl,-rpath,/nonexistent\n",
            sys.display()
        ),
    );
    p.command(&cxx).dir(&sys).args(&format!("{shared} -Iinclude greet.cpp")).assert().success();

    let pc_path = sys.join("lib/pkgconfig");
    let run = |command: &str| {
        p.fracht(command).env("PKG_CONFIG_PATH", &pc_path).env("PKG_CONFIG_LIBDIR", "")
    };
    run("run").assert().success().stdout_has("hello from greet 1");
    run("test").assert().success();
}

/// Only an archive is there, and it needs a library its file names under
/// `Libs.private` only: fracht links that as well.
#[test]
fn a_static_system_library_brings_its_private_libraries() {
    let Some(cxx) = machine::cxx() else { return };
    let p = project()
        .file(
            "Fracht.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"11\"\n\n\
             [system-dependencies]\ngreet = \"1\"\n",
        )
        .file("src/main.cpp", "#include <greet.h>\n#include <cstdio>\nint main() { std::printf(\"%s\\n\", greet()); }\n")
        .file("tests/app_test.cpp", "#include <greet.h>\nint main() { return greet()[0] == 'h' ? 0 : 1; }\n")
        .file("include/app/app.hpp", "#pragma once\n")
        .file("../sys/include/greet.h", "#pragma once\nconst char *greet();\n")
        .file("../sys/greet.cpp", "#include \"greet.h\"\nconst char *word();\nconst char *greet() { return word(); }\n")
        .file("../sys/word.cpp", "const char *word() { return \"hello from a static greet\"; }\n")
        .build();
    let sys = p.root().with_file_name("sys");
    p.write(
        "../sys/lib/pkgconfig/greet.pc",
        &format!(
            "prefix={}\nName: greet\nVersion: 1.0\nCflags: -I${{prefix}}/include\n\
         Libs: -L${{prefix}}/lib -lgreet\nLibs.private: -lword\n",
            sys.display()
        ),
    );
    p.command(&cxx).dir(&sys).args("-c -Iinclude greet.cpp word.cpp").assert().success();
    p.command("/usr/bin/ar").dir(&sys).args("rcs lib/libgreet.a greet.o").assert().success();
    p.command("/usr/bin/ar").dir(&sys).args("rcs lib/libword.a word.o").assert().success();

    let pc_path = sys.join("lib/pkgconfig");
    let run = |command: &str| {
        p.fracht(command).env("PKG_CONFIG_PATH", &pc_path).env("PKG_CONFIG_LIBDIR", "")
    };
    run("run").assert().success().stdout_has("hello from a static greet");
    run("test").assert().success();
}

#[test]
fn a_shell_script_of_the_package_generates_a_header_and_a_source_from_an_input() {
    if machine::cxx().is_none() || !machine::shell() {
        return;
    }
    let p = project()
        .file(
            "Fracht.toml",
            "[package]\nname = \"greeter\"\nversion = \"0.1.0\"\ncxx-std = \"11\"\n\n\
             [[generate]]\nname = \"greeting\"\ntool = \"sh\"\ninputs = [\"data/greeting.txt\"]\n\
             args = [\"tools/greeting.sh\", \"data/greeting.txt\", \"${output}\", \"${output:2}\"]\n\
             outputs = [\"greeting.hpp\", \"greeting.cpp\"]\n",
        )
        .file("data/greeting.txt", "Hello from the input\n")
        .file(
            "tools/greeting.sh",
            "text=$(cat \"$1\")\n\
             printf '#pragma once\\nconst char* greeting();\\n' > \"$2\"\n\
             printf '#include \"greeting.hpp\"\\nconst char* greeting() { return \"%s\"; }\\n' \"$text\" > \"$3\"\n",
        )
        .file("include/greeter/.keep", "")
        .file("src/main.cpp", "#include <cstdio>\n#include \"greeting.hpp\"\nint main() { std::puts(greeting()); }\n")
        .file("tests/.keep", "")
        .build();
    p.fracht("run")
        .assert()
        .success()
        .stderr_has("Generating greeter greeting")
        .stdout_has("Hello from the input");
    p.fracht("run")
        .assert()
        .success()
        .stderr_lacks("Generating")
        .stdout_has("Hello from the input");

    p.write("data/greeting.txt", "Changed on the way\n");
    p.fracht("run")
        .assert()
        .success()
        .stderr_has("Generating greeter greeting")
        .stderr_has("Compiling greeter generated/greeting/greeting.cpp")
        .stdout_has("Changed on the way");
}

/// Library A needs library B, which A finds through its own absolute run
/// path, as libraries built by package managers do; the program needs only
/// A. The bundle still starts once it is moved and both libraries are gone
/// from where they were built, with the environment cleared, directly and
/// through its start script.
#[test]
fn a_bundle_starts_elsewhere_without_the_libraries_it_was_built_with() {
    if !machine::linux() || !machine::env() {
        return;
    }
    let Some(cxx) = machine::cxx() else { return };
    let p = project()
        .file(
            "Fracht.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"11\"\n\n\
             [system-dependencies]\na = \"1\"\n\n\
             [[bundle.copy]]\nfrom = \"data\"\nto = \"share/app\"\n\n\
             [bundle.env]\nAPP_DATA = \"${bundle-dir}/share/app\"\n",
        )
        .file(
            "src/main.cpp",
            "#include <a.h>\n#include <cstdio>\n#include <cstdlib>\n\
             int main() { const char *data = std::getenv(\"APP_DATA\");\n\
             std::printf(\"%s, data in %s\\n\", a(), data ? data : \"(unset)\"); }\n",
        )
        .file("tests/app_test.cpp", "int main() {}\n")
        .file("include/app/app.hpp", "#pragma once\n")
        .file("data/greeting.txt", "hello\n")
        .file("../sys/a/include/a.h", "#pragma once\nconst char *a();\n")
        .file("../sys/a/a.cpp", "#include \"a.h\"\n#include <string>\nconst char *b();\n\
             const char *a() { static std::string text = std::string(\"from a, \") + b(); return text.c_str(); }\n")
        .file("../sys/b/b.cpp", "const char *b() { return \"from b\"; }\n")
        .build();
    let sys = p.root().with_file_name("sys");
    let b = sys.join("b");
    p.command(&cxx)
        .dir(&b)
        .args("-shared -fPIC -Wl,-soname,libB.so.1 -o libB.so.1 b.cpp")
        .assert()
        .success();
    std::os::unix::fs::symlink("libB.so.1", b.join("libB.so")).unwrap();
    p.command(&cxx)
        .dir(sys.join("a"))
        .args("-shared -fPIC -Wl,-soname,libA.so.1 -Wl,--enable-new-dtags -Iinclude -o libA.so.1 a.cpp -L../b -lB")
        .arg(format!("-Wl,-rpath,{}", b.display()))
        .assert()
        .success();
    std::os::unix::fs::symlink("libA.so.1", sys.join("a/libA.so")).unwrap();
    p.write(
        "../sys/pkgconfig/a.pc",
        &format!("prefix={}/a\nName: a\nVersion: 1.0\nCflags: -I${{prefix}}/include\nLibs: -L${{prefix}} -lA\n", sys.display()),
    );
    let run = |command: &str| {
        p.fracht(command).env("PKG_CONFIG_PATH", sys.join("pkgconfig")).env("PKG_CONFIG_LIBDIR", "")
    };
    run("run").assert().success().stdout_has("from a, from b, data in (unset)");
    run("bundle").assert().success().stderr_has(
        "Bundled build/dev/bundle: 1 program, 2 shared libraries, 1 copied file, 1 start script",
    );

    let moved = p.root().with_file_name("moved");
    std::fs::rename(p.root().join("build/dev/bundle"), &moved).unwrap();
    std::fs::remove_dir_all(&sys).unwrap();
    let moved = std::fs::canonicalize(&moved).unwrap();
    p.command("/usr/bin/env")
        .arg("-i")
        .arg(moved.join("bin/app"))
        .assert()
        .success()
        .stdout_has("from a, from b, data in (unset)");
    p.command("/usr/bin/env")
        .arg("-i")
        .arg(moved.join("app"))
        .assert()
        .success()
        .stdout_has(&format!("from a, from b, data in {}/share/app", moved.display()));
    assert_eq!(std::fs::read_to_string(moved.join("share/app/greeting.txt")).unwrap(), "hello\n");
}

/// As Homebrew installs libraries: `A` loads `B` by its absolute install
/// name, and `B` is a universal file for Apple silicon and Intel. A plugin
/// that the program opens loads `C`, which nothing else loads. The bundle
/// starts once it is moved and all of them are gone, with the environment
/// cleared, directly and through its start script and a link to it.
#[test]
fn a_bundle_for_macos_starts_elsewhere_without_the_libraries_it_was_built_with() {
    if !machine::macos() || !machine::env() {
        return;
    }
    let Some(cxx) = machine::cxx() else { return };
    let p = project()
        .file(
            "Fracht.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"11\"\n\n\
             [system-dependencies]\na = \"1\"\n\n\
             [run.env]\nAPP_PLUGIN = \"${package-dir}/plugins/plugin.so\"\n\n\
             [[bundle.copy]]\nfrom = \"plugins\"\nto = \"plugins\"\n\n\
             [bundle.env]\nAPP_PLUGIN = \"${bundle-dir}/plugins/plugin.so\"\n",
        )
        .file(
            "src/main.cpp",
            "#include <a.h>\n#include <cstdio>\n#include <cstdlib>\n#include <dlfcn.h>\n\
             int main() { std::printf(\"%s\\n\", a());\n\
             const char *path = std::getenv(\"APP_PLUGIN\");\n\
             if (!path) { std::printf(\"no plugin\\n\"); return 0; }\n\
             void *plugin = dlopen(path, RTLD_NOW);\n\
             if (!plugin) { std::printf(\"%s\\n\", dlerror()); return 1; }\n\
             typedef const char *(*text_of)();\n\
             std::printf(\"%s\\n\", reinterpret_cast<text_of>(dlsym(plugin, \"plugin_text\"))()); }\n",
        )
        .file("tests/app_test.cpp", "int main() {}\n")
        .file("include/app/app.hpp", "#pragma once\n")
        .file("../sys/a/include/a.h", "#pragma once\nconst char *a();\n")
        .file("../sys/a/a.cpp", "#include \"a.h\"\n#include <string>\nconst char *b();\n\
             const char *a() { static std::string text = std::string(\"from a, \") + b(); return text.c_str(); }\n")
        .file("../sys/b/b.cpp", "const char *b() { return \"from b\"; }\n")
        .file("../sys/c/c.cpp", "const char *c() { return \"from c\"; }\n")
        .file("../sys/plugin/plugin.cpp", "const char *c();\n\
             extern \"C\" const char *plugin_text() { return c(); }\n")
        .build();
    let sys = p.root().with_file_name("sys");
    let compile = |dir: &str, args: String| {
        p.command(&cxx).dir(sys.join(dir)).args(&args).assert().success();
    };
    let b = sys.join("b").display().to_string();
    compile(
        "b",
        format!(
            "-arch arm64 -arch x86_64 -dynamiclib -install_name {b}/libB.1.dylib -o libB.1.dylib b.cpp"
        ),
    );
    std::os::unix::fs::symlink("libB.1.dylib", sys.join("b/libB.dylib")).unwrap();
    let a = sys.join("a").display().to_string();
    compile(
        "a",
        format!(
            "-dynamiclib -install_name {a}/libA.dylib -Iinclude -o libA.dylib a.cpp -L../b -lB"
        ),
    );
    let c = sys.join("c").display().to_string();
    compile("c", format!("-dynamiclib -install_name {c}/libC.dylib -o libC.dylib c.cpp"));
    std::fs::create_dir_all(p.root().join("plugins")).unwrap();
    let plugin = p.root().join("plugins/plugin.so").display().to_string();
    compile("plugin", format!("-bundle -o {plugin} plugin.cpp -L../c -lC"));
    p.write(
        "../sys/pkgconfig/a.pc",
        &format!("prefix={a}\nName: a\nVersion: 1.0\nCflags: -I${{prefix}}/include\nLibs: -L${{prefix}} -lA\n"),
    );
    let run = |command: &str| {
        p.fracht(command).env("PKG_CONFIG_PATH", sys.join("pkgconfig")).env("PKG_CONFIG_LIBDIR", "")
    };
    run("run").assert().success().stdout_has("from a, from b\nfrom c");
    run("bundle")
        .assert()
        .success()
        .stderr_has("Bundled build/dev/bundle: 1 program, 3 shared libraries, 1 copied file, 1 start script")
        .stderr_has("note: the bundle leaves these libraries to the machine it runs on: libSystem.B.dylib, libc++.1.dylib\n");

    let moved = p.root().with_file_name("moved");
    std::fs::rename(p.root().join("build/dev/bundle"), &moved).unwrap();
    std::fs::remove_dir_all(&sys).unwrap();
    std::fs::remove_dir_all(p.root().join("build")).unwrap();
    std::fs::remove_dir_all(p.root().join("plugins")).unwrap();
    let moved = std::fs::canonicalize(&moved).unwrap();
    std::os::unix::fs::symlink(moved.join("app"), p.root().with_file_name("app-link")).unwrap();
    let start = |program: &std::path::Path| {
        p.command("/usr/bin/env").arg("-i").arg(program).assert().success()
    };
    start(&moved.join("bin/app")).stdout_has("from a, from b\nno plugin");
    start(&moved.join("app")).stdout_has("from a, from b\nfrom c");
    start(&p.root().with_file_name("app-link")).stdout_has("from a, from b\nfrom c");
    let lipo = p
        .command("/usr/bin/lipo")
        .arg("-archs")
        .arg(moved.join("lib/libB.1.dylib"))
        .assert()
        .success();
    assert!(
        lipo.stdout().contains("x86_64") && lipo.stdout().contains("arm64"),
        "{}",
        lipo.stdout()
    );
}

/// `app` uses `geometry` and `counter`; `geometry` uses `counter` too.
/// Both are shared libraries, so the counter that both bump exists once.
fn app_with_shared_packages() -> fracht_testkit::Project {
    project()
        .file(
            "Fracht.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"11\"\n\n\
             [dependencies]\ngeometry = { path = \"../geometry\" }\ncounter = { path = \"../counter\" }\n\n\
             [libraries]\nshared = [\"geometry\", \"counter\"]\n",
        )
        .file(
            "src/main.cpp",
            "#include <counter/counter.hpp>\n#include <geometry/geometry.hpp>\n#include <cstdio>\n\
             int main() { bump(); int area = square_area(3); std::printf(\"area %d, counted %d\\n\", area, counted()); }\n",
        )
        .file(
            "tests/app_test.cpp",
            "#include <counter/counter.hpp>\n#include <geometry/geometry.hpp>\n\
             int main() { bump(); square_area(2); return counted() == 2 ? 0 : 1; }\n",
        )
        .file("include/app/.keep", "")
        .file(
            "../geometry/Fracht.toml",
            "[package]\nname = \"geometry\"\nversion = \"1.4.0\"\ncxx-std = \"11\"\n\n\
             [dependencies]\ncounter = { path = \"../counter\" }\n",
        )
        .file("../geometry/include/geometry/geometry.hpp", "#pragma once\nint square_area(int side);\n")
        .file(
            "../geometry/src/geometry.cpp",
            "#include \"geometry/geometry.hpp\"\n#include <counter/counter.hpp>\n\
             int square_area(int side) { bump(); return side * side; }\n",
        )
        .file(
            "../counter/Fracht.toml",
            "[package]\nname = \"counter\"\nversion = \"0.2.0\"\ncxx-std = \"11\"\n",
        )
        .file(
            "../counter/include/counter/counter.hpp",
            "#pragma once\nvoid bump();\nint counted();\n",
        )
        .file(
            "../counter/src/counter.cpp",
            "#include \"counter/counter.hpp\"\nstatic int count = 0;\n\
             void bump() { ++count; }\nint counted() { return count; }\n",
        )
        .build()
}

/// The programs find both libraries through their run paths alone, and
/// the counter that the program and `geometry` bump is one.
#[test]
fn programs_and_tests_load_shared_packages_that_need_each_other_and_share_their_globals() {
    if machine::cxx().is_none() {
        return;
    }
    let p = app_with_shared_packages();
    let (geometry, counter) = if cfg!(target_os = "macos") {
        ("libgeometry.1.dylib", "libcounter.0.2.dylib")
    } else {
        ("libgeometry.so.1", "libcounter.so.0.2")
    };
    p.fracht("run")
        .assert()
        .success()
        .stderr_has(&format!("Linking {geometry}"))
        .stderr_has(&format!("Linking {counter}"))
        .stdout_has("area 9, counted 2");
    p.fracht("test").assert().success();
    assert!(p.root().join("build/dev/lib").join(geometry).is_file());
    assert!(!p.root().join("build/dev/lib/libcounter.a").exists());
}

/// The bundle of a program with two shared packages starts once it is
/// moved and the build directory is gone, with the environment cleared.
#[test]
fn a_bundle_carries_the_shared_packages_of_its_program() {
    if !machine::bundles_libraries() || !machine::env() || machine::cxx().is_none() {
        return;
    }
    let p = app_with_shared_packages();
    p.fracht("bundle")
        .assert()
        .success()
        .stderr_has("Bundled build/dev/bundle: 1 program, [..] shared libraries");
    let moved = p.root().with_file_name("moved");
    std::fs::rename(p.root().join("build/dev/bundle"), &moved).unwrap();
    std::fs::remove_dir_all(p.root().join("build")).unwrap();
    let (geometry, counter) = if cfg!(target_os = "macos") {
        ("libgeometry.1.dylib", "libcounter.0.2.dylib")
    } else {
        ("libgeometry.so.1", "libcounter.so.0.2")
    };
    assert!(moved.join("lib").join(geometry).is_file());
    assert!(moved.join("lib").join(counter).is_file());
    p.command("/usr/bin/env")
        .arg("-i")
        .arg(std::fs::canonicalize(&moved).unwrap().join("bin/app"))
        .assert()
        .success()
        .stdout_has("area 9, counted 2");
}

/// `core` is itself a shared library, with a program and a test; its
/// dependency `counter` stays static and goes into `core` alone.
fn shared_core() -> fracht_testkit::Project {
    project()
        .file(
            "Fracht.toml",
            "[package]\nname = \"core\"\nversion = \"1.4.0\"\ncxx-std = \"11\"\nlibrary = \"shared\"\n\n\
             [dependencies]\ncounter = { path = \"../counter\" }\n",
        )
        .file("include/core/core.hpp", "#pragma once\nint square_area(int side);\n")
        .file(
            "src/core.cpp",
            "#include \"core/core.hpp\"\n#include <counter/counter.hpp>\n\
             int square_area(int side) { bump(); return side * side; }\n",
        )
        .file(
            "src/main.cpp",
            "#include \"core/core.hpp\"\n#include <counter/counter.hpp>\n#include <cstdio>\n\
             int main() { bump(); int area = square_area(3); std::printf(\"area %d, counted %d\\n\", area, counted()); }\n",
        )
        .file(
            "tests/core_test.cpp",
            "#include \"core/core.hpp\"\n#include <counter/counter.hpp>\n\
             int main() { bump(); square_area(2); return counted() == 2 ? 0 : 1; }\n",
        )
        .file(
            "../counter/Fracht.toml",
            "[package]\nname = \"counter\"\nversion = \"0.2.0\"\ncxx-std = \"11\"\n",
        )
        .file(
            "../counter/include/counter/counter.hpp",
            "#pragma once\nvoid bump();\nint counted();\nint unused_by_core();\n",
        )
        .file(
            "../counter/src/counter.cpp",
            "#include \"counter/counter.hpp\"\nstatic int count = 0;\n\
             void bump() { ++count; }\nint counted() { return count; }\n",
        )
        .file(
            "../counter/src/other.cpp",
            "#include \"counter/counter.hpp\"\nint unused_by_core() { return 42; }\n",
        )
        .build()
}

/// The program and the test of a shared package load it through a run
/// path, and what they call of its static dependency is the one copy in
/// it. What the shared library did not take from that dependency, they
/// cannot call.
#[test]
fn a_shared_package_runs_and_tests_itself_and_its_static_dependency_is_inside_it() {
    if machine::cxx().is_none() {
        return;
    }
    let p = shared_core();
    let core = if cfg!(target_os = "macos") { "libcore.1.dylib" } else { "libcore.so.1" };
    p.fracht("run")
        .assert()
        .success()
        .stderr_has(&format!("Linking {core}"))
        .stdout_has("area 9, counted 2");
    p.fracht("test").assert().success();
    assert!(p.root().join("build/dev/lib").join(core).is_file());

    let main = p.read("src/main.cpp");
    p.write("src/main.cpp", &main.replace("bump();", "bump(); unused_by_core();"));
    p.fracht("build")
        .assert()
        .failure()
        .stderr_has("unused_by_core")
        .stderr_has("Linking core failed");
}

#[test]
fn the_bundle_of_a_shared_package_holds_its_program_and_its_library() {
    if !machine::bundles_libraries() || !machine::env() || machine::cxx().is_none() {
        return;
    }
    let p = shared_core();
    p.fracht("bundle")
        .assert()
        .success()
        .stderr_has("Bundled build/dev/bundle: 1 program, 1 shared library");
    let moved = p.root().with_file_name("moved");
    std::fs::rename(p.root().join("build/dev/bundle"), &moved).unwrap();
    std::fs::remove_dir_all(p.root().join("build")).unwrap();
    let core = if cfg!(target_os = "macos") { "libcore.1.dylib" } else { "libcore.so.1" };
    assert!(moved.join("lib").join(core).is_file());
    p.command("/usr/bin/env")
        .arg("-i")
        .arg(std::fs::canonicalize(&moved).unwrap().join("bin/core"))
        .assert()
        .success()
        .stdout_has("area 9, counted 2");
}

/// A workspace whose top makes `core` a shared library for every member:
/// `app` and its test load it, and so does the bundle of `app`.
#[test]
fn a_workspace_top_makes_a_member_shared_for_the_others() {
    if machine::cxx().is_none() {
        return;
    }
    let p = project()
        .file(
            "Fracht.toml",
            "[workspace]\nmembers = [\"app\", \"core\"]\n\n\
             [workspace.package]\nversion = \"1.4.0\"\ncxx-std = \"11\"\n\n\
             [libraries]\nshared = [\"core\"]\n",
        )
        .file(
            "app/Fracht.toml",
            "[package]\nname = \"app\"\nversion.workspace = true\ncxx-std.workspace = true\n\n\
             [dependencies]\ncore = { path = \"../core\" }\n",
        )
        .file("app/include/app/.keep", "")
        .file(
            "app/src/main.cpp",
            "#include <core/core.hpp>\n#include <cstdio>\n\
             int main() { bump(); bump(); std::printf(\"counted %d\\n\", counted()); }\n",
        )
        .file(
            "app/tests/app_test.cpp",
            "#include <core/core.hpp>\nint main() { bump(); return counted() == 1 ? 0 : 1; }\n",
        )
        .file(
            "core/Fracht.toml",
            "[package]\nname = \"core\"\nversion.workspace = true\ncxx-std.workspace = true\n",
        )
        .file("core/include/core/core.hpp", "#pragma once\nvoid bump();\nint counted();\n")
        .file(
            "core/src/core.cpp",
            "#include \"core/core.hpp\"\nstatic int count = 0;\n\
             void bump() { ++count; }\nint counted() { return count; }\n",
        )
        .file(
            "core/tests/core_test.cpp",
            "#include \"core/core.hpp\"\nint main() { bump(); return counted() == 1 ? 0 : 1; }\n",
        )
        .build();
    let file = if cfg!(target_os = "macos") { "libcore.1.dylib" } else { "libcore.so.1" };
    p.fracht("run -p app")
        .assert()
        .success()
        .stderr_has(&format!("Linking {file}"))
        .stdout_has("counted 2");
    p.fracht("test").assert().success().stderr_lacks("Compiling core src/core.cpp");
    p.fracht("build").assert().success().stderr_lacks("Compiling").stderr_lacks("Linking");
    let built = p.files_below("build");
    let libraries: Vec<&String> = built
        .iter()
        .filter(|path| path.rsplit('/').next().is_some_and(|name| name.starts_with("libcore")))
        .filter(|path| !path.split('/').any(|part| part == "fingerprint"))
        .collect();
    assert_eq!(libraries, [&format!("dev/core/lib/{file}")], "{built:#?}");
    p.fracht("run -p app").assert().success().stdout_has("counted 2");

    if !machine::bundles_libraries() || !machine::env() {
        return;
    }
    p.fracht("bundle -p app")
        .assert()
        .success()
        .stderr_has("Bundled build/dev/app/bundle: 1 program, 1 shared library");
    let moved = p.root().with_file_name("moved");
    std::fs::rename(p.root().join("build/dev/app/bundle"), &moved).unwrap();
    std::fs::remove_dir_all(p.root().join("build")).unwrap();
    let core = if cfg!(target_os = "macos") { "libcore.1.dylib" } else { "libcore.so.1" };
    assert!(moved.join("lib").join(core).is_file());
    p.command("/usr/bin/env")
        .arg("-i")
        .arg(std::fs::canonicalize(&moved).unwrap().join("bin/app"))
        .assert()
        .success()
        .stdout_has("counted 2");
}

#[test]
fn a_generator_built_from_a_build_dependency_writes_a_header_the_program_uses() {
    if machine::cxx().is_none() {
        return;
    }
    let generator = "#include <fstream>\n#include <string>\n\
                     int main(int argc, char** argv) {\n\
                     \x20   if (argc != 4) return 2;\n\
                     \x20   std::ifstream in(argv[1]);\n\
                     \x20   std::string name;\n\
                     \x20   std::getline(in, name);\n\
                     \x20   std::ofstream out(argv[3]);\n\
                     \x20   out << \"#pragma once\\ninline const char* \" << name << \"() { return \\\"\" << name << \" v1\\\"; }\\n\";\n\
                     }\n";
    let p = project()
        .file("Fracht.toml", "[workspace]\nmembers = [\"app\", \"tools/schemac\"]\n")
        .file(
            "tools/schemac/Fracht.toml",
            "[package]\nname = \"schemac\"\nversion = \"0.1.0\"\ncxx-std = \"98\"\n",
        )
        .file("tools/schemac/src/main.cpp", generator)
        .file("tools/schemac/include/.keep", "")
        .file("tools/schemac/tests/.keep", "")
        .file(
            "app/Fracht.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"98\"\n\n\
             [build-dependencies]\nschemac = { path = \"../tools/schemac\" }\n\n\
             [[generate]]\nname = \"schema\"\ntool = \"${bin:schemac}\"\nfor-each = \"schemas/*.schema\"\n\
             args = [\"${input}\", \"-o\", \"${output}\"]\noutputs = [\"${stem}.hpp\"]\n",
        )
        .file("app/schemas/greeting.schema", "greeting\n")
        .file(
            "app/src/main.cpp",
            "#include <iostream>\n#include \"greeting.hpp\"\nint main() { std::cout << greeting() << '\\n'; }\n",
        )
        .file("app/include/.keep", "")
        .file("app/tests/.keep", "")
        .build();
    p.fracht("run -p app")
        .assert()
        .success()
        .stderr_has("     Linking schemac")
        .stderr_has("  Generating app schema schemas/greeting.schema")
        .stdout_has("greeting v1");
    p.fracht("build -p app")
        .assert()
        .success()
        .stderr_lacks("Generating")
        .stderr_lacks("Compiling");

    p.write("tools/schemac/src/main.cpp", &generator.replace(" v1", " v2"));
    p.fracht("run -p app")
        .assert()
        .success()
        .stderr_has("   Compiling schemac src/main.cpp")
        .stderr_has("  Generating app schema schemas/greeting.schema")
        .stderr_has("   Compiling app src/main.cpp")
        .stdout_has("greeting v2");
}

/// Frameworks as Homebrew's Qt has them, built with the compiler of this
/// Mac under `sys/fw`: `Mini` loads `Base`, and `Base` loads the plain
/// library `libplain.dylib`. Each has `Versions/A` with its binary, its
/// `Resources` and `Headers`, a debug variant, and the links that make
/// the directory a framework. `Base` has two links in `Resources`, one
/// inside the framework and one out of it.
fn framework_app(
    cxx: &std::path::Path,
    extra_flags: &str,
    rpath_ids: bool,
) -> std::io::Result<fracht_testkit::Project> {
    let p = project()
        .file(
            "Fracht.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"11\"\n\n\
             [system-dependencies]\nmini = \"1\"\n",
        )
        .file(
            "src/main.cpp",
            "#include <CoreFoundation/CoreFoundation.h>\n#include <cstdio>\nconst char *mini();\n\
             int main() { std::printf(\"%s %d\\n\", mini(), static_cast<int>(CFStringGetLength(CFSTR(\"abc\")))); }\n",
        )
        .file("tests/app_test.cpp", "int main() {}\n")
        .file("include/app/app.hpp", "#pragma once\n")
        .file("../sys/plain/plain.cpp", "const char *plain() { return \"plain\"; }\n")
        .file(
            "../sys/fw/Base.cpp",
            "#include <string>\nconst char *plain();\n\
             const char *base() { static std::string t = std::string(\"base+\") + plain(); return t.c_str(); }\n",
        )
        .file(
            "../sys/fw/Mini.cpp",
            "#include <string>\nconst char *base();\n\
             const char *mini() { static std::string t = std::string(\"mini+\") + base(); return t.c_str(); }\n",
        )
        .file("../sys/secret.txt", "secret\n")
        .build();
    let sys = p.root().with_file_name("sys");
    let compile = |dir: &std::path::Path, args: String| {
        p.command(cxx).dir(dir).args(&args).assert().success();
    };
    let plain = sys.join("plain").display().to_string();
    compile(
        &sys.join("plain"),
        format!("-dynamiclib -install_name {plain}/libplain.dylib -o libplain.dylib plain.cpp"),
    );
    let fw = sys.join("fw");
    for (name, link) in [
        ("Base", format!("-L{plain} -lplain")),
        ("Mini", format!("-F{} -framework Base", fw.display())),
    ] {
        let binary = fw.join(format!("{name}.framework/Versions/A/{name}"));
        let id = if rpath_ids {
            format!("@rpath/{name}.framework/Versions/A/{name}")
        } else {
            binary.display().to_string()
        };
        framework_files(&fw, name)?;
        compile(
            &fw,
            format!("-dynamiclib -install_name {id} -o {} {name}.cpp {link}", binary.display()),
        );
        framework_links(&fw, name)?;
    }
    let resources = fw.join("Base.framework/Versions/A/Resources");
    p.write("../sys/fw/Base.framework/Versions/A/Resources/greeting.txt", "hello\n");
    std::os::unix::fs::symlink("../../../../../secret.txt", resources.join("outside.txt"))?;
    std::os::unix::fs::symlink("greeting.txt", resources.join("greeting.link"))?;
    p.write(
        "../sys/pkgconfig/mini.pc",
        &format!(
            "prefix={}\nName: mini\nVersion: 1.0\nLibs: -F${{prefix}} -framework Mini {extra_flags}\n",
            fw.display()
        ),
    );
    Ok(p)
}

/// The directories and files of a framework `name` under `fw`, but its binary.
fn framework_files(fw: &std::path::Path, name: &str) -> std::io::Result<()> {
    let version = fw.join(format!("{name}.framework/Versions/A"));
    std::fs::create_dir_all(version.join("Resources"))?;
    std::fs::create_dir_all(version.join("Headers"))?;
    std::fs::write(version.join(format!("Headers/{name}.h")), "#pragma once\n")?;
    std::fs::write(
        version.join("Resources/Info.plist"),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\n\
             <key>CFBundleExecutable</key><string>{name}</string>\n\
             <key>CFBundleIdentifier</key><string>test.fracht.{name}</string>\n\
             <key>CFBundlePackageType</key><string>FMWK</string>\n\
             <key>CFBundleVersion</key><string>1</string>\n</dict></plist>\n"
        ),
    )
}

/// The debug variant and the links of a framework `name` under `fw`, whose binary is built.
fn framework_links(fw: &std::path::Path, name: &str) -> std::io::Result<()> {
    let version = fw.join(format!("{name}.framework/Versions/A"));
    std::fs::copy(version.join(name), version.join(format!("{name}_debug")))?;
    let top = fw.join(format!("{name}.framework"));
    std::os::unix::fs::symlink("A", top.join("Versions/Current"))?;
    for (link, target) in [
        (name, format!("Versions/Current/{name}")),
        ("Resources", "Versions/Current/Resources".to_owned()),
        ("Headers", "Versions/Current/Headers".to_owned()),
    ] {
        std::os::unix::fs::symlink(target, top.join(link))?;
    }
    Ok(())
}

/// The files and links below `dir`, sorted, a link with its target.
fn tree(dir: &std::path::Path) -> std::io::Result<Vec<String>> {
    fn walk(dir: &std::path::Path, prefix: &str, found: &mut Vec<String>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                found.push(format!("{name} -> {}", std::fs::read_link(entry.path())?.display()));
            } else if kind.is_dir() {
                walk(&entry.path(), &format!("{name}/"), found)?;
            } else {
                found.push(name);
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    walk(dir, "", &mut found)?;
    found.sort();
    Ok(found)
}

fn framework_bundle(p: &fracht_testkit::Project) -> fracht_testkit::Cmd {
    let sys = p.root().with_file_name("sys");
    p.fracht("bundle").env("PKG_CONFIG_PATH", sys.join("pkgconfig")).env("PKG_CONFIG_LIBDIR", "")
}

#[test]
fn a_bundle_for_macos_carries_the_frameworks_its_program_loads() {
    if !machine::macos() || !machine::env() {
        return;
    }
    let Some(cxx) = machine::cxx() else { return };
    let p = framework_app(&cxx, "-framework CoreFoundation", false).unwrap();
    let sys = p.root().with_file_name("sys");
    framework_bundle(&p)
        .assert()
        .success()
        .stderr_has("     Bundled build/dev/bundle: 1 program, 1 shared library, 2 frameworks")
        .stderr_has(
            "note: the bundle leaves these libraries to the machine it runs on: \
             CoreFoundation.framework, libSystem.B.dylib, libc++.1.dylib\n",
        )
        .stderr_has(
            "note: the framework Base.framework has a symbolic link that fracht does not copy: \
             Versions/A/Resources/outside.txt -> ../../../../../secret.txt",
        );
    let bundle = p.root().join("build/dev/bundle");
    let seals = |tree: Vec<String>| -> Vec<String> {
        tree.into_iter().filter(|path| !path.contains("_CodeSignature")).collect()
    };
    let mut expected = vec!["bin/app".to_owned(), "lib/libplain.dylib".to_owned()];
    for name in ["Base", "Mini"] {
        let top = format!("Frameworks/{name}.framework");
        expected.extend([
            format!("{top}/{name} -> Versions/Current/{name}"),
            format!("{top}/Resources -> Versions/Current/Resources"),
            format!("{top}/Versions/A/{name}"),
            format!("{top}/Versions/A/Resources/Info.plist"),
            format!("{top}/Versions/Current -> A"),
        ]);
    }
    expected.extend([
        "Frameworks/Base.framework/Versions/A/Resources/greeting.link -> greeting.txt".to_owned(),
        "Frameworks/Base.framework/Versions/A/Resources/greeting.txt".to_owned(),
    ]);
    expected.sort();
    assert_eq!(seals(tree(&bundle).unwrap()), expected);

    let load_names = |file: &str| -> Vec<String> {
        let out = p.command("/usr/bin/otool").arg("-L").arg(bundle.join(file)).assert().success();
        out.stdout()
            .lines()
            .skip(1)
            .map(|line| line.split(" (").next().unwrap().trim().to_owned())
            .collect()
    };
    assert_eq!(
        load_names("bin/app"),
        [
            "@loader_path/../Frameworks/Mini.framework/Versions/A/Mini",
            "/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation",
            "/usr/lib/libc++.1.dylib",
            "/usr/lib/libSystem.B.dylib",
        ]
    );

    let moved = p.root().with_file_name("moved");
    std::fs::rename(&bundle, &moved).unwrap();
    std::fs::remove_dir_all(&sys).unwrap();
    std::fs::remove_dir_all(p.root().join("build")).unwrap();
    let moved = std::fs::canonicalize(&moved).unwrap();
    for name in ["Base", "Mini"] {
        p.command("/usr/bin/codesign")
            .arg("--verify")
            .arg("--deep")
            .arg("--strict")
            .arg(moved.join(format!("Frameworks/{name}.framework")))
            .assert()
            .success();
    }
    p.command("/usr/bin/env")
        .arg("-i")
        .arg(moved.join("bin/app"))
        .assert()
        .success()
        .stdout_has("mini+base+plain 3");
    let started =
        p.command(moved.join("bin/app")).env("DYLD_PRINT_LIBRARIES", "1").assert().success();
    let images: Vec<&str> = started
        .stderr()
        .lines()
        .filter_map(|line| line.find(" /").map(|at| line[at + 1..].trim()))
        .filter(|path| !path.starts_with("/usr/lib/") && !path.starts_with("/System/"))
        .collect();
    assert!(images.iter().any(|path| path.ends_with("/Frameworks/Base.framework/Versions/A/Base")));
    assert!(images.iter().any(|path| path.ends_with("/lib/libplain.dylib")));
    let moved_text = moved.display().to_string();
    assert!(
        images.iter().all(|path| path.starts_with(&moved_text) || path.ends_with("/bin/app")),
        "{images:#?}"
    );
}

#[test]
fn a_framework_that_is_gone_stops_the_bundle_and_nothing_is_written() {
    if !machine::macos() || !machine::env() {
        return;
    }
    let Some(cxx) = machine::cxx() else { return };
    let p = framework_app(&cxx, "-framework CoreFoundation", false).unwrap();
    let sys = p.root().with_file_name("sys");
    p.fracht("build")
        .env("PKG_CONFIG_PATH", sys.join("pkgconfig"))
        .env("PKG_CONFIG_LIBDIR", "")
        .assert()
        .success();
    let base = sys.join("fw/Base.framework/Versions/A/Base");
    std::fs::remove_file(&base).unwrap();
    let base_link = sys.join("fw/Base.framework/Base");
    assert!(std::fs::metadata(&base_link).is_err(), "the link dangles");
    framework_bundle(&p)
        .assert()
        .failure()
        .stderr_has("Mini.framework/Versions/A/Mini loads ")
        .stderr_has("Base.framework/Versions/A/Base, which is found nowhere")
        .stderr_has("it is no library of macOS");
    assert!(!p.root().join("build/dev/bundle").exists());
}

/// Frameworks as vendors ship them: their ids start with `@rpath/`, and the
/// `.pc` file's own run path is dropped. fracht links the program with a
/// run path to the directory of the frameworks, so that `fracht run` starts
/// it, and the bundle holds no run path into this machine.
#[test]
fn frameworks_with_rpath_ids_run_from_the_build_and_start_from_the_bundle() {
    if !machine::macos() || !machine::env() {
        return;
    }
    let Some(cxx) = machine::cxx() else { return };
    let p = framework_app(&cxx, "-framework CoreFoundation -Wl,-rpath,${prefix}", true).unwrap();
    let sys = p.root().with_file_name("sys");
    let env = |command: &str| {
        p.fracht(command).env("PKG_CONFIG_PATH", sys.join("pkgconfig")).env("PKG_CONFIG_LIBDIR", "")
    };
    env("run").assert().success().stdout_has("mini+base+plain 3");
    env("bundle").assert().success().stderr_has("1 program, 1 shared library, 2 frameworks");

    let bundle = p.root().join("build/dev/bundle");
    let run_paths = |file: &str| -> Vec<String> {
        let out = p.command("/usr/bin/otool").arg("-l").arg(bundle.join(file)).assert().success();
        let lines: Vec<&str> = out.stdout().lines().map(str::trim).collect();
        let at = |line: &&str| line.starts_with("path ");
        let after = |index: usize| lines.get(index + 1).filter(|next| at(next));
        let found = lines.iter().enumerate().filter(|(_, line)| **line == "cmd LC_RPATH");
        found
            .filter_map(|(index, _)| after(index + 1).or(after(index + 2)))
            .map(|line| {
                line.trim_start_matches("path ").split(" (").next().unwrap_or("").to_owned()
            })
            .collect()
    };
    for file in [
        "bin/app",
        "Frameworks/Mini.framework/Versions/A/Mini",
        "Frameworks/Base.framework/Versions/A/Base",
        "lib/libplain.dylib",
    ] {
        let paths = run_paths(file);
        assert!(paths.iter().all(|path| path.starts_with('@')), "{file}: {paths:?}");
    }
    assert_eq!(run_paths("bin/app"), ["@executable_path/../lib"]);

    let moved = p.root().with_file_name("moved");
    std::fs::rename(&bundle, &moved).unwrap();
    std::fs::remove_dir_all(&sys).unwrap();
    std::fs::remove_dir_all(p.root().join("build")).unwrap();
    let moved = std::fs::canonicalize(&moved).unwrap();
    p.command("/usr/bin/env")
        .arg("-i")
        .arg(moved.join("bin/app"))
        .assert()
        .success()
        .stdout_has("mini+base+plain 3");
}
