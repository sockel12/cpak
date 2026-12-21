//! `[libraries]` and `library` under `[package]`: packages built as shared
//! libraries, what their users link, and what cannot be combined with them.

use fracht_testkit::fakecc::{self, Invocation};
use fracht_testkit::{Project, elf, project, registry};

fn joined(call: &Invocation) -> String {
    call.args.join(" ")
}

/// A library beside the project, in the fixed layout, at version `1.2.0`.
fn library(p: &Project, name: &str, tables: &str) {
    p.write(
        format!("../{name}/Fracht.toml"),
        &format!("[package]\nname = \"{name}\"\nversion = \"1.2.0\"\ncxx-std = \"11\"\n\n{tables}"),
    );
    p.write(format!("../{name}/include/{name}/{name}.hpp"), "#pragma once\n");
    p.write(format!("../{name}/src/{name}.cpp"), &format!("#include \"{name}/{name}.hpp\"\n"));
}

/// `app` depends on `geometry`, which depends on `zlib`; `tables` go into
/// the manifest of `app`, `geometry` into that of `geometry`.
fn app(tables: &str, geometry: &str) -> Project {
    let p = project()
        .file(
            "Fracht.toml",
            &format!(
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                 [dependencies]\ngeometry = {{ path = \"../geometry\" }}\n\n{tables}"
            ),
        )
        .file("include/app/app.hpp", "#pragma once\n")
        .file("src/app.cpp", "#include \"app/app.hpp\"\n")
        .file("src/main.cpp", "int main() {}\n")
        .file("tests/app_test.cpp", "int main() {}\n")
        .build();
    library(
        &p,
        "geometry",
        &format!("{geometry}[dependencies]\nzlib = {{ path = \"../zlib\" }}\n"),
    );
    library(&p, "zlib", "");
    p
}

const SHARED_GEOMETRY: &str = "[libraries]\nshared = [\"geometry\"]\n";

#[test]
fn a_shared_package_gets_its_soname_and_the_program_loads_it_through_a_run_path() {
    let p = app(SHARED_GEOMETRY, "");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("run")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("     Linking libgeometry.so.1")
        .stderr_has("     Linking app");

    let lib = p.root().join("build/dev/lib");
    let lib = lib.display();
    for compilation in gcc.compilations() {
        assert!(compilation.has("-fPIC"), "{}", joined(&compilation));
    }
    let geometry = joined(&gcc.link_of("lib/libgeometry.so.1"));
    assert!(geometry.starts_with("-shared -Wl,-soname,libgeometry.so.1 "), "{geometry}");
    assert!(
        geometry.ends_with(&format!(
            "obj/geometry/src/geometry.cpp.o {lib}/libzlib.a -Wl,--no-undefined \
             -o {lib}/libgeometry.so.1"
        )),
        "all of zlib that geometry needs goes into it: {geometry}"
    );
    let program = joined(&gcc.link_of("bin/app"));
    assert!(
        program.ends_with(&format!(
            "{lib}/libapp.a {lib}/libgeometry.so.1 -Wl,-rpath,{lib} -o {}",
            p.root().join("build/dev/bin/app").display()
        )),
        "zlib is not linked a second time: {program}"
    );

    gcc.clear_invocations();
    p.fracht("test").toolchain(&gcc).assert().success();
    let tests = joined(&gcc.link_of("bin/app-tests"));
    assert!(tests.contains(&format!("libgeometry.so.1 -Wl,-rpath,{lib} -o")), "{tests}");
    assert!(gcc.compilations().iter().all(|c| !c.args.iter().any(|a| a.ends_with("zlib.cpp"))));
}

#[test]
fn a_switch_to_a_shared_package_compiles_everything_again_and_back() {
    let p = app("", "");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    assert!(gcc.compilations().iter().all(|c| !c.has("-fPIC")));
    assert!(p.root().join("build/dev/lib/libgeometry.a").is_file());

    gcc.clear_invocations();
    let manifest = p.read("Fracht.toml");
    p.write("Fracht.toml", &format!("{manifest}{SHARED_GEOMETRY}"));
    p.fracht("build").toolchain(&gcc).assert().success();
    assert_eq!(gcc.compilations().len(), 4, "everything, with -fPIC");
    assert!(p.root().join("build/dev/lib/libgeometry.so.1").is_file());

    gcc.clear_invocations();
    p.fracht("build").toolchain(&gcc).assert().success().stderr_lacks("Linking");
    assert!(gcc.invocations().iter().all(|c| c.args.iter().all(|a| a != "-c")));

    gcc.clear_invocations();
    p.write("Fracht.toml", &manifest);
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("Archiving libgeometry.a");
    assert_eq!(gcc.compilations().len(), 4, "everything, without -fPIC");
}

#[test]
fn a_dependency_from_a_registry_is_built_into_a_directory_of_its_own_when_shared() {
    let p = project()
        .file(
            "Fracht.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
             [dependencies]\nfmt = \"10\"\n",
        )
        .file("src/main.cpp", "int main() {}\n")
        .file("include/app/.keep", "")
        .file("tests/.keep", "")
        .build();
    registry().package("fmt", "10.2.1").publish(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    let static_dir = gcc.compilation_of("fmt.cpp").value_of("-o").unwrap_or_default().to_owned();

    gcc.clear_invocations();
    let manifest = p.read("Fracht.toml");
    p.write("Fracht.toml", &format!("{manifest}\n[libraries]\nshared = [\"fmt\"]\n"));
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("Linking libfmt.so.10");
    let shared_dir = gcc.compilation_of("fmt.cpp").value_of("-o").unwrap_or_default().to_owned();
    assert!(static_dir.contains("/build/dev/deps/fmt-10.2.1-"), "{static_dir}");
    assert_ne!(static_dir, shared_dir);

    gcc.clear_invocations();
    p.write("Fracht.toml", &manifest);
    p.fracht("build").toolchain(&gcc).assert().success().stderr_lacks("Compiling fmt");
}

#[test]
fn a_package_s_own_word_counts_unless_the_root_names_it() {
    let p = app("", "library = \"shared\"\n\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("Linking libgeometry.so.1");

    let root = p.read("Fracht.toml");
    p.write("Fracht.toml", &format!("{root}[libraries]\nstatic = [\"geometry\"]\n"));
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("Archiving libgeometry.a");

    p.write("Fracht.toml", &format!("{root}[libraries]\ndefault = \"shared\"\n"));
    gcc.clear_invocations();
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Linking libgeometry.so.1")
        .stderr_has("Linking libzlib.so.1")
        .stderr_has("Linking libapp.so.0.1");
    let program = joined(&gcc.link_of("bin/app"));
    let lib = p.root().join("build/dev/lib");
    let lib = lib.display();
    assert!(
        program.contains(&format!(
            "{lib}/libapp.so.0.1 {lib}/libgeometry.so.1 {lib}/libzlib.so.1 -Wl,-rpath,{lib} -o"
        )),
        "{program}"
    );
}

#[test]
fn a_static_package_in_two_images_is_refused_before_anything_is_compiled() {
    let p = app(SHARED_GEOMETRY, "");
    let manifest = p.read("Fracht.toml");
    p.write(
        "Fracht.toml",
        &manifest.replace("[dependencies]\n", "[dependencies]\nzlib = { path = \"../zlib\" }\n"),
    );
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().failure().stderr_has(
        "error: package `zlib` is a static library that both the programs of `app` and the \
             shared library of `geometry` would link in, so its code and its global variables \
             would exist twice in one running program\n  \
             build `zlib` as a shared library too: add it to `shared` under [libraries]: \
             shared = [\"geometry\", \"zlib\"]",
    );
    assert!(gcc.compilations().is_empty());

    p.write(
        "Fracht.toml",
        &format!(
            "{}[libraries]\nshared = [\"geometry\", \"zlib\"]\n",
            manifest
                .replace("[dependencies]\n", "[dependencies]\nzlib = { path = \"../zlib\" }\n")
                .replace(SHARED_GEOMETRY, "")
        ),
    );
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("Linking libzlib.so.1");
    let program = joined(&gcc.link_of("bin/app"));
    assert!(!program.contains("libzlib.a"), "{program}");
}

#[test]
fn a_dev_dependency_that_brings_a_static_package_of_a_shared_one_again_is_refused() {
    let p = app(
        "[dev-dependencies]\nmock = { path = \"../mock\" }\n\n\
         [libraries]\nshared = [\"geometry\"]\n",
        "",
    );
    library(&p, "mock", "[dependencies]\nzlib = { path = \"../zlib\" }\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test").toolchain(&gcc).assert().failure().stderr_has(
        "error: package `zlib` is a static library that both the test programs of `app` and the \
         shared library of `geometry` would link in, [..]",
    );
}

#[test]
fn a_fully_static_or_static_runtime_profile_and_a_windows_target_refuse_a_shared_package() {
    let p = app(&format!("{SHARED_GEOMETRY}\n[profile.release]\nlink = \"static\"\n"), "");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build --release").toolchain(&gcc).assert().failure().stderr_has(
        "error: package `geometry` is built as a shared library (named in `shared` under \
         [libraries]), but [profile.release] has `link = \"static\"`, and a fully static program \
         loads no shared library\n  \
         remove `geometry` from `shared` under [libraries], or set `link = \"dynamic\"` under \
         [profile.release]",
    );
    p.fracht("build").toolchain(&gcc).assert().success();

    let manifest = p.read("Fracht.toml").replace("\"static\"", "\"static-runtime\"");
    p.write("Fracht.toml", &manifest);
    p.fracht("build --release").toolchain(&gcc).assert().failure().stderr_has(
        "error: package `geometry` is built as a shared library (named in `shared` under \
         [libraries]), but [profile.release] has `link = \"static-runtime\"`, which would give \
         each shared library a C++ runtime of its own\n  \
         remove `geometry` from `shared` under [libraries], or set `link = \"dynamic\"` under \
         [profile.release]; `fracht bundle` then ships the C++ runtime with the program",
    );

    let mingw = p.install(fakecc::gcc("13.2.0").target("x86_64-w64-mingw32"));
    p.fracht("build").toolchain(&mingw).assert().failure().stderr_has(
        "error: package `geometry` is built as a shared library (named in `shared` under \
         [libraries]), but fracht builds shared libraries of packages for Linux and macOS only so \
         far, and this build is for x86_64-w64-mingw32\n  \
         remove `geometry` from `shared` under [libraries]",
    );
}

#[test]
fn names_that_change_nothing_are_warned_about_and_a_dependency_s_table_is_noted() {
    let p = app(
        "[libraries]\nshared = [\"geometry\", \"geometri\", \"headers\"]\n",
        "[libraries]\nshared = [\"zlib\"]\n\n",
    );
    let manifest = p.read("Fracht.toml");
    p.write(
        "Fracht.toml",
        &manifest
            .replace("[dependencies]\n", "[dependencies]\nheaders = { path = \"../headers\" }\n"),
    );
    p.write(
        "../headers/Fracht.toml",
        "[package]\nname = \"headers\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n",
    );
    p.write("../headers/include/headers/headers.hpp", "#pragma once\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has(
            "warning: `geometri` under [libraries] is no package of this build, so it changes \
             nothing\n  \
             correct the name; a package that a feature or a [target] table leaves out is not built",
        )
        .stderr_has(
            "warning: package `headers` is named in `shared` under [libraries], but it has no code \
             of its own, only headers, so it stays a package of headers\n  \
             remove it from `shared`; what its headers call is linked as its dependencies are",
        )
        .stderr_has(
            "note: [libraries] of package `geometry` is not used: only the [libraries] of the \
             package that a command runs in decides\n  \
             name the packages in the [libraries] of `app`, or give `geometry` its own \
             `library = \"shared\"` under [package]",
        )
        .stderr_has("Archiving libzlib.a")
        .stderr_has("Linking libgeometry.so.1");

    p.write("Fracht.toml", &format!("{manifest}static = [\"geometry\"]\n"));
    p.fracht("build").toolchain(&gcc).assert().failure().stderr_has(
        "`geometry` is in both `shared` and `static` under [libraries]; a package is built one \
         way, so remove it from one of the lists",
    );
}

#[test]
fn a_cmake_package_is_built_with_build_shared_libs_and_linked_as_shared_library() {
    let p = project()
        .file(
            "Fracht.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
             [dependencies]\ngreet = { path = \"../greet\" }\n\n\
             [libraries]\nshared = [\"greet\"]\n",
        )
        .file("src/main.cpp", "int main() {}\n")
        .file("include/app/.keep", "")
        .file("tests/.keep", "")
        .build();
    p.write(
        "../greet/Fracht.toml",
        "[package]\nname = \"greet\"\nversion = \"1.2.0\"\ncxx-std = \"11\"\n\n\
         [build]\nsystem = \"cmake\"\n\n[exports]\nlibs = [\"greet\"]\n",
    );
    p.write(
        "../greet/CMakeLists.txt",
        "project(greet CXX)\n# installs: lib/libgreet.so\n# installs: include/greet/greet.h\n",
    );
    p.write("../greet/include/greet/greet.h", "#pragma once\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success();

    let base = p.root().join("build/dev/cmake/greet");
    let toolchain = p.read(base.join("toolchain.cmake"));
    for line in [
        "set(BUILD_SHARED_LIBS ON CACHE BOOL \"\" FORCE)\n",
        "set(CMAKE_POSITION_INDEPENDENT_CODE ON CACHE BOOL \"\")\n",
        "set(CMAKE_INSTALL_RPATH_USE_LINK_PATH ON CACHE BOOL \"\")\n",
    ] {
        assert!(toolchain.contains(line), "{line} in {toolchain}");
    }
    let prefix_lib = base.join("prefix/lib");
    let program = joined(&gcc.link_of("bin/app"));
    assert!(
        program.ends_with(&format!(
            "{0}/libgreet.so -Wl,-rpath,{0} -o {1}",
            prefix_lib.display(),
            p.root().join("build/dev/bin/app").display()
        )),
        "{program}"
    );

    p.write(
        "../greet/CMakeLists.txt",
        "project(greet CXX)\n# installs: lib/libgreet.a\n# installs: include/greet/greet.h\n",
    );
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().failure().stderr_has(
        "error: package `greet` is built as a shared library, but its CMake project installed \
         libgreet.a and no libgreet.so: it builds a static library even with BUILD_SHARED_LIBS on\n  \
         add `greet` to `static` under [libraries], or have its CMakeLists.txt build `greet` \
         with add_library(greet SHARED …) or without a type",
    );
}

#[test]
fn a_bundle_holds_the_shared_package_under_its_soname_and_what_it_loads() {
    let p = app(SHARED_GEOMETRY, "[system-dependencies]\nz = \"1\"\n\n");
    let sys = p.root().with_file_name("sys");
    p.write(
        "../sys/pc/z.pc",
        "prefix=${pcfiledir}/..\nName: z\nVersion: 1.3.1\nLibs: -L${prefix}/lib -lz\n",
    );
    let z = elf::shared_library("libz.so.1", &["libc.so.6"], None);
    p.write_bytes("../sys/lib/libz.so", &z);
    p.write_bytes("../sys/lib/libz.so.1", &z);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    gcc.link_elf();
    p.fracht("bundle")
        .toolchain(&gcc)
        .env("PKG_CONFIG_PATH", sys.join("pc"))
        .env("PKG_CONFIG_LIBDIR", "")
        .assert()
        .success()
        .stderr_has("Bundled build/dev/bundle: 1 program, 2 shared libraries");

    let out = p.root().join("build/dev");
    let library =
        fracht_core::elf::read(&std::fs::read(out.join("lib/libgeometry.so.1")).unwrap()).unwrap();
    assert_eq!(library.soname.as_deref(), Some("libgeometry.so.1"));
    assert_eq!(library.needed, ["libz.so.1"]);
    let z_dir = format!("{}/pc/../lib", sys.display());
    assert_eq!(library.runpath, [z_dir.as_str()]);
    let bundle = out.join("bundle");
    assert!(bundle.join("lib/libgeometry.so.1").is_file());
    assert!(bundle.join("lib/libz.so.1").is_file());
    let bundled = fracht_core::elf::read(&std::fs::read(bundle.join("bin/app")).unwrap()).unwrap();
    assert_eq!(bundled.needed, ["libgeometry.so.1", "libz.so.1"]);
    assert_eq!(bundled.runpath, ["$ORIGIN/../lib"]);
    let relinked = joined(&gcc.link_of("bundle-bin/app"));
    assert!(
        relinked.contains(&format!(
            "-Wl,-rpath-link,{0} -Wl,-rpath-link,{z_dir} -Wl,--no-as-needed {0}/libgeometry.so.1",
            out.join("lib").display()
        )),
        "{relinked}"
    );
}

#[test]
fn tree_and_metadata_say_which_packages_are_shared_and_why() {
    let p = app(SHARED_GEOMETRY, "");
    let manifest = p.read("../zlib/Fracht.toml");
    p.write("../zlib/Fracht.toml", &format!("{manifest}library = \"shared\"\n"));
    p.fracht("tree")
        .assert()
        .success()
        .stdout_has("└── geometry 1.2.0 ([..]) shared library: named in `shared` under [libraries]")
        .stdout_has(
            "    └── zlib 1.2.0 ([..]) shared library: `library = \"shared\"` under its [package]",
        )
        .stdout_lacks("app 0.1.0 shared");

    let metadata = p.fracht("metadata").assert().success().stdout_json();
    assert_eq!(
        metadata["package"]["library"],
        serde_json::json!({
            "kind": "static",
            "reason": "unset",
            "path": p.root().join("build/dev/lib/libapp.a").display().to_string(),
        })
    );
    let dependencies = metadata["dependencies"].as_array().unwrap();
    let library = |name: &str| {
        let entry = dependencies.iter().find(|entry| entry["name"] == name).unwrap();
        entry["library"].clone()
    };
    assert_eq!(library("geometry"), serde_json::json!({ "kind": "shared", "reason": "listed" }));
    assert_eq!(library("zlib"), serde_json::json!({ "kind": "shared", "reason": "own" }));
}

/// `core` is itself a shared library, with a program and tests. It needs
/// `zlib`, which has code, and `headers`, which has none; the tests switch
/// on another feature of `headers` through `mock`, so they get a `core` of
/// their own.
fn shared_root() -> Project {
    let p = project()
        .file(
            "Fracht.toml",
            "[package]\nname = \"core\"\nversion = \"1.4.0\"\ncxx-std = \"17\"\n\
             library = \"shared\"\n\n\
             [dependencies]\nzlib = { path = \"../zlib\" }\nheaders = { path = \"../headers\" }\n\n\
             [dev-dependencies]\ngoogletest = \"1\"\nmock = { path = \"../mock\" }\n",
        )
        .file("include/core/core.hpp", "#pragma once\n")
        .file("src/core.cpp", "#include \"core/core.hpp\"\n")
        .file("src/main.cpp", "int main() {}\n")
        .file("tests/core_test.cpp", "int main() {}\n")
        .build();
    library(&p, "zlib", "");
    p.write(
        "../headers/Fracht.toml",
        "[package]\nname = \"headers\"\nversion = \"1.0.0\"\n\n\
         [features]\nsmall = []\n\n\
         [target.'cfg(feature = \"small\")'.exports]\ndefines = [\"HEADERS_SMALL\"]\n",
    );
    p.write("../headers/include/headers/headers.hpp", "#pragma once\n");
    p.write(
        "../mock/Fracht.toml",
        "[package]\nname = \"mock\"\nversion = \"1.0.0\"\n\n\
         [dependencies]\nheaders = { path = \"../headers\", features = [\"small\"] }\n",
    );
    p.write("../mock/include/mock/mock.hpp", "#pragma once\n");
    p
}

#[test]
fn a_shared_root_package_is_what_its_programs_and_its_tests_load() {
    let p = shared_root();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("run").toolchain(&gcc).assert().success().stderr_has("     Linking libcore.so.1");

    let lib = p.root().join("build/dev/lib");
    let lib = lib.display();
    let core = joined(&gcc.link_of("dev/lib/libcore.so.1"));
    assert!(
        core.starts_with("-shared -Wl,-soname,libcore.so.1 ")
            && core.ends_with(&format!(
                "obj/core/src/core.cpp.o {lib}/libzlib.a -Wl,--no-undefined -o {lib}/libcore.so.1"
            )),
        "{core}"
    );
    let program = joined(&gcc.link_of("bin/core"));
    assert!(
        program.ends_with(&format!(
            "obj/core/src/main.cpp.o {lib}/libcore.so.1 -Wl,-rpath,{lib} -o {}",
            p.root().join("build/dev/bin/core").display()
        )),
        "the program gets zlib only through libcore.so.1: {program}"
    );

    gcc.clear_invocations();
    p.fracht("test").toolchain(&gcc).assert().success();
    let test_lib = p.root().join("build/dev/test/lib");
    let test_lib = test_lib.display();
    let test_core = joined(&gcc.link_of("test/lib/libcore.so.1"));
    assert!(test_core.ends_with(&format!("-o {test_lib}/libcore.so.1")), "{test_core}");
    assert!(!test_core.contains("googletest"), "{test_core}");
    let tests = joined(&gcc.link_of("bin/core-tests"));
    assert!(
        tests.contains(&format!("obj/core/tests/core_test.cpp.o {test_lib}/libcore.so.1 ")),
        "{tests}"
    );
    assert!(tests.contains("/lib/libgoogletest.a"), "googletest stays an archive: {tests}");
    assert!(tests.contains(&format!("-Wl,-rpath,{test_lib} -o")), "{tests}");
    assert!(!tests.contains("libzlib") && !tests.contains(&format!("{lib}/libcore")), "{tests}");
    assert!(p.root().join("build/dev/lib/libcore.so.1").is_file());
    assert!(p.root().join("build/dev/test/lib/libcore.so.1").is_file());

    let metadata = p.fracht("metadata").assert().success().stdout_json();
    let file = if cfg!(target_os = "macos") { "libcore.1.dylib" } else { "libcore.so.1" };
    assert_eq!(
        metadata["package"]["library"]["path"],
        p.root().join("build/dev/lib").join(file).display().to_string(),
        "the library the programs load, not that of the tests"
    );
}
