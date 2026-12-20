//! `--target <triple>`: the cross compiler named after the triple, and a
//! build directory of its own below build/target/.

use fracht_testkit::fakecc::{self, Toolchain};
use fracht_testkit::{Project, package};

/// Invented, so that no compiler of the machine has these names.
const ARM: &str = "aarch64-fake-linux-gnu";
const MUSL: &str = "x86_64-fake-linux-musl";

fn app() -> Project {
    package("app").build()
}

fn cross(p: &Project, triple: &str) -> Toolchain {
    p.install(fakecc::gcc("13.2.0").cross(triple))
}

#[test]
fn compiler_is_found_by_the_triple_and_builds_into_its_own_directory() {
    let p = app();
    let arm = cross(&p, ARM);
    p.fracht(&format!("build --target {ARM}"))
        .on_path(&[&arm])
        .assert()
        .success()
        .stderr_has(&format!("Finished dev profile for {ARM} in [..]"));

    assert!(p.root().join(format!("build/target/{ARM}/dev/bin/app")).is_file());
    assert!(!p.root().join("build/dev").exists());
    let compile = arm.compilation_of("src/app.cpp");
    assert!(compile.program.ends_with(&format!("{ARM}-g++")), "{compile:?}");
    let archive = arm.invocations().into_iter().find(|call| call.has("rcs")).unwrap();
    assert_eq!(archive.program, format!("{ARM}-ar"));

    let database = p.read("build/compile_commands.json");
    assert!(database.contains(&format!("build/target/{ARM}/dev/obj/")), "{database}");
}

#[test]
fn names_are_tried_in_the_order_g_plus_plus_c_plus_plus_clang_plus_plus() {
    let p = app();
    let clang = p.install(fakecc::clang("18.1.0").cross(ARM));
    let generic = p.install(fakecc::gcc("12.3.0").cross(ARM).generic());
    let gxx = cross(&p, ARM);
    let build = |path: &[&Toolchain]| {
        p.fracht(&format!("build --target {ARM}")).on_path(path).assert().success();
    };

    build(&[&clang, &generic, &gxx]);
    assert_eq!(gxx.compiled_sources(), ["app.cpp", "main.cpp"]);
    assert!(generic.invocations().is_empty() && clang.invocations().is_empty());

    build(&[&clang, &generic]);
    let compile = generic.compilation_of("src/app.cpp");
    assert!(compile.program.ends_with(&format!("{ARM}-c++")), "{compile:?}");
    assert!(clang.invocations().is_empty());

    build(&[&clang]);
    let compile = clang.compilation_of("src/app.cpp");
    assert!(compile.program.ends_with(&format!("{ARM}-clang++")), "{compile:?}");
}

#[test]
fn missing_cross_compiler_names_what_was_looked_for() {
    let p = app();
    let native = p.install(fakecc::gcc("13.2.0"));
    p.fracht(&format!("build --target {ARM}"))
        .on_path(&[&native])
        .assert()
        .failure()
        .stderr_has(&format!("error: no C++ compiler for the target `{ARM}` found"))
        .stderr_has(&format!(
            "  looked for {ARM}-g++, {ARM}-c++ and {ARM}-clang++ in PATH; install a cross compiler \
             for it, put its directory into PATH, or set CXX to name the compiler directly"
        ));
    assert!(native.invocations().is_empty());
}

#[test]
fn compiler_named_by_cxx_must_build_for_the_target() {
    let p = app();
    let musl = cross(&p, MUSL);
    let spelled_otherwise = "x86_64-unknown-linux-musl";
    p.fracht(&format!("build --target {spelled_otherwise}")).toolchain(&musl).assert().success();
    assert!(p.root().join(format!("build/target/{spelled_otherwise}/dev/bin/app")).is_file());

    let native = p.install(fakecc::gcc("13.2.0"));
    p.fracht(&format!("build --target {ARM}"))
        .toolchain(&native)
        .on_path(&[&cross(&p, ARM)])
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: [..]/g++ builds for `x86_64-pc-linux-gnu`, not for the target `{ARM}`"
        ))
        .stderr_has(&format!(
            "  it reports `x86_64-pc-linux-gnu` for -dumpmachine, whose processor or operating \
             system differs; set CXX to a compiler for `{ARM}`, or unset it to look for {ARM}-g++ \
             in PATH"
        ));
    assert!(native.compilations().is_empty());
}

#[test]
fn compiler_found_by_name_must_build_for_the_target() {
    let p = app();
    let misnamed = p.install(fakecc::gcc("13.2.0").cross(ARM).target("x86_64-pc-linux-gnu"));
    p.fracht(&format!("build --target {ARM}"))
        .on_path(&[&misnamed])
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: [..]/{ARM}-g++ builds for `x86_64-pc-linux-gnu`, not for the target `{ARM}`"
        ))
        .stderr_has("[..]; check that the compiler is installed under the right name");
}

#[test]
fn targets_side_by_side_share_no_output() {
    let p = app();
    let native = p.install(fakecc::gcc("13.2.0"));
    let (arm, musl) = (cross(&p, ARM), cross(&p, MUSL));
    let all = [&native, &arm, &musl];
    p.fracht("test").toolchain(&native).assert().success();
    for (triple, toolchain) in [(ARM, &arm), (MUSL, &musl)] {
        p.fracht(&format!("test --target {triple}")).on_path(&[toolchain]).assert().success();
        p.fracht(&format!("build --release --target {triple}"))
            .on_path(&[toolchain])
            .assert()
            .success();
    }

    for dir in
        ["build/dev", &format!("build/target/{ARM}/dev"), &format!("build/target/{MUSL}/dev")]
    {
        let dir = p.root().join(dir);
        assert!(dir.join("bin/app").is_file() && dir.join("bin/app-tests").is_file(), "{dir:?}");
        let deps: Vec<_> = std::fs::read_dir(dir.join("deps")).unwrap().collect();
        assert_eq!(deps.len(), 1, "googletest in {dir:?}");
    }
    for triple in [ARM, MUSL] {
        assert!(p.root().join(format!("build/target/{triple}/release/bin/app")).is_file());
    }
    let objects_of = |toolchain: &Toolchain| -> Vec<String> {
        let outputs = toolchain.compilations().into_iter();
        outputs.filter_map(|call| call.value_of("-o").map(str::to_owned)).collect()
    };
    assert!(objects_of(&arm).iter().all(|object| object.contains(&format!("/target/{ARM}/"))));
    assert!(objects_of(&musl).iter().all(|object| object.contains(&format!("/target/{MUSL}/"))));
    assert!(objects_of(&native).iter().all(|object| !object.contains("/target/")));

    // Building one target again finds its output untouched by the others.
    all.iter().for_each(|toolchain| toolchain.clear_invocations());
    p.fracht(&format!("test --target {ARM}"))
        .on_path(&[&arm])
        .assert()
        .success()
        .stderr_lacks("Compiling");
    p.fracht("test").toolchain(&native).assert().success().stderr_lacks("Compiling");
    assert!(arm.compilations().is_empty() && native.compilations().is_empty());

    p.fracht("clean").assert().success().stderr_has("Removed [..]build");
    assert!(!p.root().join("build").exists());
}

#[test]
fn clean_removes_the_targets_and_keeps_what_fracht_did_not_write() {
    let p = app();
    let arm = cross(&p, ARM);
    p.fracht(&format!("build --target {ARM}")).on_path(&[&arm]).assert().success();
    p.write("build/cmake/CMakeLists.txt", "project(own)\n");
    p.fracht("clean").assert().success().stderr_has(
        "Removed the build output in [..]build; kept cmake, which fracht did not write",
    );
    assert!(!p.root().join("build/target").exists());
}

#[test]
fn target_tables_follow_the_target() {
    let p = package("app")
        .file(
            "Fracht.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
             [target.'cfg(arch = \"aarch64\")'.build]\ndefines = [\"ON_ARM\"]\n\n\
             [target.'cfg(arch = \"x86_64\")'.build]\ndefines = [\"ON_X86_64\"]\n",
        )
        .build();
    let native = p.install(fakecc::gcc("13.2.0"));
    let arm = cross(&p, ARM);
    p.fracht("build").toolchain(&native).assert().success();
    p.fracht(&format!("build --target {ARM}")).on_path(&[&arm]).assert().success();

    let native_compile = native.compilation_of("src/app.cpp");
    assert!(native_compile.has("-DON_X86_64") && !native_compile.has("-DON_ARM"));
    let arm_compile = arm.compilation_of("src/app.cpp");
    assert!(arm_compile.has("-DON_ARM") && !arm_compile.has("-DON_X86_64"));
}

#[test]
fn program_this_machine_cannot_execute_is_named_as_built_for_the_target() {
    let p = app();
    let arm = p.install(fakecc::gcc("13.2.0").cross(ARM).foreign());
    let program = format!("build/target/{ARM}/dev/bin/app");
    p.fracht(&format!("run --target {ARM}"))
        .on_path(&[&arm])
        .assert()
        .failure()
        .stderr_has(&format!("Running {program}"))
        .stderr_has(&format!("error: [..]/{program}[..]"))
        .stderr_has(&format!(
            "  it was built for {ARM} and cannot run on this machine; \
             copy it to a machine of that target and run it there"
        ));
    p.fracht(&format!("test --target {ARM}"))
        .on_path(&[&arm])
        .assert()
        .failure()
        .stderr_has(&format!("  it was built for {ARM} and cannot run on this machine; [..]"));
}

#[test]
fn doctor_shows_the_cross_compiler() {
    let p = app();
    let arm = cross(&p, ARM);
    p.fracht(&format!("doctor --target {ARM}"))
        .on_path(&[&arm])
        .assert()
        .stdout_has(&format!("[..]{ARM}-g++[..]"))
        .stdout_has(&format!("  target [..]{ARM}"));
}

#[test]
fn target_must_be_a_plain_triple() {
    let p = app();
    p.fracht("build --target ../x")
        .assert()
        .failure()
        .stderr_has("[..]`../x` is not a target triple: it may contain only letters, digits, [..]");
}

#[test]
fn compiler_must_build_for_the_c_library_the_target_names() {
    let p = app();
    let glibc = p.install(fakecc::gcc("13.2.0"));
    let alpine = p.install(fakecc::gcc("13.2.0").target("x86_64-alpine-linux-musl"));
    let musl_target = "x86_64-linux-musl";
    p.fracht(&format!("build --target {musl_target}"))
        .toolchain(&glibc)
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: [..]/g++ builds for `x86_64-pc-linux-gnu`, not for the target `{musl_target}`"
        ))
        .stderr_has(&format!(
            "  it reports `x86_64-pc-linux-gnu` for -dumpmachine, which builds for glibc, while \
             `{musl_target}` names musl; set CXX to a compiler for `{musl_target}`, [..]"
        ));
    assert!(glibc.compilations().is_empty());

    p.fracht(&format!("build --target {musl_target}")).toolchain(&alpine).assert().success();
    assert!(p.root().join(format!("build/target/{musl_target}/dev/bin/app")).is_file());
    p.fracht("build --target x86_64-linux-gnu").toolchain(&glibc).assert().success();
}

#[test]
fn c_compiler_standing_in_must_build_for_the_c_library_of_the_target() {
    let p = fracht_testkit::project()
        .file("Fracht.toml", "[package]\nname = \"cj\"\nversion = \"0.1.0\"\nc-std = \"11\"\n")
        .file("src/main.c", "int main(void) { return 0; }\n")
        .file("include/.keep", "")
        .file("tests/.keep", "")
        .build();
    let glibc = p.install(fakecc::gcc("13.2.0"));
    std::fs::remove_file(glibc.cxx()).unwrap();
    p.fracht(&format!("build --target {MUSL}"))
        .on_path_only(&[&glibc])
        .env("CC", glibc.cc())
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: [..]/gcc builds for `x86_64-pc-linux-gnu`, not for the target `{MUSL}`"
        ))
        .stderr_has(&format!(
            "  it reports `x86_64-pc-linux-gnu` for -dumpmachine, which builds for glibc, while \
             `{MUSL}` names musl; set CC to a compiler for `{MUSL}`, or unset it to look for \
             {MUSL}-gcc in PATH"
        ));
}
