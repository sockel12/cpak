use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use fracht_core::archive::{self, Entry};
use fracht_core::checksum::Sha256;
use fracht_testkit::{Project, fakecc, package, project, registry};

const GREET_MANIFEST: &str = "[package]\nname = \"greet\"\nversion = \"1.2.0\"\ncxx-std = \"11\"\n\n\
    [dependencies]\n\n[build]\nsystem = \"cmake\"\n\n[build.cmake]\noptions = { GREET_SHOUT = \"ON\" }\n\n\
    [exports]\nlibs = [\"greet\"]\n";
const GREET_LISTS: &str =
    "project(greet CXX)\n# installs: lib/libgreet.a\n# installs: include/greet/greet.h\n";
const BASE: &str = "build/dev/cmake/greet";

/// An application next to `greet`, a package that CMake builds.
fn app_using_greet() -> Project {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dependencies]\ngreet = { path = \"../greet\" }\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    p.write("../greet/Fracht.toml", GREET_MANIFEST);
    p.write("../greet/CMakeLists.txt", GREET_LISTS);
    p.write("../greet/include/greet/greet.h", "#pragma once\n");
    p.write("../greet/src/greet.cpp", "#include \"greet/greet.h\"\n");
    p
}

fn add_dependencies(p: &Project, manifest: &str, lines: &str) {
    let dependencies = format!("[dependencies]\n{lines}");
    p.write(manifest, &p.read(manifest).replace("[dependencies]\n", &dependencies));
}

#[test]
fn cmake_package_is_configured_built_and_linked() {
    let p = app_using_greet();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .success()
        .stderr_has(" Configuring greet")
        .stderr_has("    Building greet")
        .stderr_lacks("Configuring done");

    let configure = &cmake.configurations()[0];
    assert!(configure.args[0].ends_with("/greet"), "{:?}", configure.args);
    assert_eq!(configure.args[1], "-DGREET_SHOUT=ON");
    assert!(configure.args[2].starts_with("-DCMAKE_TOOLCHAIN_FILE="));
    assert!(configure.args[2].ends_with(&format!("{BASE}/toolchain.cmake")));
    assert!(configure.args[3].starts_with("-DCMAKE_INSTALL_PREFIX="));
    assert!(configure.args[3].ends_with(&format!("{BASE}/prefix")));
    assert_eq!(configure.args[4..], ["-DCMAKE_BUILD_TYPE=Release"]);
    assert!(configure.cwd.ends_with(format!("{BASE}/build")));
    let build = &cmake.builds()[0];
    assert_eq!(build.args[2..], ["--target", "install"]);

    let toolchain = p.read(format!("{BASE}/toolchain.cmake"));
    for line in [
        format!("set(CMAKE_CXX_COMPILER \"{}\")", gcc.cxx().display()),
        "set(CMAKE_CXX_STANDARD 17)".to_owned(),
        "set(CMAKE_CXX_FLAGS_RELEASE \"-O0 -g\" CACHE STRING \"\" FORCE)".to_owned(),
    ] {
        assert!(toolchain.contains(&line), "`{line}` is missing in\n{toolchain}");
    }

    let compile = gcc.compilation_of("src/app.cpp");
    let include = format!("{BASE}/prefix/include");
    assert!(compile.args.iter().any(|arg| arg.ends_with(&include)), "{:?}", compile.args);
    let link = gcc.link_of("bin/app");
    let position = |name: &str| link.args.iter().position(|arg| arg.ends_with(name)).unwrap();
    assert!(position("libapp.a") < position("prefix/lib/libgreet.a"));
    assert_eq!(p.read(format!("{BASE}/prefix/include/greet/greet.h")), "#pragma once\n");

    p.fracht("build --release -v")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .success()
        .stderr_has("-- Configuring done");
    let release = p.read("build/release/cmake/greet/toolchain.cmake");
    assert!(release.contains("set(CMAKE_CXX_FLAGS_RELEASE \"-O2 -DNDEBUG\""), "{release}");
}

#[test]
fn cmake_runs_again_only_for_what_changed() {
    let p = app_using_greet();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    let build = || p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success();
    build();

    cmake.clear_invocations();
    build().stderr_lacks("greet");
    assert!(cmake.configurations().is_empty() && cmake.builds().is_empty());

    p.write("../greet/src/greet.cpp", "// changed\n");
    build()
        .stderr_has("Building greet")
        .stderr_lacks("Configuring greet")
        .stderr_has("Linking app");

    p.write("../greet/Fracht.toml", &GREET_MANIFEST.replace("\"ON\"", "\"OFF\""));
    build().stderr_has("Configuring greet").stderr_has("Building greet");
    assert!(cmake.configurations().last().unwrap().has("-DGREET_SHOUT=OFF"));
}

#[test]
fn options_cannot_change_what_fracht_sets() {
    let p = app_using_greet();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    let build = || p.fracht("build").toolchain(&gcc).cmake(&cmake).assert();
    for (option, advice) in [
        ("CMAKE_INSTALL_PREFIX = \"/tmp/elsewhere\"", "fracht installs the build into"),
        ("CMAKE_BUILD_TYPE = \"Debug\"", "use [profile.dev] or [profile.release]"),
        ("CMAKE_TOOLCHAIN_FILE = \"x.cmake\"", "set CC and CXX"),
        ("\"CMAKE_INSTALL_PREFIX:PATH\" = \"/tmp/elsewhere\"", "is not a CMake variable name"),
        ("\"A=B\" = \"C\"", "is not a CMake variable name"),
    ] {
        let conditional = format!(
            "{GREET_MANIFEST}\n[target.'cfg(unix)'.build.cmake]\noptions = {{ {option} }}\n"
        );
        for manifest in [GREET_MANIFEST.replace("GREET_SHOUT = \"ON\"", option), conditional] {
            p.write("../greet/Fracht.toml", &manifest);
            build().failure().stderr_has(advice);
        }
    }
    p.write("../greet/Fracht.toml", GREET_MANIFEST);
    build().success();
    let configure = &cmake.configurations()[0];
    assert_eq!(configure.args[1], "-DGREET_SHOUT=ON", "{:?}", configure.args);
    assert!(configure.args[2].starts_with("-DCMAKE_TOOLCHAIN_FILE="));
    assert_eq!(configure.args.last().unwrap(), "-DCMAKE_BUILD_TYPE=Release");
    let toolchain = p.read(format!("{BASE}/toolchain.cmake"));
    assert!(
        toolchain.contains("set(BUILD_SHARED_LIBS OFF CACHE BOOL \"\" FORCE)\n"),
        "{toolchain}"
    );
}

#[test]
fn build_steps_get_none_of_the_settings_of_the_environment() {
    let p = app_using_greet();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    let settings = [
        ("LDFLAGS", "-L/elsewhere"),
        ("CXXFLAGS", "-O3"),
        ("CPATH", "/elsewhere/include"),
        ("CMAKE_GENERATOR", "Ninja"),
        ("CMAKE_PREFIX_PATH", "/elsewhere"),
        ("MAKEFLAGS", "-n"),
        ("DESTDIR", "/elsewhere"),
    ];
    let build = |value: &str| {
        let mut command = p.fracht("build").toolchain(&gcc).cmake(&cmake);
        for (name, _) in settings {
            command = command.env(name, value);
        }
        command.env("TMPDIR", "/tmp").assert().success()
    };
    build("-x");
    let calls = cmake.configurations().into_iter().chain(cmake.builds());
    for call in calls.chain(gcc.invocations().into_iter().filter(|call| !call.has("--version"))) {
        for (name, _) in settings {
            assert!(!call.env.contains(name), "{name} reached {} {:?}", call.program, call.args);
        }
        assert!(call.env.contains("PATH") && call.env.contains("TMPDIR"), "{:?}", call.env);
    }

    cmake.clear_invocations();
    build("-y").stderr_lacks("greet").stderr_lacks("Compiling");
    assert!(cmake.configurations().is_empty());
}

#[test]
fn cmake_package_finds_what_it_depends_on() {
    let p = app_using_greet();
    add_dependencies(
        &p,
        "../greet/Fracht.toml",
        "base = { path = \"../base\" }\nfmtlib = { path = \"../fmtlib\" }\n",
    );
    p.write(
        "../greet/CMakeLists.txt",
        &format!("{GREET_LISTS}# requires: base\n# requires: fmtlib\n"),
    );
    p.write(
        "../base/Fracht.toml",
        "[package]\nname = \"base\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n",
    );
    p.write("../base/include/base/base.hpp", "#pragma once\n");
    p.write("../base/src/base.cpp", "#include \"base/base.hpp\"\n");
    p.write(
        "../fmtlib/Fracht.toml",
        "[package]\nname = \"fmtlib\"\nversion = \"10.0.0\"\ncxx-std = \"11\"\n\n\
         [build]\nsystem = \"cmake\"\n\n[exports]\nlibs = [\"fmtlib\"]\n",
    );
    p.write(
        "../fmtlib/CMakeLists.txt",
        "# installs: lib/libfmtlib.a\n# installs: lib/cmake/fmtlib/fmtlib-config.cmake\n",
    );

    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build -j1").toolchain(&gcc).cmake(&cmake).assert().success();

    let configured: Vec<String> =
        cmake.configurations().iter().map(|call| call.args[0].clone()).collect();
    assert!(configured[0].ends_with("/fmtlib") && configured[1].ends_with("/greet"));
    let described = p.read(format!("{BASE}/deps/lib/cmake/base/base-config.cmake"));
    assert!(described.contains("add_library(base::base STATIC IMPORTED)"), "{described}");
    assert!(described.contains("build/dev/lib/libbase.a\""), "{described}");
    let toolchain = p.read(format!("{BASE}/toolchain.cmake"));
    let prefixes =
        toolchain.lines().find(|line| line.starts_with("set(CMAKE_PREFIX_PATH")).unwrap();
    assert!(prefixes.contains(&format!("{BASE}/deps;")), "{prefixes}");
    assert!(prefixes.ends_with("build/dev/cmake/fmtlib/prefix\")"), "{prefixes}");

    let link = gcc.link_of("bin/app");
    let position = |name: &str| link.args.iter().position(|arg| arg.ends_with(name)).unwrap();
    assert!(position("libapp.a") < position("libgreet.a"));
    assert!(position("libgreet.a") < position("libfmtlib.a"));
    assert!(position("libgreet.a") < position("libbase.a"));

    cmake.clear_invocations();
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success();
    assert!(cmake.configurations().is_empty() && cmake.builds().is_empty());

    p.write("../greet/Fracht.toml", GREET_MANIFEST);
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .failure()
        .stderr_has("  Could not find a package configuration file provided by \"base\"")
        .stderr_has("error: Configuring greet failed (exit status: 1)");
}

#[test]
fn a_cmake_package_is_offered_only_the_dependencies_that_are_switched_on() {
    let p = app_using_greet();
    add_dependencies(
        &p,
        "../greet/Fracht.toml",
        "base = { path = \"../base\", optional = true }\n",
    );
    let manifest = p.read("../greet/Fracht.toml") + "\n[features]\nfancy = [\"dep:base\"]\n";
    p.write("../greet/Fracht.toml", &manifest);
    p.write(
        "../base/Fracht.toml",
        "[package]\nname = \"base\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n",
    );
    p.write("../base/include/base/base.hpp", "#pragma once\n");
    p.write("../base/src/base.cpp", "#include \"base/base.hpp\"\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    let described = p.root().join(format!("{BASE}/deps/lib/cmake/base/base-config.cmake"));

    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success().stderr_lacks("base");
    assert!(!described.exists());
    p.write("../greet/CMakeLists.txt", &format!("{GREET_LISTS}# requires: base\n"));
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .failure()
        .stderr_has("  Could not find a package configuration file provided by \"base\"");

    let app = p.read("Fracht.toml").replace(
        "greet = { path = \"../greet\" }",
        "greet = { path = \"../greet\", features = [\"fancy\"] }",
    );
    p.write("Fracht.toml", &app);
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success();
    assert!(described.is_file());
}

#[test]
fn exports_of_a_cmake_package_reach_its_users_and_its_dependencies_reach_it() {
    let p = app_using_greet();
    add_dependencies(&p, "../greet/Fracht.toml", "base = { path = \"../base\" }\n");
    let greet = p.read("../greet/Fracht.toml").replace(
        "[exports]\n",
        "[exports]\nflags = [\"-fgreet\"]\nlink-flags = [\"-framework\", \"Cocoa\"]\n",
    );
    p.write("../greet/Fracht.toml", &greet);
    p.write(
        "../base/Fracht.toml",
        "[package]\nname = \"base\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
         [exports]\nflags = [\"-include\", \"base/config.h\"]\nlink-flags = [\"-Wl,-base\"]\n",
    );
    p.write("../base/include/base/base.hpp", "#pragma once\n");
    p.write("../base/src/base.cpp", "#include \"base/base.hpp\"\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success();

    let compile = gcc.compilation_of("src/app.cpp").args.join(" ");
    assert!(compile.contains(" -include base/config.h -fgreet -MD "), "{compile}");
    let link = gcc.link_of("bin/app").args.join(" ");
    let libraries = format!(
        "{BASE}/prefix/lib/libgreet.a {}",
        p.root().join("build/dev/lib/libbase.a").display()
    );
    assert!(link.contains(&format!("{libraries} -framework Cocoa -Wl,-base -o ")), "{link}");

    let toolchain = p.read(format!("{BASE}/toolchain.cmake"));
    for line in [
        "set(CMAKE_CXX_FLAGS \"-std=c++17 -include base/config.h -fgreet\" CACHE STRING \"\" FORCE)",
        "set(CMAKE_C_FLAGS \"-include base/config.h -fgreet\" CACHE STRING \"\" FORCE)",
        "set(CMAKE_CXX_STANDARD_LIBRARIES \"-framework Cocoa -Wl,-base\" CACHE STRING \"\" FORCE)",
    ] {
        assert!(toolchain.contains(line), "`{line}` is missing in\n{toolchain}");
    }
    let described = p.read(format!("{BASE}/deps/lib/cmake/base/base-config.cmake"));
    assert!(!described.contains("config.h") && !described.contains("-Wl,-base"), "{described}");
}

#[test]
fn problems_with_cmake_are_explained() {
    let p = app_using_greet();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .env("PATH", p.home())
        .assert()
        .failure()
        .stderr_has("error: package `greet` is built with CMake, but cmake not found")
        .stderr_has("  looked for `cmake` in PATH; set CMAKE to point to it");

    let old = p.install_cmake(fakecc::cmake("3.10.2"));
    let with_minimum =
        GREET_MANIFEST.replace("[build.cmake]\n", "[build.cmake]\nminimum = \"3.20\"\n");
    p.write("../greet/Fracht.toml", &with_minimum);
    p.fracht("build").toolchain(&gcc).cmake(&old).assert().failure().stderr_has(
        "error: package `greet` is built with CMake and needs version 3.20 or newer, but [..]/cmake is 3.10.2",
    );
    p.write("../greet/Fracht.toml", &with_minimum.replace("3.20", "3.x"));
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&old)
        .assert()
        .failure()
        .stderr_has("`3.x` is not a CMake version[..]such as \"3.10\"");
    p.write("../greet/Fracht.toml", &with_minimum);

    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    let pinned = format!("{}\n[tools]\ncmake = \">=3.30\"\n", p.read("Fracht.toml"));
    p.write("Fracht.toml", &pinned);
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().failure().stderr_has(
        "error: package `greet` is built with CMake, but cmake 3.28.1 does not satisfy the requirement `>=3.30` in Fracht.toml",
    );
    p.write("Fracht.toml", &pinned.replace("3.30", "3.28"));

    p.write("../greet/CMakeLists.txt", "# installs: include/greet/greet.h\n");
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .failure()
        .stderr_has("error: Building greet failed (it did not produce [..]/prefix/lib/libgreet.a)");

    fs::remove_file(p.root().with_file_name("greet").join("CMakeLists.txt")).unwrap();
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .failure()
        .stderr_has("error: package `greet` is built with CMake, but it has no CMakeLists.txt");
}

/// `fmtlib`, a package that CMake builds, in the project's registry.
fn publish_fmtlib(p: &Project) {
    registry()
        .package("fmtlib", "10.0.0")
        .file(
            "CMakeLists.txt",
            "# installs: lib/libfmtlib.a\n# installs: include/fmtlib/fmtlib.hpp\n",
        )
        .manifest_tables("\n[build]\nsystem = \"cmake\"\n\n[exports]\nlibs = [\"fmtlib\"]\n")
        .publish(p);
}

#[test]
fn cmake_package_from_a_registry_is_built_in_a_directory_of_its_own() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dependencies]\nfmtlib = \"10\"\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    publish_fmtlib(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    let build = |args: &str| p.fracht(args).toolchain(&gcc).cmake(&cmake).assert().success();
    build("build").stderr_has("Configuring fmtlib");

    let cwd = cmake.configurations()[0].cwd.to_string_lossy().into_owned();
    assert!(cwd.contains("/project/build/dev/deps/fmtlib-10.0.0-"), "{cwd}");
    assert!(cwd.ends_with("/cmake/fmtlib/build"), "{cwd}");
    build("build").stderr_lacks("fmtlib");

    build("build --release").stderr_has("Configuring fmtlib");
    let cwd = cmake.configurations().last().unwrap().cwd.to_string_lossy().into_owned();
    assert!(cwd.contains("/project/build/release/deps/fmtlib-10.0.0-"), "{cwd}");

    p.fracht("vendor").assert().success().stderr_has("Vendored fmtlib 10.0.0");
    p.wipe_home();
    build("build --offline --locked").stderr_has("Configuring fmtlib");
    let cwd = cmake.configurations().last().unwrap().cwd.clone();
    assert!(cwd.ends_with("build/dev/cmake/fmtlib/build"), "{}", cwd.display());
}

#[test]
fn all_build_output_is_in_the_project_and_none_in_the_home_directory() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dependencies]\nfmtlib = \"10\"\n\n[dev-dependencies]\ngoogletest = \"1\"\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    publish_fmtlib(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    let test =
        |gcc: &fakecc::Toolchain| p.fracht("test").toolchain(gcc).cmake(&cmake).assert().success();

    p.fracht("fetch").assert().success();
    let fetched = p.home_files();
    let kinds: BTreeSet<&str> = fetched.keys().filter_map(|file| file.split('/').next()).collect();
    assert_eq!(kinds.into_iter().collect::<Vec<_>>(), ["config.toml", "registry", "src"]);

    test(&gcc).stderr_has("Configuring fmtlib").stderr_has("Compiling googletest [..]");
    assert_eq!(p.home_files(), fetched, "a build changes nothing in the home directory");

    let fmtlib = cmake.configurations()[0].cwd.to_string_lossy().into_owned();
    assert!(fmtlib.contains("/project/build/dev/deps/fmtlib-10.0.0-"), "{fmtlib}");
    let prefix = fmtlib.replace("/cmake/fmtlib/build", "/cmake/fmtlib/prefix");
    assert!(Path::new(&prefix).join("lib/libfmtlib.a").is_file());
    let include = format!("{prefix}/include");
    let compile = gcc.compilation_of("src/app.cpp");
    assert!(compile.args.contains(&include), "{:?}", compile.args);
    assert!(p.read("build/compile_commands.json").contains(&include));
    let gtest = gcc.compilation_of("gtest-all.cc").value_of("-o").unwrap().to_owned();
    assert!(gtest.contains("/project/build/dev/deps/googletest-1.18.0-"), "{gtest}");

    cmake.clear_invocations();
    gcc.clear_invocations();
    test(&gcc).stderr_lacks("fmtlib").stderr_lacks("Compiling");
    assert!(cmake.configurations().is_empty() && gcc.compilations().is_empty());

    p.fracht("clean").assert().success();
    assert!(!p.root().join("build").exists());
    test(&gcc)
        .stderr_has("Configuring fmtlib")
        .stderr_has("Building fmtlib")
        .stderr_has("Compiling googletest [..]");
    assert_eq!(cmake.configurations()[0].cwd.to_string_lossy(), fmtlib);

    let newer = p.install(fakecc::gcc("14.1.0"));
    test(&newer).stderr_has("Configuring fmtlib").stderr_has("Compiling googletest [..]");
    let rebuilt = cmake.configurations()[1].cwd.to_string_lossy().into_owned();
    assert!(rebuilt.contains("/project/build/dev/deps/fmtlib-10.0.0-"), "{rebuilt}");
    assert_ne!(rebuilt, fmtlib, "another compiler builds into another directory");
    assert_eq!(p.home_files(), fetched);
}

#[test]
fn recipe_builds_code_that_it_fetches() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dependencies]\ntiny = \"1\"\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    let file = |path: &str, contents: &str| Entry {
        path: format!("tiny-1.0/{path}"),
        contents: contents.as_bytes().to_vec(),
        executable: false,
    };
    let tarball = archive::pack(&[
        file("tiny.h", "int tiny(void);\n"),
        file("src/tiny.c", "#include \"tiny.h\"\nint tiny(void) { return 1; }\n"),
        file("src/extra.c", "#include \"tiny.h\"\n"),
        file("examples/demo.c", "#error not part of the library\n"),
    ])
    .unwrap();
    let tarball_path = p.root().with_file_name("tiny-1.0.tar.gz");
    fs::write(&tarball_path, &tarball).unwrap();
    let recipe = |sha256: &str| {
        format!(
            "\n[source]\nurl = \"file://{}\"\nsha256 = \"{sha256}\"\n\n\
             [build]\nsources = [\"src/*.c\"]\ninclude-dirs = [\".\"]\n",
            tarball_path.display()
        )
    };
    let sha256 = Sha256::of(&tarball);
    registry()
        .package("tiny", "1.0.0")
        .c_std("99")
        .manifest_tables(&recipe(sha256.as_str()))
        .publish(&p);

    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling tiny src/extra.c")
        .stderr_has("Compiling tiny src/tiny.c")
        .stderr_lacks("demo.c");
    let upstream = format!(".fracht/src/upstream/{sha256}");
    let compile = gcc.compilation_of("src/tiny.c");
    assert_eq!(compile.program, "gcc", "C sources go to the C compiler");
    assert!(compile.value_of("-I").unwrap().ends_with(&upstream), "{:?}", compile.args);
    let user = gcc.compilation_of("src/app.cpp");
    assert!(user.value_of("-isystem").unwrap().ends_with(&upstream), "{:?}", user.args);

    p.fracht("vendor").assert().success();
    assert!(p.root().join("vendor/tiny-1.0.0/upstream/src/tiny.c").is_file());
    fs::remove_file(&tarball_path).unwrap();
    p.wipe_home();
    gcc.clear_invocations();
    p.fracht("build --offline --locked").toolchain(&gcc).assert().success();
    let vendored = gcc.compilation_of("src/tiny.c");
    assert!(vendored.value_of("-c").unwrap().contains("/vendor/tiny-1.0.0/upstream/"));

    let other = package("app").file("Fracht.toml", manifest).build();
    registry().package("tiny", "1.0.0").manifest_tables(&recipe(&"0".repeat(64))).publish(&other);
    other
        .fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: the source of `tiny`: file://[..]tiny-1.0.tar.gz does not exist");
    fs::write(&tarball_path, &tarball).unwrap();
    other.fracht("build").toolchain(&gcc).assert().failure().stderr_has(
        "error: the source of `tiny`: file://[..] has the checksum [..], but the manifest expects 0000[..]",
    );
}

#[test]
fn cmake_project_in_a_subdirectory_is_configured_from_there() {
    let p = app_using_greet();
    let manifest =
        GREET_MANIFEST.replace("[build.cmake]\n", "[build.cmake]\nsource-dir = \"build/cmake\"\n");
    p.write("../greet/Fracht.toml", &manifest);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .failure()
        .stderr_has("error: package `greet` is built with CMake, but it has no CMakeLists.txt")
        .stderr_has(
            "  looked in [..]/greet/build/cmake; `source-dir` under [build.cmake] is `build/cmake`",
        );
    assert!(cmake.configurations().is_empty());

    p.write("../greet/build/cmake/CMakeLists.txt", GREET_LISTS);
    p.write("../greet/build/cmake/greet.cmake", "\n");
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .success()
        .stderr_has("Configuring greet");
    let configure = &cmake.configurations()[0];
    assert!(configure.args[0].ends_with("/greet/build/cmake"), "{:?}", configure.args);
    p.write("../greet/build/cmake/greet.cmake", "# changed\n");
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .success()
        .stderr_has("Building greet")
        .stderr_lacks("Configuring greet");

    p.write("../greet/Fracht.toml", &manifest.replace("build/cmake", "../greet"));
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .failure()
        .stderr_has("`../greet` leaves the package through `..`");
}

#[test]
fn recipe_excludes_some_of_the_sources_it_names() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dependencies]\ntiny = { path = \"../tiny\" }\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    let recipe = format!(
        "[package]\nname = \"tiny\"\nversion = \"1.0.0\"\nc-std = \"99\"\n\n\
         [source]\nurl = \"https://example.com/tiny-1.0.tar.gz\"\nsha256 = \"{}\"\n\n\
         [build]\nsources = [\"src/**/*.c\"]\nexclude = [\"src/win32/*.c\"]\ninclude-dirs = [\".\"]\n",
        "0".repeat(64)
    );
    p.write("../tiny/Fracht.toml", &recipe);
    p.write("../tiny/upstream/tiny.h", "int tiny(void);\n");
    p.write("../tiny/upstream/src/tiny.c", "#include \"tiny.h\"\n");
    p.write("../tiny/upstream/src/unix/io.c", "#include \"tiny.h\"\n");
    p.write("../tiny/upstream/src/win32/io.c", "#error not on this platform\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling tiny src/tiny.c")
        .stderr_has("Compiling tiny src/unix/io.c")
        .stderr_lacks("win32");

    p.write("../tiny/Fracht.toml", &recipe.replace("src/win32/*.c", "src/win32/*.cpp"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has(
            "error: `exclude` under [build] of package `tiny` has the pattern `src/win32/*.cpp`, \
         which matches none of its sources",
        )
        .stderr_has("  patterns are relative to [..]/tiny/upstream, [..]");
}

#[test]
fn change_in_a_cmake_dependency_recompiles_only_what_reads_its_headers() {
    let p = app_using_greet();
    p.write("src/main.cpp", "#include <greet/greet.h>\nint main() {}\n");
    p.write("../greet/README.md", "greet\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    let build = || p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success();
    build();

    p.write("../greet/README.md", "more\n");
    build()
        .stderr_has("Building greet")
        .stderr_lacks("Compiling")
        .stderr_lacks("Archiving")
        .stderr_has("Linking app");
    build().stderr_lacks("Building greet").stderr_lacks("Linking");

    p.write("../greet/src/greet.cpp", "#include \"greet/greet.h\"\n// changed\n");
    build().stderr_has("Building greet").stderr_lacks("Compiling").stderr_has("Linking app");

    p.write("../greet/include/greet/greet.h", "#pragma once\nint greet();\n");
    build()
        .stderr_has("Building greet")
        .stderr_has("Compiling app src/main.cpp")
        .stderr_lacks("Compiling app src/app.cpp")
        .stderr_has("Linking app");

    p.write("../greet/NOTES.md", "added after the last build\n");
    build().stderr_has("Building greet").stderr_lacks("Compiling");
    std::fs::remove_file(p.root().join("../greet/NOTES.md")).unwrap();
    build().stderr_has("Building greet").stderr_lacks("Compiling");
}

#[test]
fn installed_library_that_libs_does_not_name_is_reported() {
    let p = app_using_greet();
    p.write("../greet/Fracht.toml", &GREET_MANIFEST.replace("libs = [\"greet\"]\n", ""));
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success().stderr_has(
        "warning: package `greet` installed libgreet.a, which `libs` under [exports] does not \
         name, so nothing links it",
    );
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success().stderr_lacks("warning");

    p.write("../greet/CMakeLists.txt", "project(greet CXX)\n# installs: include/greet/greet.h\n");
    p.fracht("clean").assert().success();
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success().stderr_lacks("warning");
}

#[test]
fn several_unnamed_libraries_are_listed_with_a_note_that_they_are_sorted() {
    let p = app_using_greet();
    p.write("../greet/Fracht.toml", &GREET_MANIFEST.replace("libs = [\"greet\"]\n", ""));
    p.write("../greet/CMakeLists.txt", &format!("{GREET_LISTS}# installs: lib/libgreet_base.a\n"));
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .success()
        .stderr_has("installed libgreet.a, libgreet_base.a, which `libs`")
        .stderr_has("libs = [\"greet\", \"greet_base\"], in link order")
        .stderr_has("the new names are sorted, which is not link order");
}

#[test]
fn advice_on_unnamed_libraries_leaves_out_a_name_that_matches_no_file() {
    let p = app_using_greet();
    p.write(
        "../greet/Fracht.toml",
        &GREET_MANIFEST.replace("libs = [\"greet\"]", "libs = [\"gree\"]"),
    );
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .failure()
        .stderr_has("installed libgreet.a, which `libs`")
        .stderr_has("libs = [\"greet\"], in link order");
}

#[cfg(unix)]
#[test]
fn symbolic_link_to_a_named_library_is_not_reported() {
    let p = app_using_greet();
    let lists = format!("{GREET_LISTS}# links: lib/libgreet-alias.a -> libgreet.a\n");
    p.write("../greet/CMakeLists.txt", &lists);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success().stderr_lacks("warning");

    p.write("../greet/Fracht.toml", &GREET_MANIFEST.replace("libs = [\"greet\"]\n", ""));
    p.fracht("clean").assert().success();
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .success()
        .stderr_has("installed libgreet.a, which")
        .stderr_has("libs = [\"greet\"], in link order")
        .stderr_lacks("libgreet-alias.a");
}

#[test]
fn source_in_another_format_is_named_not_called_damaged() {
    let p = package("app").build();
    let bzip2 = b"7z\xbc\xaf\x27\x1c not really compressed".to_vec();
    let path = p.root().with_file_name("tiny-1.0.7z");
    fs::write(&path, &bzip2).unwrap();
    let (url, sha256) = (format!("file://{}", path.display()), Sha256::of(&bzip2));
    let recipe = format!(
        "\n[source]\nurl = \"{url}\"\nsha256 = \"{sha256}\"\n\n[build]\nsources = [\"*.c\"]\n"
    );
    registry().package("tiny", "1.0.0").manifest_tables(&recipe).publish(&p);
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n";
    let expected = "is a 7-Zip archive (.7z), which fracht does not unpack";
    let gcc = p.install(fakecc::gcc("13.2.0"));

    p.write("Fracht.toml", &format!("{manifest}[dependencies]\ntiny = \"1\"\n"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has(&format!("error: the source of `tiny`: {url} {expected}"))
        .stderr_has("  the file is not damaged, but fracht unpacks .tar, .tar.gz, .tar.xz, .tar.bz2, .tar.zst and .zip files[..]")
        .stderr_lacks("damaged:");

    let dependency =
        format!("[dependencies]\ntiny = {{ url = \"{url}\", sha256 = \"{sha256}\" }}\n");
    p.write("Fracht.toml", &format!("{manifest}{dependency}"));
    p.fracht("build").toolchain(&gcc).assert().failure().stderr_has(&format!("{url} {expected}"));
}

#[test]
fn pinned_sources_may_unpack_to_4_gib() {
    let p = package("app").build();
    let claiming = |size: u64| {
        let mut header = tar::Header::new_gnu();
        header.set_path("tiny-1.0/big.bin").unwrap();
        header.set_size(size);
        header.set_mode(0o644);
        header.set_cksum();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, header.as_bytes()).unwrap();
        gz.finish().unwrap()
    };
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n";
    let gcc = p.install(fakecc::gcc("13.2.0"));
    // The 32-bit binary holds at most 1 GiB in memory.
    let limit = if cfg!(target_pointer_width = "64") { "4 GiB" } else { "1 GiB" };
    let too_large = format!(
        "the archive unpacks to more than {limit}, the limit for an archive pinned by `sha256`"
    );
    for (version, size, expected) in
        [("1.0.0", 600 << 20, "the archive is damaged"), ("2.0.0", 5 << 30, too_large.as_str())]
    {
        let tarball = claiming(size);
        let path = p.root().with_file_name(format!("tiny-{version}.tar.gz"));
        fs::write(&path, &tarball).unwrap();
        let (url, sha256) = (format!("file://{}", path.display()), Sha256::of(&tarball));
        let recipe = format!("\n[source]\nurl = \"{url}\"\nsha256 = \"{sha256}\"\n");
        registry().package("tiny", version).manifest_tables(&recipe).publish(&p);

        p.write("Fracht.toml", &format!("{manifest}[dependencies]\ntiny = \"={version}\"\n"));
        p.fracht("build")
            .toolchain(&gcc)
            .assert()
            .failure()
            .stderr_has(&format!("error: the source of `tiny`: {url}: {expected}"));

        let dependency =
            format!("[dependencies]\ntiny = {{ url = \"{url}\", sha256 = \"{sha256}\" }}\n");
        p.write("Fracht.toml", &format!("{manifest}{dependency}"));
        p.fracht("build")
            .toolchain(&gcc)
            .assert()
            .failure()
            .stderr_has(&format!("{url}: {expected}"));
    }
}

#[test]
fn recipe_built_as_the_root_is_compiled_with_w() {
    let recipe = format!(
        "[package]\nname = \"tiny\"\nversion = \"1.0.0\"\nc-std = \"99\"\n\n\
         [source]\nurl = \"https://example.com/tiny-1.0.tar.gz\"\nsha256 = \"{}\"\n\n\
         [build]\nsources = [\"*.c\"]\ninclude-dirs = [\".\"]\n",
        "0".repeat(64)
    );
    let p = project()
        .file("Fracht.toml", &recipe)
        .file("upstream/tiny.h", "int tiny(void);\n")
        .file("upstream/tiny.c", "#include \"tiny.h\"\n")
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("Compiling tiny tiny.c");
    let compile = gcc.compilation_of("tiny.c");
    assert!(compile.has("-w") && !compile.has("-Wall"), "{:?}", compile.args);

    let own = "[package]\nname = \"tiny\"\nversion = \"1.0.0\"\nc-std = \"99\"\n\n\
               [build]\nsources = [\"upstream/*.c\"]\ninclude-dirs = [\"upstream\"]\n";
    p.write("Fracht.toml", own);
    gcc.clear_invocations();
    p.fracht("build").toolchain(&gcc).assert().success();
    let compile = gcc.compilation_of("upstream/tiny.c");
    assert!(
        compile.has("-Wall") && !compile.has("-w"),
        "own code named by `sources`: {:?}",
        compile.args
    );
}
