//! `pkg-config` under `[exports]` of a CMake package, the minimum that is read
//! from `CMakeLists.txt`, and the line that says a source is downloaded.

use std::fs;

use fracht_core::archive::{self, Entry};
use fracht_core::checksum::Sha256;
use fracht_testkit::{FileHost, HostRules, Project, fakecc, package, registry};

const BASE: &str = "build/dev/cmake/kit";

const KIT_MANIFEST: &str = "[package]\nname = \"kit\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
    [dependencies]\n\n[build]\nsystem = \"cmake\"\n\n[exports]\npkg-config = [\"kit-ui\", \"kit-net\"]\n";

/// What a project installs when it was built for another prefix than where it ended up.
fn pc(name: &str, body: &str) -> String {
    format!(
        "prefix=/where/it/was/built\nexec_prefix=${{prefix}}\nlibdir=${{exec_prefix}}/lib\n\
         includedir=${{prefix}}/include\n\nName: {name}\nDescription: {name}\nVersion: 1.0.0\n{body}"
    )
}

const KIT_LISTS: &str = "project(kit CXX)\n\
    # installs: lib/libkit-ui.a\n# installs: lib/libkit-net.a\n# installs: lib/libkit-core.a\n\
    # installs: lib/libunused.a\n# installs: include/kit/kit.h\n\
    # installs: lib/pkgconfig/kit-ui.pc\n# installs: lib/pkgconfig/kit-net.pc\n\
    # installs: lib/pkgconfig/kit-core.pc\n";

/// An application next to `kit`, two modules of which share a third.
fn app_using_kit() -> Project {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dependencies]\nkit = { path = \"../kit\" }\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    p.write("../kit/Fracht.toml", KIT_MANIFEST);
    p.write("../kit/CMakeLists.txt", KIT_LISTS);
    p.write("../kit/include/kit/kit.h", "#pragma once\n");
    p.write(
        "../kit/lib/pkgconfig/kit-ui.pc",
        &pc(
            "kit-ui",
            "Requires: kit-core >= 1.0\nLibs: -L${libdir} -lkit-ui\nCflags: -I${includedir}\n",
        ),
    );
    p.write(
        "../kit/lib/pkgconfig/kit-net.pc",
        &pc(
            "kit-net",
            "Requires: kit-core\nLibs: -L${libdir} -lkit-net -pthread\nCflags: -I${includedir}\n",
        ),
    );
    p.write(
        "../kit/lib/pkgconfig/kit-core.pc",
        &pc(
            "kit-core",
            "Libs: -L${libdir} -lkit-core\nLibs.private: -lm\n\
             Cflags: -I${includedir} -DKIT_STATIC -DKIT_LEVEL=2\n",
        ),
    );
    p
}

#[test]
fn modules_name_the_libraries_in_link_order_the_defines_and_the_system_libraries() {
    let p = app_using_kit();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .success()
        .stderr_has(" Configuring kit")
        .stderr_has("    Building kit")
        .stderr_lacks("warning")
        .stderr_lacks("note");

    let link = gcc.link_of("bin/app");
    let position = |name: &str| link.args.iter().position(|arg| arg.ends_with(name)).unwrap();
    assert!(position("libapp.a") < position("libkit-ui.a"));
    assert!(position("libkit-ui.a") < position("libkit-net.a"));
    assert!(position("libkit-net.a") < position("libkit-core.a"), "{:?}", link.args);
    assert!(!link.args.iter().any(|arg| arg.ends_with("libunused.a")), "{:?}", link.args);
    assert!(link.args.iter().any(|arg| arg == "-lm"), "{:?}", link.args);
    assert!(link.args.iter().any(|arg| arg == "-pthread"), "{:?}", link.args);
    assert!(position("libkit-core.a") < position("-lm"));

    let compile = gcc.compilation_of("src/app.cpp");
    assert!(compile.args.iter().any(|arg| arg == "-DKIT_STATIC"), "{:?}", compile.args);
    assert!(compile.args.iter().any(|arg| arg == "-DKIT_LEVEL=2"), "{:?}", compile.args);
    let include = format!("{BASE}/prefix/include");
    assert!(compile.args.iter().any(|arg| arg.ends_with(&include)), "{:?}", compile.args);
    assert!(
        !compile.args.iter().any(|arg| arg.contains("/where/it/was/built")),
        "the prefix that was baked in is not passed on: {:?}",
        compile.args
    );

    assert_eq!(cmake.configurations().len(), 1);
    assert_eq!(
        cmake.builds().len(),
        1,
        "installed once, before the packages that use it are planned"
    );
    cmake.clear_invocations();
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success().stderr_lacks("Building");
    assert!(cmake.configurations().is_empty() && cmake.builds().is_empty());
}

#[test]
fn what_is_listed_beside_the_modules_comes_after_what_they_name() {
    let p = app_using_kit();
    let manifest = KIT_MANIFEST.replace(
        "[exports]\n",
        "[exports]\nlibs = [\"unused\", \"kit-core\"]\nsystem-libs = [\"dl\"]\ndefines = [\"LISTED\"]\n",
    );
    p.write("../kit/Fracht.toml", &manifest);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success().stderr_lacks("warning");
    let link = gcc.link_of("bin/app");
    let names: Vec<&str> =
        link.args.iter().filter(|arg| arg.contains("/prefix/lib/")).map(String::as_str).collect();
    let files: Vec<&str> = names.iter().map(|path| path.rsplit('/').next().unwrap()).collect();
    assert_eq!(files, ["libkit-ui.a", "libkit-net.a", "libkit-core.a", "libunused.a"]);
    let compile = gcc.compilation_of("src/app.cpp");
    assert!(compile.args.iter().any(|arg| arg == "-DLISTED"), "{:?}", compile.args);
    assert!(compile.args.iter().any(|arg| arg == "-DKIT_STATIC"), "{:?}", compile.args);
}

#[test]
fn a_module_of_a_dependency_and_its_library_are_left_to_the_dependency() {
    let p = app_using_kit();
    p.write(
        "../kit/Fracht.toml",
        &KIT_MANIFEST.replace("[dependencies]\n", "[dependencies]\nzl = { path = \"../zl\" }\n"),
    );
    p.write(
        "../kit/lib/pkgconfig/kit-core.pc",
        &pc(
            "kit-core",
            "Requires.private: zl\nLibs: -L${libdir} -lkit-core\nLibs.private: -lzl -lm\n\
             Cflags: -I${includedir}\n",
        ),
    );
    p.write(
        "../zl/Fracht.toml",
        "[package]\nname = \"zl\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
         [build]\nsystem = \"cmake\"\n\n[exports]\nlibs = [\"zl\"]\n",
    );
    p.write("../zl/CMakeLists.txt", "# installs: lib/libzl.a\n# installs: include/zl.h\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .success()
        .stderr_lacks("requires `zl`");
    let link = gcc.link_of("bin/app");
    assert!(!link.args.iter().any(|arg| arg == "-lzl"), "{:?}", link.args);
    assert_eq!(link.args.iter().filter(|arg| arg.ends_with("libzl.a")).count(), 1);
    assert!(link.args.iter().any(|arg| arg == "-lm"));

    p.fracht("clean").assert().success();
    p.fracht("build -v")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .success()
        .stderr_has(
            "note: package `kit`: module `kit-core` requires `zl`, which the install does not \
             hold; it is left to the dependencies of the package",
        )
        .stderr_has("note: package `kit`: `-lzl` of module `kit-core` is left to the dependency");
}

#[test]
fn a_module_that_no_install_has_is_an_error_that_lists_the_modules_there_are() {
    let p = app_using_kit();
    p.write("../kit/Fracht.toml", &KIT_MANIFEST.replace("\"kit-ui\"", "\"kit-uii\""));
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().failure().stderr_has(
        "error: `kit-uii` under `pkg-config` in [exports] of package `kit` is no module of its \
         install: it has kit-core, kit-net, kit-ui",
    );
    assert!(gcc.compiled_sources().is_empty(), "nothing is compiled before the exports are known");
}

#[test]
fn paths_that_lead_out_of_the_install_are_dropped_with_a_note() {
    let p = app_using_kit();
    p.write(
        "../kit/lib/pkgconfig/kit-core.pc",
        &pc(
            "kit-core",
            "Libs: -L/usr/lib/evil -L${libdir} -lkit-core\n\
             Cflags: -I/usr/include/evil -I${includedir} -I${prefix}/../outside\n",
        ),
    );
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .success()
        .stderr_has("note: package `kit`: module `kit-core` names `-I/usr/include/evil`, which is not below the install ")
        .stderr_has("it is not passed on")
        .stderr_has("`-L/usr/lib/evil`")
        .stderr_has("`-I/where/it/was/built/../outside`");
    for call in gcc.invocations() {
        assert!(
            !call.args.iter().any(|arg| arg.contains("evil") || arg.contains("outside")),
            "{:?}",
            call.args
        );
    }
}

#[test]
fn the_install_of_a_dry_run_is_not_made_and_the_package_is_planned_without_its_libraries() {
    let p = app_using_kit();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    let dry = p.fracht("build --dry-run").toolchain(&gcc).cmake(&cmake).assert().success();
    assert!(!dry.stdout().contains("libkit-ui.a"), "{}", dry.stdout());
    assert!(cmake.builds().is_empty());
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success();
    let dry = p.fracht("build --dry-run").toolchain(&gcc).cmake(&cmake).assert().success();
    assert!(dry.stdout().contains("libkit-ui.a"), "{}", dry.stdout());
    assert!(cmake.builds().len() == 1, "the dry run installs nothing either way");
}

#[test]
fn a_cmake_package_whose_modules_are_chosen_may_be_a_dev_dependency() {
    let p = app_using_kit();
    let manifest = p.read("Fracht.toml").replace("[dependencies]", "[dev-dependencies]");
    p.write("Fracht.toml", &manifest);
    p.write("tests/main.cpp", "int main() {}\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success().stderr_lacks("kit");
    assert!(cmake.builds().is_empty(), "a build does not install what only the tests use");
    p.fracht("test").toolchain(&gcc).cmake(&cmake).assert().success().stderr_has("Building kit");
    assert_eq!(cmake.builds().len(), 1);
}

/// The manifest of `kit` that names its libraries, so that these tests do not depend on `pkg-config`.
fn with_libs(manifest: &str) -> String {
    let modules = "pkg-config = [\"kit-ui\", \"kit-net\"]";
    manifest.replace(modules, "libs = [\"kit-ui\", \"kit-net\", \"kit-core\"]")
}

const MINIMUM_LISTS: &str = "# a comment first\n\
    CMake_Minimum_Required(\n  VERSION 3.15...3.31\n  FATAL_ERROR)\nproject(kit CXX)\n";

#[test]
fn a_recipe_without_minimum_gets_it_from_the_top_cmakelists() {
    let p = app_using_kit();
    p.write("../kit/Fracht.toml", &with_libs(KIT_MANIFEST));
    p.write("../kit/CMakeLists.txt", &format!("{MINIMUM_LISTS}{KIT_LISTS}"));
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let old = p.install_cmake(fakecc::cmake("2.8.12"));
    p.fracht("build").toolchain(&gcc).cmake(&old).assert().failure().stderr_has(&format!(
        "error: package `kit` is built with CMake and needs version 3.15 or newer, but {} is 2.8.12",
        old.program().display()
    ));

    let new = p.install_cmake(fakecc::cmake("3.20.1"));
    p.fracht("build").toolchain(&gcc).cmake(&new).assert().success();

    p.write(
        "../kit/CMakeLists.txt",
        &format!("{MINIMUM_LISTS}{KIT_LISTS}").replace("3.15", "3.40"),
    );
    p.write(
        "../kit/Fracht.toml",
        &with_libs(KIT_MANIFEST).replace(
            "[build]\nsystem = \"cmake\"\n",
            "[build]\nsystem = \"cmake\"\n\n[build.cmake]\nminimum = \"3.5\"\n",
        ),
    );
    p.fracht("build").toolchain(&gcc).cmake(&new).assert().success();
}

#[test]
fn a_cmakelists_whose_minimum_cannot_be_read_changes_nothing() {
    let p = app_using_kit();
    p.write("../kit/Fracht.toml", &with_libs(KIT_MANIFEST));
    p.write(
        "../kit/CMakeLists.txt",
        &format!("cmake_minimum_required(VERSION ${{V}})\n{KIT_LISTS}"),
    );
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let old = p.install_cmake(fakecc::cmake("2.8.12"));
    p.fracht("build").toolchain(&gcc).cmake(&old).assert().success();
}

#[test]
fn a_source_that_is_downloaded_is_announced_once_and_not_when_it_is_in_the_cache() {
    let p = package("app")
        .file(
            "Fracht.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
             [dependencies]\ntiny = \"1\"\n",
        )
        .build();
    let file = |path: &str, contents: &str| Entry {
        path: format!("tiny-1.0/{path}"),
        contents: contents.as_bytes().to_vec(),
        executable: false,
    };
    let tarball = archive::pack(&[
        file("tiny.h", "int tiny(void);\n"),
        file("src/tiny.c", "#include \"tiny.h\"\nint tiny(void) { return 1; }\n"),
    ])
    .unwrap();
    let hosted = p.root().with_file_name("hosted");
    fs::create_dir_all(&hosted).unwrap();
    fs::write(hosted.join("tiny-1.0.tar.gz"), &tarball).unwrap();
    let host = FileHost::start(&hosted, HostRules::default());
    let recipe = format!(
        "\n[source]\nurl = \"{}/tiny-1.0.tar.gz\"\nsha256 = \"{}\"\n\n\
         [build]\nsources = [\"src/*.c\"]\ninclude-dirs = [\".\"]\n",
        host.url(),
        Sha256::of(&tarball).as_str()
    );
    registry().package("tiny", "1.0.0").c_std("99").manifest_tables(&recipe).publish(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));

    let first = p.fracht("build").toolchain(&gcc).assert().success();
    let first = first.stderr_has(" Downloading tiny 1.0.0\n");
    assert_eq!(first.stderr().matches("Downloading").count(), 1, "{}", first.stderr());
    assert!(
        first.stderr().find("Downloading").unwrap() < first.stderr().find("Compiling").unwrap()
    );
    p.fracht("clean").assert().success();
    p.fracht("build").toolchain(&gcc).assert().success().stderr_lacks("Downloading");

    fs::remove_dir_all(p.home().join(".fracht/src/upstream")).unwrap();
    p.fracht("clean").assert().success();
    let json = p.fracht("build --message-format json").toolchain(&gcc).assert().success();
    let lines = json.json_lines(true);
    assert!(lines.iter().all(|line| line["reason"] == "build-finished"), "{lines:?}");
    assert!(json.stderr().contains(" Downloading tiny 1.0.0\n"), "as `Compiling`, on stderr");
    assert!(!json.stdout().contains("Downloading"), "{}", json.stdout());
}

/// The arguments of `src/app.cpp` in the database; none if it has no entry.
fn app_arguments(p: &Project) -> Vec<String> {
    let database: serde_json::Value =
        serde_json::from_str(&p.read("build/compile_commands.json")).unwrap_or_default();
    let entries = database.as_array().into_iter().flatten();
    let mut entries = entries
        .filter(|entry| entry["file"].as_str().is_some_and(|file| file.ends_with("src/app.cpp")));
    let arguments = entries.next().and_then(|entry| entry["arguments"].as_array());
    arguments.into_iter().flatten().filter_map(|a| a.as_str()).map(str::to_owned).collect()
}

#[test]
fn compdb_installs_nothing_and_says_which_modules_are_not_known_until_a_build_made_them_so() {
    let p = app_using_kit();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("compdb")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .success()
        .stderr_has("Wrote [..]build/compile_commands.json")
        .stderr_has("note: the `pkg-config` modules of `kit` are not installed yet")
        .stderr_has("`fracht build` installs them and writes the file again");
    assert!(cmake.configurations().is_empty() && cmake.builds().is_empty());
    assert!(gcc.compilations().is_empty());
    assert!(!app_arguments(&p).is_empty());
    assert!(!app_arguments(&p).iter().any(|arg| arg == "-DKIT_STATIC"));

    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success();
    assert!(app_arguments(&p).iter().any(|arg| arg == "-DKIT_STATIC"));
    cmake.clear_invocations();
    p.fracht("compdb")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .success()
        .stderr_lacks("note")
        .stderr_lacks("not installed yet");
    assert!(cmake.configurations().is_empty() && cmake.builds().is_empty());
    let arguments = app_arguments(&p);
    assert!(arguments.iter().any(|arg| arg == "-DKIT_STATIC"), "{arguments:?}");
    assert!(arguments.iter().any(|arg| arg == "-DKIT_LEVEL=2"), "{arguments:?}");
}

/// `kit` with a dependency `zl` that installs a module `zl-extra`, which a module of `kit` requires.
fn kit_requiring_a_module_of_zl(zl_exports: &str) -> Project {
    let p = app_using_kit();
    p.write(
        "../kit/Fracht.toml",
        &KIT_MANIFEST.replace("[dependencies]\n", "[dependencies]\nzl = { path = \"../zl\" }\n"),
    );
    p.write(
        "../kit/lib/pkgconfig/kit-core.pc",
        &pc(
            "kit-core",
            "Requires: zl-extra\nLibs: -L${libdir} -lkit-core\nCflags: -I${includedir}\n",
        ),
    );
    p.write(
        "../zl/Fracht.toml",
        &format!(
            "[package]\nname = \"zl\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
             [build]\nsystem = \"cmake\"\n\n[exports]\n{zl_exports}\n"
        ),
    );
    p.write(
        "../zl/CMakeLists.txt",
        "# installs: lib/libzl.a\n# installs: lib/libzl-extra.a\n# installs: include/zl.h\n\
         # installs: lib/pkgconfig/zl-extra.pc\n",
    );
    p.write(
        "../zl/lib/pkgconfig/zl-extra.pc",
        &pc("zl-extra", "Libs: -L${libdir} -lzl-extra\nCflags: -I${includedir}\n"),
    );
    p
}

#[test]
fn a_required_module_that_a_dependency_installs_without_exporting_it_is_warned_about() {
    let p = kit_requiring_a_module_of_zl("libs = [\"zl\"]");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success().stderr_has(
        "warning: package `kit`: module `kit-core` requires `zl-extra`, which dependency `zl` \
             installs but does not export: `zl-extra` would be missing from the link line; add \
             `zl-extra` to `pkg-config` under [exports] of the recipe of `zl`",
    );
    let link = gcc.link_of("bin/app");
    assert!(!link.args.iter().any(|arg| arg.ends_with("libzl-extra.a")), "{:?}", link.args);
}

#[test]
fn nothing_is_said_when_the_dependency_exports_the_module_that_is_required() {
    let p = kit_requiring_a_module_of_zl("pkg-config = [\"zl-extra\"]\nlibs = [\"zl\"]");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .success()
        .stderr_lacks("does not export")
        .stderr_lacks("note");
    let link = gcc.link_of("bin/app");
    assert!(link.args.iter().any(|arg| arg.ends_with("libzl-extra.a")), "{:?}", link.args);
}

/// `kit` with a fourth module, `other`, which is not in the family `kit-*`.
fn app_using_kit_and_other() -> Project {
    let p = app_using_kit();
    p.write("../kit/CMakeLists.txt", &format!("{KIT_LISTS}# installs: lib/pkgconfig/other.pc\n"));
    p.write(
        "../kit/lib/pkgconfig/other.pc",
        &pc("other", "Libs: -L${libdir} -lunused\nCflags: -I${includedir}\n"),
    );
    p
}

fn kit_with_exports(p: &Project, exports: &str) {
    let manifest =
        KIT_MANIFEST.replace("[exports]\npkg-config = [\"kit-ui\", \"kit-net\"]\n", exports);
    p.write("../kit/Fracht.toml", &manifest);
}

fn linked_libraries(gcc: &fakecc::Toolchain) -> Vec<String> {
    let link = gcc.link_of("bin/app");
    link.args
        .iter()
        .filter(|arg| arg.contains("/prefix/lib/"))
        .map(|path| path.rsplit('/').next().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn a_star_takes_every_module_of_the_install_and_links_each_before_what_it_requires() {
    let p = app_using_kit_and_other();
    kit_with_exports(&p, "[exports]\npkg-config = [\"*\"]\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success().stderr_lacks("warning");
    assert_eq!(
        linked_libraries(&gcc),
        ["libkit-net.a", "libkit-ui.a", "libkit-core.a", "libunused.a"],
        "kit-core, which the sorted modules reach first, is linked after both that require it"
    );
    let compile = gcc.compilation_of("src/app.cpp");
    assert!(compile.args.iter().any(|arg| arg == "-DKIT_STATIC"), "{:?}", compile.args);
}

#[test]
fn a_family_pattern_takes_only_the_family_and_an_exact_name_beside_it_is_added() {
    let p = app_using_kit_and_other();
    kit_with_exports(&p, "[exports]\npkg-config = [\"kit-*\"]\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success().stderr_lacks("warning");
    assert_eq!(linked_libraries(&gcc), ["libkit-net.a", "libkit-ui.a", "libkit-core.a"]);

    kit_with_exports(&p, "[exports]\npkg-config = [\"kit-*\", \"other\"]\n");
    gcc.clear_invocations();
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success().stderr_lacks("warning");
    assert_eq!(
        linked_libraries(&gcc),
        ["libkit-net.a", "libkit-ui.a", "libkit-core.a", "libunused.a"],
        "changing the list links again with what it now names"
    );
}

#[test]
fn a_pattern_that_matches_no_module_is_an_error_that_lists_the_modules_there_are() {
    let p = app_using_kit();
    kit_with_exports(&p, "[exports]\npkg-config = [\"kit-ui\", \"nothing_*\"]\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().failure().stderr_has(
        "error: `nothing_*` under `pkg-config` in [exports] of package `kit` matches no module \
         of its install: it has kit-core, kit-net, kit-ui",
    );
    assert!(gcc.compiled_sources().is_empty(), "nothing is compiled before the exports are known");
}

#[test]
fn a_pattern_may_stand_in_the_exports_of_a_target_table() {
    let p = app_using_kit_and_other();
    kit_with_exports(&p, "[target.'cfg(unix)'.exports]\npkg-config = [\"kit-*\"]\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success().stderr_lacks("warning");
    assert_eq!(linked_libraries(&gcc), ["libkit-net.a", "libkit-ui.a", "libkit-core.a"]);
}

#[test]
fn a_dependency_that_exports_every_module_is_not_warned_about() {
    let p = kit_requiring_a_module_of_zl("pkg-config = [\"*\"]\nlibs = [\"zl\"]");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .success()
        .stderr_lacks("does not export")
        .stderr_lacks("note");
    let link = gcc.link_of("bin/app");
    assert!(link.args.iter().any(|arg| arg.ends_with("libzl-extra.a")), "{:?}", link.args);
}
