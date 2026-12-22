//! `[system-dependencies]`: libraries already on the machine, found through
//! their pkg-config files, on the command lines of the package and of
//! everything that depends on it.

use fracht_testkit::fakecc::{self, Invocation};
use fracht_testkit::{Project, project, registry};

const PACKAGE: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n";

fn joined(call: &Invocation) -> String {
    call.args.join(" ")
}

/// A package in the fixed layout with `tables` in its manifest.
fn app(tables: &str) -> Project {
    project()
        .file("Fracht.toml", &format!("{PACKAGE}{tables}"))
        .file("include/app/app.hpp", "#pragma once\n")
        .file("src/app.cpp", "#include \"app/app.hpp\"\n")
        .file("src/main.cpp", "int main() {}\n")
        .file("tests/app_test.cpp", "int main() {}\n")
        .build()
}

/// The directory of the machine's libraries in the sandbox: `sys/` beside the project.
fn sys(p: &Project) -> String {
    p.root().with_file_name("sys").display().to_string()
}

/// `png` requires `zlib`; both are shared libraries in directories of their own.
/// The files carry what generators write: quotes, run paths, the compiler's
/// own include directory, a standard.
fn install_png_and_zlib(p: &Project) {
    p.write(
        "../sys/pc/png.pc",
        "prefix=${pcfiledir}/../png\nlibdir=${prefix}/lib\n\
         Name: png\nVersion: 1.6.43\n\
         Cflags: -I\"${prefix}/include\" -I/usr/include -std=c++98 -DPNG_SHARED\n\
         Libs: -L\"${libdir}\" -lpng -Wl,-rpath,\"${libdir}\"\nRequires: zlib >= 1.2\n",
    );
    p.write(
        "../sys/pc/zlib.pc",
        "prefix=${pcfiledir}/../z\nName: zlib\nVersion: 1.3.1\n\
         Cflags: -I${prefix}/include\nLibs: -L${prefix}/lib -lz -Wl,-rpath=/old/run/path\n",
    );
    p.write("../sys/png/lib/libpng.so", "");
    p.write("../sys/z/lib/libz.so", "");
}

/// Searches `sys/pc` and nothing of the machine.
fn isolated(p: &Project, command: &str) -> fracht_testkit::Cmd {
    p.fracht(command).env("PKG_CONFIG_PATH", format!("{}/pc", sys(p))).env("PKG_CONFIG_LIBDIR", "")
}

#[test]
fn compile_and_link_lines_carry_the_flags_in_dependency_order_with_fracht_s_run_paths() {
    let p = app("[system-dependencies]\npng = \">=1.6\"\n");
    install_png_and_zlib(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    isolated(&p, "test").toolchain(&gcc).assert().success();
    isolated(&p, "build").toolchain(&gcc).assert().success();

    let sys = sys(&p);
    let (png, z) = (format!("{sys}/pc/../png"), format!("{sys}/pc/../z"));
    for source in ["src/app.cpp", "src/main.cpp", "tests/app_test.cpp"] {
        let compile = joined(&gcc.compilation_of(source));
        let expected = format!("-isystem {png}/include -isystem {z}/include -DPNG_SHARED ");
        assert!(compile.contains(&expected), "{compile}");
        assert!(
            !compile.contains("/usr/include"),
            "the compiler's own directory stays its own: {compile}"
        );
        assert!(!compile.contains("c++98"), "the package decides its standard: {compile}");
    }
    let bin = p.root().join("build/dev/bin").display().to_string();
    for program in ["bin/app", "bin/app-tests"] {
        let link = joined(&gcc.link_of(program));
        let expected = format!(
            "libapp.a -L{png}/lib -L{z}/lib -lpng -lz -Wl,-rpath,{png}/lib -Wl,-rpath,{z}/lib -o {bin}/"
        );
        assert!(link.contains(&expected), "{link}");
        assert!(!link.contains("/old/run/path") && !link.contains("rpath="), "{link}");
    }
}

#[test]
fn a_changed_pc_file_rebuilds_what_it_affects() {
    let p = app("[system-dependencies]\nzlib = \"1\"\n");
    install_png_and_zlib(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    isolated(&p, "build").toolchain(&gcc).assert().success();
    gcc.clear_invocations();
    isolated(&p, "build").toolchain(&gcc).assert().success();
    assert!(gcc.compilations().is_empty(), "nothing changed");

    let pc = format!("{}/pc/zlib.pc", sys(&p));
    let text = std::fs::read_to_string(&pc).unwrap().replace("Cflags: ", "Cflags: -DZ_NEW ");
    std::fs::write(&pc, text).unwrap();
    isolated(&p, "build").toolchain(&gcc).assert().success();
    assert!(joined(&gcc.compilation_of("src/app.cpp")).contains("-DZ_NEW"));
    assert!(!gcc.link_of("bin/app").args.is_empty());
}

#[test]
fn the_first_alternative_found_is_used() {
    let p = app("[system-dependencies]\n\
         boost-filesystem = { version = \">=1.80\", pkg-config = [\"boost-filesystem\", \"boost_filesystem\"] }\n");
    p.write("../sys/pc/boost_filesystem.pc", "Version: 1.86.0\nLibs: -lboost_filesystem\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    isolated(&p, "build").toolchain(&gcc).assert().success();
    assert!(gcc.link_of("bin/app").has("-lboost_filesystem"));
}

#[test]
fn what_is_missing_or_does_not_fit_stops_the_build_before_compiling() {
    let gcc_for = |p: &Project| p.install(fakecc::gcc("13.2.0"));

    let p = app("[system-dependencies]\nzlib = \">=1.4\"\n");
    install_png_and_zlib(&p);
    let gcc = gcc_for(&p);
    isolated(&p, "build").toolchain(&gcc).assert().failure().stderr_has(
        "error: system dependency `zlib` of package `app` needs version >=1.4, \
         but [..]/sys/pc/zlib.pc has version 1.3.1",
    );
    assert!(gcc.compilations().is_empty());

    let p = app("[system-dependencies]\nuuid = \"*\"\n");
    let gcc = gcc_for(&p);
    let sys = sys(&p);
    isolated(&p, "run")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: system dependency `uuid` of package `app` was not found")
        .stderr_has("  looked for uuid.pc in:")
        .stderr_has(&format!("    {sys}/pc"))
        .stderr_has("  install the development package of the library, which has uuid.pc, or add the directory of uuid.pc to PKG_CONFIG_PATH");
    assert!(gcc.compilations().is_empty());

    let p = app("[system-dependencies]\nwidgets = \"6\"\nloop = \"*\"\n");
    p.write("../sys/pc/widgets.pc", "Version: 6.5\nRequires: gui\n");
    p.write("../sys/pc/gui.pc", "Version: 6.5\nRequires: core\n");
    p.write("../sys/pc/loop.pc", "Requires: loop2\n");
    p.write("../sys/pc/loop2.pc", "Requires: loop\n");
    let gcc = gcc_for(&p);
    isolated(&p, "build").toolchain(&gcc).assert().failure().stderr_has(
        "error: the .pc files of system dependency `loop` of package `app` require each other \
         in a circle: loop -> loop2 -> loop",
    );
    p.write("Fracht.toml", &format!("{PACKAGE}[system-dependencies]\nwidgets = \"6\"\n"));
    isolated(&p, "build").toolchain(&gcc).assert().failure().stderr_has(
        "error: `core` was not found, which system dependency `widgets` of package `app` requires: \
         widgets -> gui -> core (named in [..]/sys/pc/gui.pc)",
    );
    assert!(gcc.compilations().is_empty());
}

#[test]
fn conditions_and_features_choose_system_dependencies() {
    let p = app("[features]\ngui = []\n\n\
         [target.'cfg(windows)'.system-dependencies]\nnowhere = \"*\"\n\n\
         [target.'cfg(os = \"linux\")'.system-dependencies]\nzlib = \"1\"\n\n\
         [target.'cfg(feature = \"gui\")'.system-dependencies]\npng = \"1\"\n");
    install_png_and_zlib(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    isolated(&p, "build").toolchain(&gcc).assert().success();
    let link = joined(&gcc.link_of("bin/app"));
    assert!(link.contains(" -lz -Wl,-rpath,") && !link.contains("-lpng"), "{link}");

    gcc.clear_invocations();
    isolated(&p, "build --features gui").toolchain(&gcc).assert().success();
    let link = joined(&gcc.link_of("bin/app"));
    assert!(link.contains(" -lpng -lz "), "{link}");
}

#[test]
fn a_dependency_s_system_dependency_reaches_the_root() {
    let p = app("[dependencies]\nlow = { path = \"../low\" }\n");
    p.write(
        "../low/Fracht.toml",
        "[package]\nname = \"low\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
         [system-dependencies]\nzlib = \"1\"\n",
    );
    p.write("../low/include/low/low.hpp", "#pragma once\n");
    p.write("../low/src/low.cpp", "#include \"low/low.hpp\"\n");
    install_png_and_zlib(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    isolated(&p, "build").toolchain(&gcc).assert().success();

    let z = format!("{}/pc/../z", sys(&p));
    assert!(
        joined(&gcc.compilation_of("low/src/low.cpp")).contains(&format!("-isystem {z}/include"))
    );
    assert!(joined(&gcc.compilation_of("src/app.cpp")).contains(&format!("-isystem {z}/include")));
    let link = joined(&gcc.link_of("bin/app"));
    assert!(link.contains(&format!("liblow.a -L{z}/lib -lz -Wl,-rpath,{z}/lib -o ")), "{link}");
}

#[test]
fn a_published_package_with_system_dependencies_works_as_a_dependency() {
    let p = app("[dependencies]\nzwrap = \"1\"\n");
    registry()
        .package("zwrap", "1.0.0")
        .manifest_tables("[system-dependencies]\nzlib = \">=1.2\"\n")
        .publish(&p);
    install_png_and_zlib(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    isolated(&p, "build").toolchain(&gcc).assert().success();
    let link = joined(&gcc.link_of("bin/app"));
    assert!(link.contains(" -lz -Wl,-rpath,"), "{link}");
    assert!(!p.read("Fracht.lock").contains("zlib"), "the machine's libraries are not locked");
}

#[test]
fn a_cmake_build_searches_what_fracht_found() {
    let p = app("[dependencies]\ngreet = { path = \"../greet\" }\n");
    p.write(
        "../greet/Fracht.toml",
        "[package]\nname = \"greet\"\nversion = \"1.2.0\"\ncxx-std = \"11\"\n\n\
         [build]\nsystem = \"cmake\"\n\n[exports]\nlibs = [\"greet\"]\n\n\
         [system-dependencies]\nzlib = \"1\"\n",
    );
    p.write("../greet/CMakeLists.txt", "project(greet CXX)\n# installs: lib/libgreet.a\n");
    install_png_and_zlib(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    isolated(&p, "build").toolchain(&gcc).cmake(&cmake).assert().success();

    let sys = sys(&p);
    let toolchain = p.read("build/dev/cmake/greet/toolchain.cmake");
    assert!(
        toolchain.contains(&format!("set(ENV{{PKG_CONFIG_PATH}} \"{sys}/pc\")")),
        "{toolchain}"
    );
    assert!(
        toolchain.contains(&format!("{sys}/pc/../z\")")),
        "the prefix is searched: {toolchain}"
    );
    let link = joined(&gcc.link_of("bin/app"));
    assert!(link.contains("libgreet.a -L") && link.contains(" -lz "), "{link}");
}

#[test]
fn doctor_and_metadata_show_what_was_found() {
    let p = app("[system-dependencies]\nzlib = \">=1.2\"\nuuid = \"*\"\n");
    install_png_and_zlib(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let sys = sys(&p);
    isolated(&p, "doctor")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stdout_has(&format!("  system   zlib >=1.2: found 1.3.1 at {sys}/pc/zlib.pc"))
        .stdout_has("  system   uuid *: not usable; see Problems")
        .stdout_has("  system dependency `uuid` of package `app` was not found");

    let metadata = isolated(&p, "metadata").assert().success();
    let json = metadata.stdout_json();
    let listed = &json["system-dependencies"];
    assert_eq!(listed[0]["name"], "uuid");
    assert!(listed[0]["problem"].as_str().unwrap().contains("was not found"));
    assert_eq!(listed[1]["found"]["version"], "1.3.1");
    assert_eq!(listed[1]["found"]["file"], format!("{sys}/pc/zlib.pc"));
    assert_eq!(listed[1]["pkg-config"], serde_json::json!(["zlib"]));
}

#[test]
fn a_pc_file_that_expands_without_end_or_is_too_large_is_refused_at_once() {
    let p = app("[system-dependencies]\nbomb = \"*\"\n");
    let mut doubling = "v0=xxxxxxxx\n".to_owned();
    for n in 1..26 {
        doubling.push_str(&format!("v{n}=${{v{}}}${{v{}}}\n", n - 1, n - 1));
    }
    doubling.push_str("Name: bomb\nVersion: 1\nCflags: ${v25}\n");
    p.write("../sys/pc/bomb.pc", &doubling);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let started = std::time::Instant::now();
    isolated(&p, "build").toolchain(&gcc).assert().failure().stderr_has(&format!(
        "error: {}/pc/bomb.pc, line 15: variable `v14` would be longer than 64 KiB once its \
         variables are expanded, the most fracht accepts; correct the file",
        sys(&p)
    ));
    assert!(started.elapsed() < std::time::Duration::from_secs(20), "{:?}", started.elapsed());

    p.write("../sys/pc/bomb.pc", &format!("Name: bomb\n{}", "# padding\n".repeat(30_000)));
    isolated(&p, "build").toolchain(&gcc).assert().failure().stderr_has(&format!(
        "error: cannot read {}/pc/bomb.pc: it is larger than 256 KiB, the most fracht reads of a \
         .pc file; check that it is the file meant, and make it smaller",
        sys(&p)
    ));
}
