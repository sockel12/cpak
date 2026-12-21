//! `tests/` on the include path of the tests, `[build.test]`, the
//! placeholders `${name}`, `${version}` and `${package-dir}`, and the
//! defines, flags and link flags of a profile.

use fracht_testkit::fakecc::{self, Invocation};
use fracht_testkit::{Project, package};

fn joined(call: &Invocation) -> String {
    call.args.join(" ")
}

/// The arguments of `file` in `build/compile_commands.json`, if it is there.
fn database_arguments(p: &Project, file: &str) -> Option<Vec<String>> {
    let database: serde_json::Value =
        serde_json::from_str(&p.read("build/compile_commands.json")).ok()?;
    let entry = database
        .as_array()?
        .iter()
        .find(|entry| entry["file"].as_str().is_some_and(|path| path.ends_with(file)))?;
    let arguments = entry["arguments"].as_array()?.iter();
    arguments.map(|arg| arg.as_str().map(str::to_owned)).collect()
}

const APP: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
[dependencies]\nlow = { path = \"../low\" }\n\n\
[dev-dependencies]\ngoogletest = \"1\"\n\n\
[build]\ndefines = [\"APP\"]\nflags = [\"-fapp\"]\n\n\
[build.test]\ndefines = [\"APP_TEST_DATA=\\\"${package-dir}/tests/data\\\"\"]\nflags = [\"-Wno-unused-parameter\"]\n\n\
[target.'cfg(unix)'.build.test]\ndefines = [\"UNIX_TEST\"]\n\n\
[[test]]\nname = \"long\"\nsources = [\"tests/long/**\"]\n";

/// `app` with a default and a second test program, depending on `low` beside it.
fn app_with_tests() -> Project {
    let p = package("app")
        .file("Fracht.toml", APP)
        .file("tests/support/temp_dir.hpp", "#pragma once\n")
        .file("tests/long/long_test.cpp", "#include \"support/temp_dir.hpp\"\n")
        .build();
    p.write(
        "../low/Fracht.toml",
        "[package]\nname = \"low\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
         [build.test]\ndefines = [\"LOW_TEST\"]\n",
    );
    p.write("../low/include/low/low.hpp", "#pragma once\n");
    p.write("../low/src/low.cpp", "#include \"low/low.hpp\"\n");
    p.write("../low/tests/low_test.cpp", "\n");
    p
}

#[test]
fn test_sources_see_tests_and_their_own_settings_and_nothing_else_does() {
    let p = app_with_tests();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test").toolchain(&gcc).assert().success();

    let root = p.root().display().to_string();
    let data = format!("-DAPP_TEST_DATA=\"{root}/tests/data\"");
    for test in ["tests/app_test.cpp", "tests/long/long_test.cpp"] {
        let call = gcc.compilation_of(test);
        let args = joined(&call);
        let dirs =
            format!("-iquote {root}/include -iquote {root}/src -iquote {root}/tests -isystem");
        assert!(args.contains(&dirs), "{args}");
        let defines = format!(" -DAPP {data} -DUNIX_TEST -isystem");
        assert!(!args.contains(&defines), "defines follow the include directories: {args}");
        let defines = format!(" -DAPP {data} -DUNIX_TEST ");
        assert!(args.contains(&defines), "{args}");
        assert!(args.contains(" -fapp -Wno-unused-parameter -MD "), "{args}");
        assert!(call.has(&data), "one argument, quotes and all: {:?}", call.args);
    }
    for source in ["src/app.cpp", "src/main.cpp", "low/src/low.cpp", "gtest-all.cc"] {
        let args = joined(&gcc.compilation_of(source));
        assert!(!args.contains("/tests") && !args.contains("TEST"), "{source}: {args}");
        assert!(!args.contains("-Wno-unused-parameter"), "{source}: {args}");
    }
    assert!(!gcc.compiled_sources().contains(&"low_test.cpp".to_owned()));

    let arguments = database_arguments(&p, "tests/long/long_test.cpp").unwrap();
    assert!(arguments.contains(&data), "{arguments:?}");
    assert!(arguments.contains(&format!("{root}/tests")), "{arguments:?}");
    let arguments = database_arguments(&p, "src/app.cpp").unwrap();
    assert!(!arguments.contains(&data), "{arguments:?}");
}

#[test]
fn changed_test_settings_rebuild_the_test_objects_only() {
    let p = app_with_tests();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test").toolchain(&gcc).assert().success();
    p.fracht("test").toolchain(&gcc).assert().success().stderr_lacks("Compiling");

    p.write("Fracht.toml", &APP.replace("\"UNIX_TEST\"", "\"UNIX_TEST\", \"MORE\""));
    p.fracht("test")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling app tests/app_test.cpp")
        .stderr_has("Compiling app tests/long/long_test.cpp")
        .stderr_lacks("Compiling app src/")
        .stderr_lacks("Compiling low")
        .stderr_lacks("Compiling googletest");
    p.fracht("build").toolchain(&gcc).assert().success().stderr_lacks("Compiling");

    p.write("tests/support/temp_dir.hpp", "#pragma once\n// changed\n");
    p.fracht("test")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling app tests/long/long_test.cpp")
        .stderr_lacks("Compiling app tests/app_test.cpp");
}

#[test]
fn test_settings_need_the_fixed_layout() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [build]\nsystem = \"cmake\"\n\n[build.test]\nflags = [\"-x\"]\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    p.fracht("build").assert().failure().stderr_has(
        "error: [..]Fracht.toml: [build.test] needs the fixed layout, but this package is built with CMake",
    );
}

/// `app` depending on a library in a directory whose name has a space,
/// which uses every placeholder in every list that takes them.
fn app_using_spaced_lib() -> Project {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.3.0\"\ncxx-std = \"17\"\n\n\
                    [dependencies]\nlib = { path = \"../my lib\" }\n\n\
                    [build]\ndefines = [\"APP_VERSION=\\\"${version}\\\"\", \"APP_NAME=${name}\"]\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    p.write(
        "../my lib/Fracht.toml",
        "[package]\nname = \"lib\"\nversion = \"2.3.4\"\ncxx-std = \"11\"\n\n\
         [build]\nflags = [\"-iquote\", \"${package-dir}/generated\"]\n\n\
         [exports]\ndefines = [\"LIB_VERSION=\\\"${version}\\\"\", \"LIB_COST=$$5\"]\n\
         flags = [\"-include\", \"${package-dir}/include/lib/config.hpp\"]\n\
         link-flags = [\"-L${package-dir}/prebuilt\", \"-Wl,-rpath,$ORIGIN\"]\n",
    );
    p.write("../my lib/include/lib/lib.hpp", "#pragma once\n");
    p.write("../my lib/include/lib/config.hpp", "#pragma once\n");
    p.write("../my lib/src/lib.cpp", "#include \"lib/lib.hpp\"\n");
    p
}

#[test]
fn placeholders_take_the_facts_of_the_package_that_declares_them() {
    let p = app_using_spaced_lib();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();

    // A path dependency lies where its path leads, not in the directory fracht runs in.
    let lib_dir = p.root().join("../my lib").canonicalize().unwrap().display().to_string();
    let lib = gcc.compilation_of("src/lib.cpp");
    assert_eq!(lib.cwd, p.root().join("../my lib").canonicalize().unwrap());
    assert!(joined(&lib).contains(&format!(" -iquote {lib_dir}/generated -MD ")), "{lib:?}");
    assert!(lib.has(&format!("{lib_dir}/generated")), "one argument with its space: {lib:?}");

    for source in ["src/app.cpp", "src/main.cpp"] {
        let app = gcc.compilation_of(source);
        for define in [
            "-DAPP_VERSION=\"0.3.0\"",
            "-DAPP_NAME=app",
            "-DLIB_VERSION=\"2.3.4\"",
            "-DLIB_COST=$5",
        ] {
            assert!(app.has(define), "{define} is missing in {:?}", app.args);
        }
        assert!(app.has(&format!("{lib_dir}/include/lib/config.hpp")), "{:?}", app.args);
    }
    let link = gcc.link_of("bin/app");
    assert!(link.has(&format!("-L{lib_dir}/prebuilt")), "{:?}", link.args);
    assert!(link.has("-Wl,-rpath,$ORIGIN"), "{:?}", link.args);

    let arguments = database_arguments(&p, "src/app.cpp").unwrap();
    assert!(arguments.contains(&"-DAPP_VERSION=\"0.3.0\"".to_owned()), "{arguments:?}");
    assert!(arguments.contains(&format!("{lib_dir}/include/lib/config.hpp")), "{arguments:?}");
}

#[test]
fn a_new_version_rebuilds_only_what_uses_it() {
    let p = app_using_spaced_lib();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();

    p.write("Fracht.toml", &p.read("Fracht.toml").replace("0.3.0", "0.4.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling app src/app.cpp")
        .stderr_lacks("Compiling lib");
    assert!(gcc.compilation_of("src/app.cpp").has("-DAPP_VERSION=\"0.3.0\""));

    let manifest = p.read("Fracht.toml").replace("\\\"${version}\\\"", "1");
    p.write("Fracht.toml", &manifest);
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("Compiling app");
    p.write("Fracht.toml", &manifest.replace("0.4.0", "0.5.0"));
    p.fracht("build").toolchain(&gcc).assert().success().stderr_lacks("Compiling");
}

#[test]
fn unknown_placeholder_is_an_error_where_it_is_written_even_on_another_system() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [target.'cfg(windows)'.exports]\ndefines = [\"APP_DIR=${package_dir}\"]\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    for command in ["build", "package --list", "tree"] {
        p.fracht(command)
            .toolchain(&gcc)
            .assert()
            .failure()
            .stderr_has("error: [..]Fracht.toml: TOML parse error at line 7, column 11")
            .stderr_has(
                "unknown placeholder `${package_dir}` in \"APP_DIR=${package_dir}\"; \
                 the placeholders are `${name}`, `${version}` and `${package-dir}`; \
                 write `$$` for a `$` of its own",
            );
    }
}

#[test]
fn packaging_keeps_placeholders_as_written() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [exports]\ndefines = [\"APP_DIR=\\\"${package-dir}\\\"\"]\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    p.fracht("package --list").assert().success().stdout_has("Fracht.toml");
    p.fracht("package").assert().success().stderr_has("Packaged [..]");
}

const PROFILED: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
[dependencies]\nlow = { path = \"../low\" }\n\n\
[dev-dependencies]\ngoogletest = \"1\"\n\n\
[build]\ndefines = [\"APP\"]\nflags = [\"-fapp\"]\nlink-flags = [\"-rdynamic\"]\n\n\
[profile.dev]\ndefines = [\"_GLIBCXX_ASSERTIONS\"]\nflags = [\"-fsanitize=address\", \"${name}\"]\n\
link-flags = [\"-fsanitize=address\"]\n";

/// `app`, with sanitizers in its dev profile, depending on `low` beside it
/// and on the built-in googletest for its tests.
fn profiled() -> Project {
    let p = package("app").file("Fracht.toml", PROFILED).build();
    p.write(
        "../low/Fracht.toml",
        "[package]\nname = \"low\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
         [exports]\nflags = [\"-flow\"]\n\n\
         [profile.dev]\ndefines = [\"LOW_PROFILE\"]\n",
    );
    p.write("../low/include/low/low.hpp", "#pragma once\n");
    p.write("../low/src/low.cpp", "#include \"low/low.hpp\"\n");
    p
}

#[test]
fn profile_settings_of_the_root_reach_every_package_and_every_link() {
    let p = profiled();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test").toolchain(&gcc).assert().success();

    for source in
        ["src/app.cpp", "src/main.cpp", "tests/app_test.cpp", "src/low.cpp", "gtest-all.cc"]
    {
        let call = gcc.compilation_of(source);
        assert!(call.has("-D_GLIBCXX_ASSERTIONS"), "{source}: {:?}", call.args);
        assert!(call.has("-fsanitize=address"), "{source}: {:?}", call.args);
        assert!(call.has("${name}"), "profiles take no placeholders: {:?}", call.args);
        assert!(!call.has("-DLOW_PROFILE"), "only the root's profile counts: {:?}", call.args);
    }
    let app = joined(&gcc.compilation_of("src/app.cpp"));
    assert!(app.contains(" -D_GLIBCXX_ASSERTIONS -DAPP "), "{app}");
    assert!(app.contains(" -fsanitize=address ${name} -flow -fapp -MD "), "{app}");
    for program in ["bin/app", "bin/app-tests"] {
        let link = joined(&gcc.link_of(program));
        assert!(link.contains("/liblow.a -fsanitize=address -rdynamic "), "{link}");
    }

    gcc.clear_invocations();
    p.fracht("build --release").toolchain(&gcc).assert().success();
    let release = gcc.compilation_of("src/app.cpp");
    assert!(!release.has("-fsanitize=address") && !release.has("-D_GLIBCXX_ASSERTIONS"));
    assert!(!gcc.link_of("bin/app").has("-fsanitize=address"));
}

#[test]
fn changed_profile_settings_rebuild_everything_in_a_directory_of_its_own() {
    let p = profiled();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test").toolchain(&gcc).assert().success();
    let gtest_object = |gcc: &fakecc::Toolchain| {
        gcc.compilation_of("gtest-all.cc").value_of("-o").unwrap_or_default().to_owned()
    };
    let before = gtest_object(&gcc);
    assert!(before.contains("/project/build/dev/deps/googletest-1.18.0-"), "{before}");

    gcc.clear_invocations();
    p.write("Fracht.toml", &PROFILED.replace("_GLIBCXX_ASSERTIONS", "_GLIBCXX_DEBUG"));
    p.fracht("test")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling app src/app.cpp")
        .stderr_has("Compiling app tests/app_test.cpp")
        .stderr_has("Compiling low src/low.cpp")
        .stderr_has("Compiling googletest [..]");
    let after = gtest_object(&gcc);
    assert!(after.contains("/project/build/dev/deps/googletest-1.18.0-"), "{after}");
    assert_ne!(before, after, "another profile, another directory");

    p.write("Fracht.toml", PROFILED);
    p.fracht("test").toolchain(&gcc).assert().success().stderr_lacks("Compiling googletest");

    p.write("Fracht.toml", &PROFILED.replace("link-flags = [\"-fsanitize=address\"]", ""));
    p.fracht("test")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling googletest [..]")
        .stderr_has("Linking app-tests");
}

#[test]
fn profile_settings_reach_a_package_that_cmake_builds() {
    let manifest =
        PROFILED.replace("low = { path = \"../low\" }", "greet = { path = \"../greet\" }");
    let p = package("app").file("Fracht.toml", &manifest).build();
    p.write(
        "../greet/Fracht.toml",
        "[package]\nname = \"greet\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
         [build]\nsystem = \"cmake\"\n\n[exports]\nlibs = [\"greet\"]\n",
    );
    p.write("../greet/CMakeLists.txt", "# installs: lib/libgreet.a\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success();

    let toolchain = p.read("build/dev/cmake/greet/toolchain.cmake");
    for line in [
        "set(CMAKE_CXX_FLAGS_RELEASE \"-O0 -g -D_GLIBCXX_ASSERTIONS -fsanitize=address '\\$\\${name}'\" CACHE STRING \"\" FORCE)",
        "set(CMAKE_C_FLAGS_RELEASE \"-O0 -g -D_GLIBCXX_ASSERTIONS -fsanitize=address '\\$\\${name}'\" CACHE STRING \"\" FORCE)",
        "set(CMAKE_EXE_LINKER_FLAGS_RELEASE \"-fsanitize=address\" CACHE STRING \"\" FORCE)",
    ] {
        assert!(toolchain.contains(line), "`{line}` is missing in\n{toolchain}");
    }
}
