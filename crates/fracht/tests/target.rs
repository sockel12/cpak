//! `[target.'cfg(…)']` tables: one manifest, different command lines on
//! Linux, macOS and Windows, decided by the target of the compiler.

use fracht_testkit::fakecc::{self, Invocation};
use fracht_testkit::{Project, package, project, registry};

const MAC: &str = "arm64-apple-darwin25.1.0";
const MINGW: &str = "x86_64-w64-mingw32";

const APP: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
[dev-dependencies]\ngoogletest = \"1\"\n\n\
[build]\ndefines = [\"ALWAYS\"]\n\n\
[target.'cfg(os = \"macos\")'.exports]\nlink-flags = [\"-framework\", \"Cocoa\", \"-framework\", \"IOKit\"]\n\n\
[target.'cfg(os = \"linux\")'.exports]\nsystem-libs = [\"dl\", \"m\"]\n\n\
[target.'cfg(windows)'.build]\ndefines = [\"NOMINMAX\"]\nexclude = [\"src/os_posix.cpp\"]\n\n\
[target.'cfg(windows)'.exports]\nsystem-libs = [\"ws2_32\"]\n\n\
[target.'cfg(not(windows))'.build]\nexclude = [\"src/**/*_win32.cpp\"]\n\n\
[target.'cfg(all(unix, compiler = \"gcc\"))'.build]\nflags = [\"-Wno-maybe-uninitialized\"]\n";

fn app() -> Project {
    package("app")
        .file("Fracht.toml", APP)
        .file("src/os_posix.cpp", "int os() { return 1; }\n")
        .file("src/os_win32.cpp", "int os() { return 2; }\n")
        .build()
}

fn joined(call: &Invocation) -> String {
    call.args.join(" ")
}

#[test]
fn one_manifest_gives_each_target_its_own_command_lines() {
    let p = app();
    let linux = p.install(fakecc::gcc("13.2.0"));
    let mac = p.install(fakecc::clang("17.0.0").target(MAC));
    let mingw = p.install(fakecc::gcc("13.2.0").target(MINGW));
    for toolchain in [&linux, &mac, &mingw] {
        p.fracht("build").toolchain(toolchain).assert().success();
    }

    assert_eq!(linux.compiled_sources(), ["app.cpp", "main.cpp", "os_posix.cpp"]);
    assert_eq!(mac.compiled_sources(), ["app.cpp", "main.cpp", "os_posix.cpp"]);
    assert_eq!(mingw.compiled_sources(), ["app.cpp", "main.cpp", "os_win32.cpp"]);

    let compile = joined(&linux.compilation_of("src/app.cpp"));
    assert!(compile.contains(" -DALWAYS -Wno-maybe-uninitialized -MD "), "{compile}");
    let compile = joined(&mac.compilation_of("src/app.cpp"));
    assert!(compile.contains(" -DALWAYS -MD "), "clang is not gcc: {compile}");
    let compile = joined(&mingw.compilation_of("src/app.cpp"));
    assert!(compile.contains(" -DALWAYS -DNOMINMAX -MD "), "{compile}");

    let link = joined(&linux.link_of("bin/app"));
    assert!(link.contains("/libapp.a -ldl -lm -o "), "{link}");
    assert!(!link.contains("-framework") && !link.contains("ws2_32"), "{link}");
    let link = joined(&mac.link_of("bin/app"));
    assert!(link.contains("/libapp.a -framework Cocoa -framework IOKit -o "), "{link}");
    assert!(!link.contains("-ldl"), "{link}");
    let link = joined(&mingw.link_of("bin/app"));
    assert!(link.contains("/libapp.a -lws2_32 -o "), "{link}");

    let database = p.read("build/compile_commands.json");
    assert!(database.contains("os_win32.cpp") && !database.contains("os_posix.cpp"), "{database}");
}

#[test]
fn only_a_changed_table_that_applies_rebuilds() {
    let p = app();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    p.fracht("build").toolchain(&gcc).assert().success().stderr_lacks("Compiling");

    p.write("Fracht.toml", &APP.replace("\"NOMINMAX\"", "\"NOMINMAX\", \"WIN32_LEAN_AND_MEAN\""));
    p.fracht("build").toolchain(&gcc).assert().success().stderr_lacks("Compiling");

    let changed = APP.replace("-Wno-maybe-uninitialized", "-Wno-unused");
    p.write("Fracht.toml", &changed);
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("Compiling app src/app.cpp");

    p.write("Fracht.toml", &changed.replace("[\"dl\", \"m\"]", "[\"dl\"]"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_lacks("Compiling")
        .stderr_has("Linking app");
}

#[test]
fn tests_are_left_out_per_target_too() {
    let manifest = APP.to_owned()
        + "\n[target.'cfg(os = \"macos\")'.build]\nexclude = [\"tests/linux_only_test.cpp\"]\n";
    let p = package("app")
        .file("Fracht.toml", &manifest)
        .file("src/os_posix.cpp", "\n")
        .file("src/os_win32.cpp", "\n")
        .file("tests/linux_only_test.cpp", "\n")
        .build();
    let linux = p.install(fakecc::gcc("13.2.0"));
    let mac = p.install(fakecc::clang("17.0.0").target(MAC));
    p.fracht("test").toolchain(&linux).assert().success();
    p.fracht("test").toolchain(&mac).assert().success();
    assert!(linux.compiled_sources().contains(&"linux_only_test.cpp".to_owned()));
    assert!(!mac.compiled_sources().contains(&"linux_only_test.cpp".to_owned()));
}

#[test]
fn mistakes_in_target_tables_are_errors_on_every_target() {
    let p = app();
    let gcc = p.install(fakecc::gcc("13.2.0"));

    p.write("Fracht.toml", &APP.replace("os = \"macos\"", "os = \"macOS\""));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: [..]Fracht.toml: TOML parse error at line 12, column 9")
        .stderr_has(
            "unknown value \"macOS\" for `os`; the values are \"linux\", \"macos\", \"windows\" and \"freebsd\"",
        );

    p.write("Fracht.toml", &APP.replace("system-libs = [\"ws2_32\"]", "system-lib = [\"ws2_32\"]"));
    p.fracht("build").toolchain(&gcc).assert().failure().stderr_has(
        "unknown key `system-lib` under [target.'cfg(…)'.exports]; it takes `defines`, `flags`, \
         `link-flags`, `system-libs`, `libs` and `pkg-config`",
    );

    p.write(
        "Fracht.toml",
        &(APP.to_owned() + "\n[target.'cfg(unix)'.dependencies]\nfmt = \"10\"\n"),
    );
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("`dependencies` cannot be made conditional; [..]")
        .stderr_has(
            "  dependencies are the same on every system; declare them under [dependencies]",
        );

    // On Linux, the Windows table does not apply, but its typo still shows.
    p.write("Fracht.toml", &APP.replace("src/os_posix.cpp", "src/os_posx.cpp"));
    p.fracht("build").toolchain(&gcc).assert().failure().stderr_has(
        "error: `exclude` under [target.'cfg(windows)'.build] of package `app` has the pattern \
         `src/os_posx.cpp`, which matches none of its sources",
    );
}

#[test]
fn a_condition_nested_too_deep_is_an_error_not_a_crash() {
    let p = app();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let nested = format!("cfg({}unix{})", "not(".repeat(20_000), ")".repeat(20_000));
    p.write("Fracht.toml", &format!("{APP}\n[target.'{nested}'.build]\ndefines = [\"X\"]\n"));
    p.fracht("build").toolchain(&gcc).assert().failure().stderr_has(
        "conditions are nested more than 64 deep; \
         write the condition with fewer levels of `all`, `any` and `not`",
    );
}

#[test]
fn package_tree_and_doctor_need_no_compiler_for_target_tables() {
    let p = app();
    p.fracht("package --list")
        .env("PATH", p.root())
        .assert()
        .success()
        .stdout_has("src/os_win32.cpp")
        .stdout_has("src/os_posix.cpp");
    p.fracht("tree --offline").env("PATH", p.root()).assert().success().stdout_has("app 0.1.0");

    p.write("Fracht.toml", &APP.replace("cfg(windows)", "cfg(win)"));
    p.fracht("package")
        .env("PATH", p.root())
        .assert()
        .failure()
        .stderr_has("unknown word `win`; the words that stand alone are `unix` and `windows`");
}

#[test]
fn doctor_shows_what_conditions_are_evaluated_against() {
    let p = project().build();
    let mingw = p.install(fakecc::gcc("13.2.0").target(MINGW));
    p.fracht("doctor")
        .toolchain(&mingw)
        .assert()
        .success()
        .stdout_has("  target     x86_64-w64-mingw32")
        .stdout_has("  cfg        os = \"windows\", arch = \"x86_64\", compiler = \"gcc\", windows")
        .stdout_lacks("not recognized");

    let mac = p.install(fakecc::clang("17.0.0").target(MAC));
    p.fracht("doctor")
        .toolchain(&mac)
        .assert()
        .success()
        .stdout_has(
            "  cfg                os = \"macos\", arch = \"aarch64\", compiler = \"clang\", unix",
        )
        .stdout_has(&format!(
            "  install_name_tool  {}",
            mac.dir().join("install_name_tool").display()
        ))
        .stdout_has(&format!("  codesign           {}", mac.dir().join("codesign").display()));

    let riscv = p.install(fakecc::gcc("13.2.0").target("riscv64-unknown-elf"));
    p.fracht("doctor")
        .toolchain(&riscv)
        .assert()
        .success()
        .stdout_has("  cfg        os unknown, arch unknown, compiler = \"gcc\"")
        .stdout_has("Hints")
        .stdout_has(
            "  the target `riscv64-unknown-elf` of GCC 13.2.0 was not recognized: \
             fracht does not know its os or arch",
        )
        .stdout_has("    in [target.'cfg(…)'] tables, a condition on it never holds and only `not(…)` of it does");
}

#[test]
fn package_from_a_registry_follows_the_target_of_the_root() {
    let lib = package("plat").build();
    let tables = "\n[target.'cfg(os = \"linux\")'.exports]\nsystem-libs = [\"rt\"]\n\n\
                  [target.'cfg(os = \"macos\")'.exports]\nlink-flags = [\"-framework\", \"IOKit\"]\n\n\
                  [target.'cfg(windows)'.build]\nexclude = [\"src/plat_posix.cpp\"]\n\n\
                  [target.'cfg(unix)'.build]\nexclude = [\"src/plat_win32.cpp\"]\n";
    lib.write("Fracht.toml", &(lib.read("Fracht.toml") + tables));
    lib.write("src/plat_posix.cpp", "int plat() { return 1; }\n");
    lib.write("src/plat_win32.cpp", "int plat() { return 2; }\n");
    let reg = registry().publish(&lib);
    lib.fracht("publish")
        .env("PATH", lib.root())
        .assert()
        .success()
        .stderr_has("Published plat 0.1.0 to registry `default`");

    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dependencies]\nplat = \"0.1\"\n";
    let user = package("app").file("Fracht.toml", manifest).build();
    user.write_home(
        "config.toml",
        &format!("[registries.default]\nindex = \"{}\"\n", reg.dir().display()),
    );
    let linux = user.install(fakecc::gcc("13.2.0"));
    let mac = user.install(fakecc::clang("17.0.0").target(MAC));
    let mingw = user.install(fakecc::gcc("13.2.0").target(MINGW));
    for toolchain in [&linux, &mac, &mingw] {
        user.fracht("build").toolchain(toolchain).assert().success();
    }

    let plat_sources = |compiled: Vec<String>| {
        compiled.into_iter().filter(|source| source.starts_with("plat")).collect::<Vec<_>>()
    };
    assert_eq!(plat_sources(linux.compiled_sources()), ["plat.cpp", "plat_posix.cpp"]);
    assert_eq!(plat_sources(mac.compiled_sources()), ["plat.cpp", "plat_posix.cpp"]);
    assert_eq!(plat_sources(mingw.compiled_sources()), ["plat.cpp", "plat_win32.cpp"]);
    let link = joined(&linux.link_of("bin/app"));
    assert!(link.contains("/libplat.a -lrt -o "), "{link}");
    let link = joined(&mac.link_of("bin/app"));
    assert!(link.contains("/libplat.a -framework IOKit -o "), "{link}");
    let link = joined(&mingw.link_of("bin/app"));
    assert!(link.contains("/libplat.a -o "), "{link}");
}

#[test]
fn recipe_sources_and_cmake_options_per_target() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dependencies]\nportable = { path = \"../portable\" }\ngreet = { path = \"../greet\" }\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    p.write(
        "../portable/Fracht.toml",
        "[package]\nname = \"portable\"\nversion = \"1.0.0\"\nc-std = \"99\"\n\n\
         [build]\nsources = [\"lib/*.c\"]\ninclude-dirs = [\"lib\"]\n\n\
         [target.'cfg(unix)'.build]\nsources = [\"lib/unix/*.c\"]\n\n\
         [target.'cfg(windows)'.build]\nsources = [\"lib/win/io.c\"]\n",
    );
    for file in ["lib/core.c", "lib/unix/io.c", "lib/win/io.c"] {
        p.write(format!("../portable/{file}"), "\n");
    }
    p.write(
        "../greet/Fracht.toml",
        "[package]\nname = \"greet\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
         [build]\nsystem = \"cmake\"\n\n\
         [build.cmake]\noptions = { GREET_SHOUT = \"ON\", GREET_BACKEND = \"posix\" }\n\n\
         [exports]\nlibs = [\"greet\"]\n\n\
         [target.'cfg(windows)'.build.cmake]\noptions = { GREET_BACKEND = \"win32\" }\n\n\
         [target.'cfg(windows)'.exports]\nlibs = [\"greet_win32\"]\nsystem-libs = [\"ws2_32\"]\n",
    );
    p.write(
        "../greet/CMakeLists.txt",
        "project(greet CXX)\n# installs: lib/libgreet.a\n# installs: lib/libgreet_win32.a\n",
    );
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    let linux = p.install(fakecc::gcc("13.2.0"));
    let mingw = p.install(fakecc::gcc("13.2.0").target(MINGW));

    p.fracht("build").toolchain(&linux).cmake(&cmake).assert().success();
    assert_eq!(linux.compiled_sources(), ["app.cpp", "core.c", "io.c", "main.cpp"]);
    assert!(linux.compilation_of("lib/unix/io.c").has("-w"));
    assert_eq!(cmake.configurations()[0].args[1..3], ["-DGREET_BACKEND=posix", "-DGREET_SHOUT=ON"]);
    let link = joined(&linux.link_of("bin/app"));
    assert!(link.contains("/libgreet.a -o "), "{link}");

    cmake.clear_invocations();
    p.fracht("build").toolchain(&mingw).cmake(&cmake).assert().success();
    assert!(mingw.compilation_of("lib/win/io.c").has("-w"));
    assert_eq!(cmake.configurations()[0].args[1..3], ["-DGREET_BACKEND=win32", "-DGREET_SHOUT=ON"]);
    let link = joined(&mingw.link_of("bin/app"));
    assert!(
        link.contains("/libgreet.a ") && link.contains("/libgreet_win32.a -lws2_32 -o "),
        "{link}"
    );

    let portable = p.read("../portable/Fracht.toml").replace("lib/win/io.c", "lib/win/oi.c");
    p.write("../portable/Fracht.toml", &portable);
    p.fracht("build").toolchain(&linux).cmake(&cmake).assert().failure().stderr_has(
        "error: `sources` under [target.'cfg(windows)'.build] of package `portable` has the entry \
         `lib/win/oi.c`, which matches no file",
    );
}

const TOOLS: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
[dev-dependencies]\ngoogletest = \"1\"\n\n\
[[bin]]\nname = \"service\"\nsources = [\"tools/service/**\"]\n\n\
[target.'cfg(not(windows))'.build]\nexclude = [\"src/bin/regedit.cpp\", \"tools/service/**\"]\n";

#[test]
fn programs_are_left_out_per_target_too() {
    let p = package("app")
        .file("Fracht.toml", TOOLS)
        .file("src/bin/regedit.cpp", "int main() { return 0; }\n")
        .file("tools/service/service.cpp", "int main() { return 0; }\n")
        .build();
    let linux = p.install(fakecc::gcc("13.2.0"));
    let mingw = p.install(fakecc::gcc("13.2.0").target(MINGW));
    p.fracht("build").toolchain(&linux).assert().success();
    p.fracht("build").toolchain(&mingw).assert().success();

    assert_eq!(linux.compiled_sources(), ["app.cpp", "main.cpp"]);
    assert_eq!(mingw.compiled_sources(), ["app.cpp", "main.cpp", "regedit.cpp", "service.cpp"]);
    mingw.link_of("bin/regedit");
    mingw.link_of("bin/service");
    p.fracht("run").toolchain(&linux).assert().success().stdout_has("fake program app");

    p.write("Fracht.toml", &TOOLS.replace("regedit.cpp", "regedt.cpp"));
    p.fracht("build").toolchain(&linux).assert().failure().stderr_has(
        "`exclude` under [target.'cfg(not(windows))'.build] of package `app` has the pattern \
         `src/bin/regedt.cpp`, which matches none of its sources",
    );
}
