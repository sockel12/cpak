use std::fs;

use fracht_testkit::{Project, fakecc, package, project, registry};

/// An application with `cxx-std` as given and the path dependency `low`
/// with its own, neither with tests, so googletest is not in the build.
fn app_and_low(app_std: &str, low_std: &str) -> Project {
    let manifest = format!(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"{app_std}\"\n\n\
         [dependencies]\nlow = {{ path = \"../low\" }}\n"
    );
    let p = project()
        .file("Fracht.toml", &manifest)
        .file("include/app/app.hpp", "#pragma once\n")
        .file("src/app.cpp", "#include \"app/app.hpp\"\n")
        .file("src/main.cpp", "int main() {}\n")
        .file("tests/.keep", "")
        .build();
    p.write(
        "../low/Fracht.toml",
        &format!("[package]\nname = \"low\"\nversion = \"1.0.0\"\ncxx-std = \"{low_std}\"\n"),
    );
    p.write("../low/include/low/low.hpp", "#pragma once\n");
    p.write("../low/src/low.cpp", "#include \"low/low.hpp\"\n");
    p.write("../low/tests/.keep", "");
    p
}

#[test]
fn the_level_is_the_roots_and_the_dialect_each_packages() {
    let p = app_and_low("20", "gnu17");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();

    let low = gcc.compilation_of("src/low.cpp");
    assert!(low.has("-std=gnu++20") && !low.has("-std=c++20"), "{:?}", low.args);
    for source in ["src/app.cpp", "src/main.cpp"] {
        let own = gcc.compilation_of(source);
        assert!(own.has("-std=c++20") && !own.has("-std=gnu++20"), "{:?}", own.args);
    }

    p.write("Fracht.toml", &p.read("Fracht.toml").replace("\"20\"", "\"gnu20\""));
    p.write("../low/Fracht.toml", &p.read("../low/Fracht.toml").replace("gnu17", "17"));
    gcc.clear_invocations();
    p.fracht("build").toolchain(&gcc).assert().success();
    assert!(gcc.compilation_of("src/main.cpp").has("-std=gnu++20"));
    assert!(gcc.compilation_of("src/low.cpp").has("-std=c++20"));
}

#[test]
fn changing_only_the_dialect_recompiles_that_package() {
    let p = app_and_low("17", "17");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    p.fracht("build").toolchain(&gcc).assert().success().stderr_lacks("Compiling");

    p.write("../low/Fracht.toml", &p.read("../low/Fracht.toml").replace("\"17\"", "\"gnu17\""));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling low src/low.cpp")
        .stderr_lacks("Compiling app");
}

#[test]
fn old_gcc_knows_the_gnu_dialect_only_as_a_draft_too() {
    let p = app_and_low("gnu11", "gnu11");
    let gcc = p.install(fakecc::gcc("4.4.7"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has(
            "warning: GCC 4.4.7 knows GNU C++11 only as a draft (-std=gnu++0x); \
             parts of the standard may be missing",
        )
        .stderr_lacks("(-std=c++0x)");
    assert!(gcc.compilation_of("src/low.cpp").has("-std=gnu++0x"));

    p.write("Fracht.toml", &p.read("Fracht.toml").replace("gnu11", "gnu14"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has(
            "error: GCC 4.4.7 ([..]g++) does not support C++14, which this package requires",
        )
        .stderr_has("  the newest standard it accepts is C++11, and that only partially");
}

#[test]
fn a_gnu_dependency_is_resolved_by_its_level_and_keeps_its_dialect_through_publish() {
    let lib = package("mylib").build();
    let reg = registry().package("zlib", "1.3.1").publish(&lib);
    lib.write("Fracht.toml", &lib.read("Fracht.toml").replace("\"17\"", "\"gnu17\""));
    lib.fracht("package --index-line")
        .assert()
        .success()
        .stdout_has("{\"name\":\"mylib\",\"vers\":\"0.1.0\",\"cxx-std\":\"gnu17\",[..]");
    lib.fracht("publish").assert().success();
    let index = fs::read_to_string(reg.dir().join("my/li/mylib")).unwrap();
    assert!(index.contains("\"cxx-std\":\"gnu17\""), "{index}");

    let settings = format!("[registries.default]\nindex = \"{}\"\n", reg.dir().display());
    let user = |std: &str| {
        let manifest = format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"{std}\"\n\n\
             [dependencies]\nmylib = \"0.1\"\n"
        );
        let p = package("app").file("Fracht.toml", &manifest).build();
        p.write_home("config.toml", &settings);
        p
    };
    let older = user("14");
    older.fracht("tree").assert().failure().stderr_has("[..]mylib 0.1.0 requires C++17[..]");

    let same = user("17");
    let gcc = same.install(fakecc::gcc("13.2.0"));
    same.fracht("build").toolchain(&gcc).assert().success();
    assert!(gcc.compilation_of("src/mylib.cpp").has("-std=gnu++17"));
    assert!(gcc.compilation_of("src/app.cpp").has("-std=c++17"));
}

#[test]
fn other_spellings_of_the_gnu_dialect_name_the_right_one() {
    let p = app_and_low("gnu++17", "17");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("unknown C++ standard `gnu++17`; it is written \"gnu17\"");
}

#[test]
fn cmake_package_in_the_gnu_dialect_turns_on_the_extensions() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dependencies]\ngreet = { path = \"../greet\" }\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    p.write(
        "../greet/Fracht.toml",
        "[package]\nname = \"greet\"\nversion = \"1.0.0\"\ncxx-std = \"gnu11\"\n\n\
         [build]\nsystem = \"cmake\"\n\n[exports]\nlibs = [\"greet\"]\n",
    );
    p.write("../greet/CMakeLists.txt", "project(greet CXX)\n# installs: lib/libgreet.a\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success();

    let toolchain = p.read("build/dev/cmake/greet/toolchain.cmake");
    for line in [
        "set(CMAKE_CXX_STANDARD 17)",
        "set(CMAKE_CXX_EXTENSIONS ON)",
        "set(CMAKE_CXX_FLAGS \"-std=gnu++17\" CACHE STRING \"\" FORCE)",
    ] {
        assert!(toolchain.contains(line), "`{line}` is missing in\n{toolchain}");
    }
}
