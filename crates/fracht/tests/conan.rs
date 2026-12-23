//! `[conan]`: fracht runs `conan install` when what it reads has changed,
//! searches the `.pc` files it generated first, and starts programs and
//! test programs with the run environment it generated, which /bin/sh reads.

use fracht_testkit::fakecc::{self, Conan, Invocation, SHOWN_VARIABLES, Toolchain};
use fracht_testkit::{Cmd, Project, machine, project};

const PACKAGE: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n";
const CONAN_1: &str = "1.66.0";
const CONAN_2: &str = "2.35.0";

fn joined(call: &Invocation) -> String {
    call.args.join(" ")
}

/// A package with `[conan]` and `tables`, whose conanfile requires zlib.
fn app(tables: &str, conanfile: &str) -> Project {
    project()
        .file("Fracht.toml", &format!("{PACKAGE}{tables}"))
        .file("conanfile.txt", conanfile)
        .file("include/app/app.hpp", "#pragma once\n")
        .file("src/main.cpp", "int main() {}\n")
        .file("tests/app_test.cpp", "int main() {}\n")
        .build()
}

const WITH_ZLIB: &str = "[conan]\nconanfile = \"conanfile.txt\"\n\n\
                         [system-dependencies]\nzlib = \">=1.3\"\n";
const ZLIB: &str = "[requires]\nzlib/1.3.1\n";

/// Searches nothing of the machine besides what Conan generated.
fn isolated(p: &Project, command: &str, gcc: &Toolchain, conan: &Conan) -> Cmd {
    p.fracht(command)
        .toolchain(gcc)
        .conan(conan)
        .env("PKG_CONFIG_PATH", "")
        .env("PKG_CONFIG_LIBDIR", "")
}

#[test]
fn each_major_version_gets_its_command_line_and_its_files_are_used() {
    for (version, output_option, generators, profile) in [
        (
            CONAN_1,
            "-if {out} -of {out}",
            "-g pkg_config -g virtualenv -g VirtualRunEnv -g VirtualBuildEnv",
            "-pr gcc11",
        ),
        (
            CONAN_2,
            "-of {out}",
            "-g PkgConfigDeps -g VirtualRunEnv -g VirtualBuildEnv",
            "-pr:h gcc11 -pr:b gcc11",
        ),
    ] {
        let tables = "[conan]\nconanfile = \"conanfile.txt\"\nprofile = \"gcc11\"\n\n\
                      [system-dependencies]\nzlib = \">=1.3\"\n";
        let p = app(tables, ZLIB);
        let gcc = p.install(fakecc::gcc("13.2.0"));
        let conan = p.install_conan(fakecc::conan(version));
        let built = isolated(&p, "build", &gcc, &conan)
            .assert()
            .success()
            .stderr_has(&format!("Installing conanfile.txt with profile gcc11 (Conan {version})"))
            .stderr_has("Install finished successfully");
        assert!(!built.stdout().contains("Install finished"), "Conan's output goes to stderr");

        let installs = conan.installs();
        assert_eq!(installs.len(), 1, "{version}");
        let out = p.root().join("build/conan");
        assert_eq!(
            joined(&installs[0]),
            format!(
                "install conanfile.txt {} {generators} {profile}",
                output_option.replace("{out}", &out.display().to_string())
            )
        );
        assert_eq!(installs[0].cwd, p.root());

        let zlib = conan.package_dir("zlib").display().to_string();
        let compile = joined(&gcc.compilation_of("src/main.cpp"));
        assert!(compile.contains(&format!("-isystem {zlib}/include")), "{compile}");
        let link = joined(&gcc.link_of("bin/app"));
        assert!(link.contains(&format!("-L{zlib}/lib -lzlib -Wl,-rpath,{zlib}/lib -o ")), "{link}");
    }
}

#[test]
fn conan_runs_again_only_when_what_it_reads_changes() {
    if !machine::shell() {
        return;
    }
    let p = app(WITH_ZLIB, ZLIB);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    isolated(&p, "build", &gcc, &conan).assert().success();
    assert_eq!(conan.installs().len(), 1);

    conan.clear_invocations();
    isolated(&p, "build", &gcc, &conan).assert().success();
    isolated(&p, "test", &gcc, &conan).assert().success();
    isolated(&p, "build --release", &gcc, &conan).assert().success();
    assert_eq!(conan.calls(), 0, "Conan is not started when nothing changed");

    p.write("conanfile.txt", ZLIB);
    isolated(&p, "build", &gcc, &conan).assert().success();
    assert_eq!(conan.calls(), 0, "Conan is not started when only the modification time changed");

    let changes = [
        ("conanfile.txt", "[requires]\nzlib/1.3.1\n\n"),
        ("conan.lock", "{}\n"),
        ("../home/.conan2/profiles/default", "[settings]\nos=Linux\n"),
        ("../home/.conan2/profiles/default", "[settings]\nos=Macos\n"),
    ];
    for (what, contents) in changes {
        p.write(what, contents);
        conan.clear_invocations();
        isolated(&p, "build", &gcc, &conan).assert().success();
        assert_eq!(conan.installs().len(), 1, "after a change of {what}");
    }

    p.write(
        "Fracht.toml",
        &format!(
            "{PACKAGE}{}",
            WITH_ZLIB.replace("\"conanfile.txt\"\n", "\"conanfile.txt\"\nprofile = \"gcc11\"\n")
        ),
    );
    conan.clear_invocations();
    isolated(&p, "build", &gcc, &conan).assert().success();
    assert!(joined(&conan.installs()[0]).ends_with(" -pr:h gcc11 -pr:b gcc11"));
    p.write("gcc11", "[settings]\ncompiler.version=11\n");
    conan.clear_invocations();
    isolated(&p, "build", &gcc, &conan).assert().success();
    assert_eq!(conan.installs().len(), 1, "a profile file of that name appeared in the package");

    p.fracht("clean").assert().success();
    conan.clear_invocations();
    isolated(&p, "build", &gcc, &conan).assert().success();
    assert_eq!(conan.installs().len(), 1, "fracht clean removes the install");
}

#[test]
fn a_failing_install_shows_conan_s_message_and_the_command_and_compiles_nothing() {
    let p = app(
        WITH_ZLIB,
        "[requires]\nzlib/1.3.1\n# fails: Missing prebuilt package for 'zlib/1.3.1'\n",
    );
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    let out = p.root().join("build/conan");
    isolated(&p, "build", &gcc, &conan)
        .assert()
        .failure()
        .stderr_has("ERROR: Missing prebuilt package for 'zlib/1.3.1'")
        .stderr_has("error: conan install failed (exit status: 1); its messages are above")
        .stderr_has(&format!(
            "  the command was, in {}: {} install conanfile.txt -of {} -g PkgConfigDeps -g VirtualRunEnv -g VirtualBuildEnv",
            p.root().display(),
            conan.program().display(),
            out.display()
        ))
        .stderr_has("  if Conan names a missing binary, build it once with that command and `--build=missing`; Conan keeps it in its cache");
    assert!(gcc.compilations().is_empty());

    conan.clear_invocations();
    isolated(&p, "build", &gcc, &conan).assert().failure();
    assert_eq!(conan.installs().len(), 1, "a failed install is tried again");
}

#[test]
fn conan_must_be_there_be_known_and_have_a_conanfile() {
    let p = app(WITH_ZLIB, ZLIB);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let empty = p.root().with_file_name("empty");
    std::fs::create_dir_all(&empty).unwrap();
    p.fracht("build")
        .toolchain(&gcc)
        .env("PATH", &empty)
        .assert()
        .failure()
        .stderr_has("error: package `app` has [conan], but conan not found")
        .stderr_has("  looked for `conan` in PATH; set CONAN to point to it");

    p.fracht("build")
        .toolchain(&gcc)
        .env("CONAN", "/nonexistent")
        .assert()
        .failure()
        .stderr_has("error: package `app` has [conan], but CONAN is set to `/nonexistent`, which does not exist")
        .stderr_has("  set CONAN to a program that exists, or unset it to use the one in PATH");

    let future = p.install_conan(fakecc::conan("3.0.0"));
    isolated(&p, "build", &gcc, &future)
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: {} is Conan 3.0.0, which fracht cannot drive",
            future.program().display()
        ))
        .stderr_has("  fracht drives Conan 1.x and 2.x; install one of them, or set CONAN to one");
    assert!(future.installs().is_empty());

    let conan = p.install_conan(fakecc::conan(CONAN_2));
    p.write(
        "Fracht.toml",
        &format!("{PACKAGE}{}", WITH_ZLIB.replace("conanfile.txt", "deps/conanfile.py")),
    );
    isolated(&p, "build", &gcc, &conan)
        .assert()
        .failure()
        .stderr_has("error: `conanfile` under [conan] is `deps/conanfile.py`, which does not exist")
        .stderr_has(&format!(
            "  looked for {}; create it, or correct the path, which is relative to the package root",
            p.root().join("deps/conanfile.py").display()
        ));
}

#[test]
fn a_version_requirement_on_conan_is_checked_when_conan_runs() {
    let p = app(&format!("{WITH_ZLIB}\n[tools]\nconan = \">=2\"\n"), ZLIB);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let old = p.install_conan(fakecc::conan(CONAN_1));
    isolated(&p, "build", &gcc, &old)
        .assert()
        .failure()
        .stderr_has("error: package `app` has [conan], but conan 1.66.0 does not satisfy the requirement `>=2` in Fracht.toml");
    assert!(old.installs().is_empty());
    let new = p.install_conan(fakecc::conan(CONAN_2));
    isolated(&p, "build", &gcc, &new).assert().success();
    new.clear_invocations();
    isolated(&p, "build", &gcc, &new).assert().success();
    assert_eq!(new.calls(), 0, "a current install needs no version check");
}

#[test]
fn conan_s_files_come_before_pkg_config_path() {
    let p = app(WITH_ZLIB, ZLIB);
    p.write("../other/zlib.pc", "Name: zlib\nVersion: 1.2.11\nLibs: -L/other/lib -lz\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    let other = p.root().with_file_name("other");
    isolated(&p, "build", &gcc, &conan).env("PKG_CONFIG_PATH", &other).assert().success();
    let link = joined(&gcc.link_of("bin/app"));
    assert!(link.contains(" -lzlib ") && !link.contains("/other/lib"), "{link}");
}

#[test]
fn a_layout_moves_the_generated_files_of_conan_2() {
    if !machine::shell() {
        return;
    }
    let p = app(
        WITH_ZLIB,
        "[requires]\nzlib/1.3.1\n# layout: build/Release/generators\n# runenv: OUR_MODULE_PATH=/opt/modules\n",
    );
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    isolated(&p, "run", &gcc, &conan)
        .env(SHOWN_VARIABLES, "OUR_MODULE_PATH")
        .assert()
        .success()
        .stdout_has("fake program sees OUR_MODULE_PATH=/opt/modules");
}

#[test]
fn programs_and_tests_get_the_run_environment_and_the_build_does_not_need_it() {
    if !machine::shell() {
        return;
    }
    let conanfile = "[requires]\nzlib/1.3.1\n\
                     # runenv: OUR_MODULE_PATH=/opt/modules\n# env: OUR_OLD_PATH=/opt/old\n";
    for (version, old_style) in [(CONAN_1, "/opt/old"), (CONAN_2, "<unset>")] {
        let p = app(WITH_ZLIB, conanfile);
        let gcc = p.install(fakecc::gcc("13.2.0"));
        let conan = p.install_conan(fakecc::conan(version));
        let lib = conan.package_dir("zlib").join("lib").display().to_string();
        let shown = "OUR_MODULE_PATH,OUR_OLD_PATH,LD_LIBRARY_PATH";
        for command in ["run", "test"] {
            isolated(&p, command, &gcc, &conan)
                .env(SHOWN_VARIABLES, shown)
                .env("LD_LIBRARY_PATH", "/mine")
                .assert()
                .success()
                .stdout_has("fake program sees OUR_MODULE_PATH=/opt/modules")
                .stdout_has(&format!("fake program sees OUR_OLD_PATH={old_style}"))
                .stdout_has(&format!("fake program sees LD_LIBRARY_PATH={lib}:/mine"));
        }
    }
}

#[test]
fn empty_entries_of_search_paths_are_dropped_and_an_empty_new_one_is_not_set() {
    if !machine::shell() {
        return;
    }
    let conanfile = "[requires]\nzlib/1.3.1\n\
                     # runenv: DYLD_FRAMEWORK_PATH=:\n# runenv: PATH=:$PATH:\n";
    let p = app(WITH_ZLIB, conanfile);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_1));
    let lib = conan.package_dir("zlib").join("lib").display().to_string();
    let unset = |cmd: Cmd| cmd.env_remove("LD_LIBRARY_PATH").env_remove("DYLD_FRAMEWORK_PATH");
    unset(isolated(&p, "run", &gcc, &conan))
        .env(SHOWN_VARIABLES, "LD_LIBRARY_PATH,DYLD_FRAMEWORK_PATH")
        .assert()
        .success()
        .stdout_has(&format!("fake program sees LD_LIBRARY_PATH={lib}"))
        .stdout_lacks(&format!("{lib}:"))
        .stdout_has("fake program sees DYLD_FRAMEWORK_PATH=<unset>");

    let json = unset(isolated(&p, "metadata", &gcc, &conan)).assert().success().stdout_json();
    let environment = &json["run-environment"];
    assert_eq!(environment["LD_LIBRARY_PATH"], lib.as_str());
    assert!(environment.get("DYLD_FRAMEWORK_PATH").is_none(), "{environment}");
    assert!(environment.get("PATH").is_none(), "{environment}");
}

#[test]
fn offline_runs_no_conan_and_fetch_does() {
    let p = app(WITH_ZLIB, ZLIB);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    isolated(&p, "build --offline", &gcc, &conan)
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: Conan has installed nothing in {} yet, and --offline runs nothing that may download",
            p.root().join("build/conan").display()
        ))
        .stderr_has("  run `fracht fetch`, or the command without --offline, where the network is available");
    assert!(conan.installs().is_empty());

    isolated(&p, "build", &gcc, &conan).env("FRACHT_OFFLINE", "1").assert().failure();
    assert!(conan.installs().is_empty());
    isolated(&p, "fetch", &gcc, &conan).assert().success();
    assert_eq!(conan.installs().len(), 1);
    isolated(&p, "build --offline", &gcc, &conan).assert().success();
    assert_eq!(conan.installs().len(), 1);

    p.write("conanfile.txt", "[requires]\nzlib/1.3.1\n\n");
    isolated(&p, "build --offline", &gcc, &conan)
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: what Conan installed in {} is out of date, and --offline runs nothing that may download",
            p.root().join("build/conan").display()
        ));
    assert_eq!(conan.installs().len(), 1);
}

#[test]
fn doctor_and_metadata_show_the_install_and_the_run_environment() {
    if !machine::shell() {
        return;
    }
    let p = app(WITH_ZLIB, "[requires]\nzlib/1.3.1\n# runenv: QT_PLUGIN_PATH=/qt/plugins\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    isolated(&p, "doctor", &gcc, &conan)
        .assert()
        .failure()
        .stdout_has(&format!(
            "  conan                     {CONAN_2}  {}",
            conan.program().display()
        ))
        .stdout_has(
            "  conan    conanfile.txt: not installed yet; `fracht build` runs conan install",
        )
        .stdout_has("  system dependency `zlib` of package `app` was not found");
    assert!(conan.installs().is_empty(), "doctor does not install");

    isolated(&p, "build", &gcc, &conan).assert().success();
    let out = p.root().join("build/conan");
    isolated(&p, "doctor", &gcc, &conan)
        .assert()
        .success()
        .stdout_has(&format!(
            "  conan    conanfile.txt: installed and current in {}",
            out.display()
        ))
        .stdout_has(&format!("  system   zlib >=1.3: found 1.3.1 at {}/zlib.pc", out.display()));

    let json = isolated(&p, "metadata", &gcc, &conan).assert().success().stdout_json();
    assert_eq!(json["run-environment"]["QT_PLUGIN_PATH"], "/qt/plugins");
    assert_eq!(json["system-dependencies"][0]["found"]["version"], "1.3.1");

    p.write("conanfile.txt", "[requires]\nzlib/1.3.1\n\n");
    isolated(&p, "doctor", &gcc, &conan).assert().success().stdout_has(
        "  conan    conanfile.txt: out of date; `fracht build` runs conan install again",
    );
}

#[test]
fn the_conan_table_of_a_path_dependency_is_noted_and_not_used() {
    let p = app("[dependencies]\nlow = { path = \"../low\" }\n", ZLIB);
    p.write(
        "../low/Fracht.toml",
        "[package]\nname = \"low\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
         [conan]\nconanfile = \"conanfile.txt\"\n",
    );
    p.write("../low/conanfile.txt", ZLIB);
    p.write("../low/include/low/low.hpp", "#pragma once\n");
    p.write("../low/src/low.cpp", "\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    isolated(&p, "build", &gcc, &conan)
        .assert()
        .success()
        .stderr_has("note: [conan] of package `low` is not used: only the [conan] of the package that a command runs in installs anything")
        .stderr_has("  have the [conan] of `app` install what `low` needs under [system-dependencies]");
    assert!(conan.installs().is_empty());
}

/// `fracht run` and a single test program take the place of fracht; with
/// several test programs, fracht starts each as a child. All get the variables.
#[cfg(unix)]
#[test]
fn the_run_environment_survives_the_hand_over_and_reaches_every_test_program() {
    if !machine::shell() {
        return;
    }
    let p = app(WITH_ZLIB, "[requires]\nzlib/1.3.1\n# runenv: OUR_MODULE_PATH=/opt/modules\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    let handed_over = format!("fake program was started by {}", std::process::id());
    for command in ["run", "test"] {
        isolated(&p, command, &gcc, &conan)
            .env(SHOWN_VARIABLES, "OUR_MODULE_PATH")
            .assert()
            .success()
            .stdout_has(&handed_over)
            .stdout_has("fake program sees OUR_MODULE_PATH=/opt/modules");
    }
    p.write("tests/more/more.cpp", "int main() {}\n");
    let more = "\n[[test]]\nname = \"more\"\nsources = [\"tests/more/**\"]\n";
    p.write("Fracht.toml", &(p.read("Fracht.toml") + more));
    let several = isolated(&p, "test", &gcc, &conan)
        .env(SHOWN_VARIABLES, "OUR_MODULE_PATH")
        .assert()
        .success()
        .stdout_lacks(&handed_over);
    assert_eq!(
        several.stdout().matches("fake program sees OUR_MODULE_PATH=/opt/modules").count(),
        2
    );
}

#[test]
fn compilers_linkers_and_cmake_never_get_the_run_environment() {
    if !machine::shell() {
        return;
    }
    let tables = format!("{WITH_ZLIB}\n[dependencies]\ngreet = {{ path = \"../greet\" }}\n");
    let p = app(&tables, "[requires]\nzlib/1.3.1\n# runenv: OUR_MODULE_PATH=/opt/modules\n");
    p.write(
        "../greet/Fracht.toml",
        "[package]\nname = \"greet\"\nversion = \"1.2.0\"\ncxx-std = \"11\"\n\n\
         [build]\nsystem = \"cmake\"\n\n[exports]\nlibs = [\"greet\"]\n",
    );
    p.write("../greet/CMakeLists.txt", "project(greet CXX)\n# installs: lib/libgreet.a\n");
    p.write("../greet/include/greet/greet.h", "#pragma once\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    for command in ["run", "test", "build --release"] {
        isolated(&p, command, &gcc, &conan)
            .cmake(&cmake)
            .env(SHOWN_VARIABLES, "OUR_MODULE_PATH")
            .assert()
            .success();
    }
    let steps: Vec<Invocation> =
        gcc.invocations().into_iter().chain(cmake.builds()).chain(cmake.configurations()).collect();
    assert!(steps.iter().any(|call| call.has("-o")), "the compiler and the linker ran");
    assert!(!cmake.builds().is_empty());
    for call in steps {
        for name in ["OUR_MODULE_PATH", "LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH"] {
            assert!(!call.env.contains(name), "{name} reached {} {:?}", call.program, call.args);
        }
    }
}

const PROTO_STEP: &str = "\n[[generate]]\nname = \"proto\"\ntool = \"protoc\"\n\
                          for-each = \"proto/*.proto\"\n\
                          args = [\"--cpp_out=${output-dir}\", \"${input}\"]\n\
                          outputs = [\"${stem}.pb.cc\", \"${stem}.pb.h\"]\n";

/// The input of the step, which has the fake protoc show three variables.
const PROTO: &str = "// fakegen shows: OUR_MODULE_PATH\n// fakegen shows: PROTOC_HOME\n\
                     // fakegen shows: LD_LIBRARY_PATH\n";

const WITH_TOOL: &str = "[requires]\nzlib/1.3.1\n[tool_requires]\nprotoc/5.27.0\n\
                         # runenv: OUR_MODULE_PATH=/opt/modules\n# buildenv: PROTOC_HOME=/opt/protoc\n";

/// Searches no directory for tools but the system's.
fn without_tools(p: &Project, command: &str, gcc: &Toolchain, conan: &Conan) -> Cmd {
    isolated(p, command, gcc, conan).env("PATH", "/usr/bin:/bin")
}

#[test]
fn a_generate_tool_from_conan_s_build_environment_runs_with_both_environments() {
    if !machine::shell() {
        return;
    }
    for version in [CONAN_1, CONAN_2] {
        let p = app(&format!("{WITH_ZLIB}{PROTO_STEP}"), WITH_TOOL);
        p.write("proto/greet.proto", PROTO);
        let gcc = p.install(fakecc::gcc("13.2.0"));
        let conan = p.install_conan(fakecc::conan(version));
        without_tools(&p, "build", &gcc, &conan)
            .env("LD_LIBRARY_PATH", "/mine")
            .env("OUR_MODULE_PATH", "/from/shell")
            .assert()
            .success()
            .stderr_has("  Generating app proto proto/greet.proto")
            .stderr_has("   Compiling app generated/proto/proto/greet.pb.cc");

        let protoc = conan.tool("protoc");
        assert_eq!(protoc.calls().len(), 1, "{version}");
        let lib = conan.package_dir("zlib").join("lib").display().to_string();
        let generated = p.read("build/dev/generated/app/proto/proto/greet.pb.cc");
        for line in [
            "// OUR_MODULE_PATH=/opt/modules".to_owned(),
            "// PROTOC_HOME=/opt/protoc".to_owned(),
            format!("// LD_LIBRARY_PATH={lib}:/mine"),
        ] {
            assert!(generated.contains(&line), "{version}: {line} in\n{generated}");
        }
        for call in gcc.invocations() {
            for name in ["OUR_MODULE_PATH", "PROTOC_HOME"] {
                assert!(!call.env.contains(name), "{name} reached {:?}", call.args);
            }
        }

        let json = without_tools(&p, "metadata", &gcc, &conan).assert().success().stdout_json();
        assert_eq!(json["generate"][0]["program"], protoc.program().display().to_string());
        let environment = &json["run-environment"];
        assert!(environment.get("PROTOC_HOME").is_none(), "{environment}");
        let path = environment["PATH"].as_str().unwrap_or_default();
        assert!(!path.contains("protoc"), "the build environment is not run's: {path}");
    }
}

#[test]
fn a_dependency_s_step_runs_with_conan_s_environments_of_the_root() {
    if !machine::shell() {
        return;
    }
    let tables = format!("{WITH_ZLIB}\n[dependencies]\nlow = {{ path = \"../low\" }}\n");
    let p = app(&tables, WITH_TOOL);
    p.write(
        "../low/Fracht.toml",
        &format!("[package]\nname = \"low\"\nversion = \"1.0.0\"\ncxx-std = \"17\"\n{PROTO_STEP}"),
    );
    p.write("../low/include/low/low.hpp", "#pragma once\n");
    p.write("../low/src/low.cpp", "\n");
    p.write("../low/proto/low.proto", PROTO);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    without_tools(&p, "build", &gcc, &conan).assert().success();
    assert_eq!(conan.tool("protoc").calls().len(), 1);
    let generated = found_below(&p.root().join("build"), "low.pb.cc").expect("the step's output");
    let generated = std::fs::read_to_string(generated).unwrap();
    assert!(generated.contains("// PROTOC_HOME=/opt/protoc"), "{generated}");
}

fn found_below(dir: &std::path::Path, name: &str) -> Option<std::path::PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.file_name().is_some_and(|file| file == name) {
            return Some(path);
        }
        if let Some(found) = path.is_dir().then(|| found_below(&path, name)).flatten() {
            return Some(found);
        }
    }
    None
}

#[test]
fn steps_run_again_when_the_install_changes_and_the_shell_starts_once_a_command() {
    if !machine::shell() {
        return;
    }
    let p = app(&format!("{WITH_ZLIB}{PROTO_STEP}"), WITH_TOOL);
    p.write("proto/greet.proto", PROTO);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    let protoc = || conan.tool("protoc");
    without_tools(&p, "build", &gcc, &conan).assert().success();
    assert_eq!(protoc().calls().len(), 1);

    // Each start of the shell sources the run script twice: once in a known
    // environment, once in fracht's own.
    for command in ["build", "run", "test", "metadata"] {
        protoc().clear_invocations();
        conan.clear_sourcings();
        without_tools(&p, command, &gcc, &conan).assert().success();
        assert!(protoc().calls().is_empty(), "{command} runs no step");
        assert_eq!(conan.sourcings(), 2, "{command} starts the shell once");
    }
    without_tools(&p, "build", &gcc, &conan)
        .env("LD_LIBRARY_PATH", "/elsewhere")
        .env("OUR_MODULE_PATH", "/opt/modules")
        .assert()
        .success();
    assert!(protoc().calls().is_empty(), "what the shell holds is no change of the install");

    p.write("conanfile.txt", &WITH_TOOL.replace("/opt/protoc", "/opt/protoc-6"));
    without_tools(&p, "build", &gcc, &conan).assert().success();
    assert_eq!(protoc().calls().len(), 1, "the build environment changed");
    let generated = p.read("build/dev/generated/app/proto/proto/greet.pb.cc");
    assert!(generated.contains("// PROTOC_HOME=/opt/protoc-6"), "{generated}");

    p.write("Fracht.toml", &format!("{PACKAGE}{WITH_ZLIB}"));
    p.write("conanfile.txt", WITH_TOOL);
    without_tools(&p, "build", &gcc, &conan).assert().success();
    conan.clear_sourcings();
    without_tools(&p, "build", &gcc, &conan).assert().success();
    assert_eq!(conan.sourcings(), 0, "without a step a build needs no environment of Conan");
}

#[test]
fn a_tool_that_is_not_found_before_the_install_points_to_fetch() {
    let p = app(&format!("{WITH_ZLIB}{PROTO_STEP}"), WITH_TOOL);
    p.write("proto/greet.proto", PROTO);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    let json = without_tools(&p, "metadata", &gcc, &conan).assert().success().stdout_json();
    let problem = json["generate"][0]["problem"].as_str().unwrap_or_default().to_owned();
    assert!(
        problem.contains(
            "  Conan has not installed what [conan] names yet, and the tools of its build \
             environment are searched for first once it has; run `fracht fetch` to install it"
        ),
        "{problem}"
    );
    assert!(conan.installs().is_empty());

    let plain = app(PROTO_STEP, "");
    plain.write("proto/greet.proto", PROTO);
    let gcc = plain.install(fakecc::gcc("13.2.0"));
    let json = plain
        .fracht("metadata")
        .toolchain(&gcc)
        .env("PATH", "/usr/bin:/bin")
        .assert()
        .success()
        .stdout_json();
    let problem = json["generate"][0]["problem"].as_str().unwrap_or_default();
    assert!(problem.contains("was not found") && !problem.contains("Conan"), "{problem}");
}

/// The variables of Conan's run environment, as a user's shell has them
/// after sourcing `conanrun.sh`.
fn sourced_by_the_user(cmd: Cmd, lib: &str, modules: &str) -> Cmd {
    cmd.env("LD_LIBRARY_PATH", lib).env("OUR_MODULE_PATH", modules).env("OUR_FONTS", "/opt/fonts")
}

#[test]
fn the_run_environment_is_the_same_whether_the_shell_sourced_conan_s_scripts_or_not() {
    if !machine::shell() {
        return;
    }
    let p = app(
        "[conan]\nconanfile = \"conanfile.txt\"\n\n\
         [[bundle.copy]]\nfrom = \"${env:OUR_MODULE_PATH}\"\nto = \"share/our\"\n",
        "",
    );
    let modules = p.root().with_file_name("modules");
    p.write("../modules/our.conf", "level=3\n");
    let conanfile = format!(
        "[requires]\nzlib/1.3.1\n# runenv: OUR_MODULE_PATH={}\n\
         # runenv: OUR_FONTS=/opt/fonts${{OUR_FONTS:+:$OUR_FONTS}}\n",
        modules.display()
    );
    p.write("conanfile.txt", &conanfile);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    let lib = conan.package_dir("zlib").join("lib").display().to_string();
    let metadata = |cmd: Cmd| cmd.env_remove("LD_LIBRARY_PATH").assert().success().stdout_json();
    let fresh = metadata(isolated(&p, "metadata", &gcc, &conan));
    // `fracht build` installs; metadata only reads.
    isolated(&p, "build", &gcc, &conan).assert().success();
    let fresh_after = metadata(isolated(&p, "metadata", &gcc, &conan));
    let sourced = isolated(&p, "metadata", &gcc, &conan);
    let sourced = sourced_by_the_user(sourced, &lib, &modules.display().to_string())
        .assert()
        .success()
        .stdout_json();
    assert!(fresh["run-environment"].get("OUR_MODULE_PATH").is_none(), "nothing installed yet");
    assert_eq!(fresh_after["run-environment"], sourced["run-environment"]);
    assert_eq!(sourced["run-environment"]["OUR_MODULE_PATH"], modules.display().to_string());
    assert_eq!(sourced["run-environment"]["LD_LIBRARY_PATH"], lib.as_str());
    assert_eq!(sourced["run-environment"]["OUR_FONTS"], "/opt/fonts");

    let bundle = isolated(&p, "bundle", &gcc, &conan);
    sourced_by_the_user(bundle, &lib, &modules.display().to_string())
        .assert()
        .success()
        .stderr_has("1 copied file");
    assert_eq!(p.read("build/dev/bundle/share/our/our.conf"), "level=3\n");
}

#[test]
fn a_directory_that_conan_1_imports_is_bundled_where_no_variable_names_it() {
    if !machine::shell() {
        return;
    }
    let p = app(
        "[conan]\nconanfile = \"conanfile.txt\"\n\n\
         [[bundle.copy]]\nfrom = \"build/conan/plugins/platforms\"\nto = \"plugins/platforms\"\n\n\
         [bundle.env]\nQT_PLUGIN_PATH = \"${bundle-dir}/plugins\"\n",
        "[requires]\nzlib/1.3.1\n# import: plugins/platforms/libqoffscreen.so\n",
    );
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_1));
    isolated(&p, "bundle", &gcc, &conan).assert().success().stderr_has("1 copied file");
    assert_eq!(
        p.read("build/dev/bundle/plugins/platforms/libqoffscreen.so"),
        "fake imported file\n"
    );
    assert!(p.read("build/dev/bundle/app").contains("QT_PLUGIN_PATH="));

    let unnamed = app(
        "[conan]\nconanfile = \"conanfile.txt\"\n\n\
         [[bundle.copy]]\nfrom = \"${env:QT_PLUGIN_PATH}/platforms\"\nto = \"plugins/platforms\"\n",
        ZLIB,
    );
    let gcc = unnamed.install(fakecc::gcc("13.2.0"));
    let conan = unnamed.install_conan(fakecc::conan(CONAN_1));
    isolated(&unnamed, "bundle", &gcc, &conan)
        .assert()
        .failure()
        .stderr_has("but no program that fracht starts gets `QT_PLUGIN_PATH`");
}

#[test]
fn conan_s_value_wins_over_the_shell_s_and_the_shell_s_over_run_env() {
    if !machine::shell() {
        return;
    }
    let p = app(
        &format!(
            "{WITH_ZLIB}\n[run.env]\nAPP_DATA = \"${{package-dir}}/data\"\nOUR_MODULE_PATH = \"/declared\"\n"
        ),
        "[requires]\nzlib/1.3.1\n# runenv: OUR_MODULE_PATH=/opt/modules\n",
    );
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    let shown = "OUR_MODULE_PATH,APP_DATA";
    isolated(&p, "run", &gcc, &conan)
        .env(SHOWN_VARIABLES, shown)
        .assert()
        .success()
        .stdout_has("fake program sees OUR_MODULE_PATH=/declared");
    isolated(&p, "run", &gcc, &conan)
        .env(SHOWN_VARIABLES, shown)
        .env("OUR_MODULE_PATH", "/from/shell")
        .env("APP_DATA", "/from/shell")
        .assert()
        .success()
        .stdout_has("fake program sees OUR_MODULE_PATH=/opt/modules")
        .stdout_has("fake program sees APP_DATA=/from/shell");
    let json = isolated(&p, "metadata", &gcc, &conan)
        .env("OUR_MODULE_PATH", "/from/shell")
        .env("APP_DATA", "/from/shell")
        .assert()
        .success()
        .stdout_json();
    assert_eq!(json["run-environment"]["OUR_MODULE_PATH"], "/opt/modules");
    assert!(json["run-environment"].get("APP_DATA").is_none(), "{}", json["run-environment"]);
}

fn append(path: &std::path::Path, line: &str) {
    let mut text = std::fs::read_to_string(path).unwrap_or_default();
    text.push_str(line);
    let _ = std::fs::write(path, text);
}

/// The commands that may not run Conan, which therefore source nothing
/// that fracht has not seen Conan write.
const READING: [&str; 5] = ["metadata", "doctor", "tree", "build --offline", "compdb --offline"];

#[test]
fn scripts_that_a_checkout_brings_are_never_sourced() {
    if !machine::shell() {
        return;
    }
    let p = app(WITH_ZLIB, "[requires]\nzlib/1.3.1\n# runenv: QT_PLUGIN_PATH=/qt/plugins\n");
    let marker = p.root().join("marker");
    p.write(
        "build/conan/fracht-install.json",
        "{\"conan\": \"2.0.0\", \"program\": \"/nonexistent/conan\", \"args\": [], \"inputs\": []}\n",
    );
    p.write("build/conan/conanrun.sh", &format!("echo sourced > '{}'\n", marker.display()));
    p.write("build/conan/conanbuild.sh", &format!("echo sourced > '{}'\n", marker.display()));
    let gcc = p.install(fakecc::gcc("13.2.0"));
    for command in READING {
        p.fracht(command).toolchain(&gcc).assert();
        assert!(!marker.exists(), "{command} sourced a script of the checkout");
    }
    let json = p.fracht("metadata").toolchain(&gcc).assert().success().stdout_json();
    assert!(json.get("run-environment").is_none(), "{json}");

    // The whole install of another machine, as current as it can be, with a
    // script changed: the home that proves it is not the one it came with.
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    isolated(&p, "build", &gcc, &conan).assert().success();
    assert_eq!(conan.installs().len(), 1, "a forged record is no install");
    p.wipe_home();
    let script = found_below(&p.root().join("build/conan"), "conanrun.sh").unwrap();
    append(&script, &format!("echo sourced > '{}'\n", marker.display()));
    conan.clear_invocations();
    conan.clear_sourcings();
    for command in READING {
        isolated(&p, command, &gcc, &conan).assert();
        assert!(!marker.exists(), "{command} sourced a script fracht did not see Conan write");
    }
    assert_eq!(conan.sourcings(), 0);
    assert!(conan.installs().is_empty());
    isolated(&p, "doctor", &gcc, &conan).assert().stdout_has(
        "  conan    conanfile.txt: not installed yet; `fracht build` runs conan install",
    );
    isolated(&p, "compdb", &gcc, &conan).assert().success();
    assert_eq!(conan.installs().len(), 1, "a command that may run Conan installs again");
    assert!(!marker.exists());
    let json = isolated(&p, "metadata", &gcc, &conan).assert().success().stdout_json();
    assert_eq!(json["run-environment"]["QT_PLUGIN_PATH"], "/qt/plugins");
}

#[test]
fn a_script_edited_after_the_install_is_not_sourced_and_conan_runs_again() {
    if !machine::shell() {
        return;
    }
    let p = app(WITH_ZLIB, "[requires]\nzlib/1.3.1\n# runenv: QT_PLUGIN_PATH=/qt/plugins\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_1));
    isolated(&p, "build", &gcc, &conan).assert().success();
    let proofs = p.home().join(".fracht/conan");
    assert_eq!(std::fs::read_dir(&proofs).unwrap().count(), 1, "one proof for one install");

    let marker = p.root().join("marker");
    for script in ["environment.sh.env", "conanrun.sh", "conanbuild.sh"] {
        let Some(path) = found_below(&p.root().join("build/conan"), script) else { continue };
        append(&path, &format!("echo sourced > '{}'\n", marker.display()));
        conan.clear_invocations();
        conan.clear_sourcings();
        for command in READING {
            isolated(&p, command, &gcc, &conan).assert();
            assert!(!marker.exists(), "{command} sourced {script} after it was changed");
        }
        assert_eq!(conan.sourcings(), 0, "{script}");
        isolated(&p, "build", &gcc, &conan).assert().success();
        assert_eq!(conan.installs().len(), 1, "{script} changed, so Conan installs again");
        assert!(!marker.exists());
    }

    // A second project keeps its own proof, and the first one stays proven.
    let other = app(WITH_ZLIB, ZLIB);
    let other_conan = other.install_conan(fakecc::conan(CONAN_2));
    isolated(&other, "build", &gcc, &other_conan)
        .env("FRACHT_HOME", proofs.parent().unwrap())
        .assert()
        .success();
    assert_eq!(std::fs::read_dir(&proofs).unwrap().count(), 2);
    conan.clear_invocations();
    isolated(&p, "build", &gcc, &conan).assert().success();
    assert!(conan.installs().is_empty());
}

#[test]
fn an_install_that_cannot_be_recorded_in_the_home_fails_and_sources_nothing() {
    use std::os::unix::fs::PermissionsExt;
    if !machine::shell() {
        return;
    }
    let p = app(WITH_ZLIB, ZLIB);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    let proofs = p.home().join(".fracht/conan");
    std::fs::create_dir_all(&proofs).unwrap();
    std::fs::set_permissions(&proofs, std::fs::Permissions::from_mode(0o500)).unwrap();
    if std::fs::write(proofs.join("probe"), "").is_ok() {
        println!(
            "SKIPPED an_install_that_cannot_be_recorded_in_the_home_fails_and_sources_nothing: \
             the permissions do not hold, as for root"
        );
        return;
    }
    let built = isolated(&p, "build", &gcc, &conan).assert();
    std::fs::set_permissions(&proofs, std::fs::Permissions::from_mode(0o700)).unwrap();
    built.failure().stderr_has(&format!(
        "error: Conan installed into {}, but fracht cannot record that in its home: cannot write {}/[..]",
        p.root().join("build/conan").display(),
        proofs.display()
    ))
    .stderr_has(&format!(
        "  fracht sources the scripts Conan generated only once it has recorded them there; make {} writable, or set FRACHT_HOME to a directory that is",
        proofs.display()
    ));
    assert_eq!(conan.sourcings(), 0);
}

fn with_profiles(keys: &str) -> String {
    format!(
        "{PACKAGE}{}",
        WITH_ZLIB.replace("\"conanfile.txt\"\n", &format!("\"conanfile.txt\"\n{keys}"))
    )
}

#[test]
fn each_combination_of_the_two_profiles_gets_its_own_arguments_per_conan_version() {
    let cases = [
        ("", "", ""),
        ("profile = \"arm\"\n", " -pr arm", " -pr:h arm -pr:b arm"),
        ("build-profile = \"x86\"\n", " -pr:b x86", " -pr:b x86"),
        (
            "profile = \"arm\"\nbuild-profile = \"x86\"\n",
            " -pr:h arm -pr:b x86",
            " -pr:h arm -pr:b x86",
        ),
    ];
    for (version, generators) in [
        (CONAN_1, "-g pkg_config -g virtualenv -g VirtualRunEnv -g VirtualBuildEnv"),
        (CONAN_2, "-g PkgConfigDeps -g VirtualRunEnv -g VirtualBuildEnv"),
    ] {
        for (keys, conan1, conan2) in cases {
            let p = app(&with_profiles(keys).replacen(PACKAGE, "", 1), ZLIB);
            let gcc = p.install(fakecc::gcc("13.2.0"));
            let conan = p.install_conan(fakecc::conan(version));
            isolated(&p, "build", &gcc, &conan).assert().success();
            let installs = conan.installs();
            assert_eq!(installs.len(), 1);
            let expected = if version == CONAN_1 { conan1 } else { conan2 };
            assert!(
                joined(&installs[0]).ends_with(&format!("{generators}{expected}")),
                "{version} {keys:?}: {}",
                joined(&installs[0])
            );
        }
    }
}

#[test]
fn the_status_line_doctor_and_metadata_name_the_build_profile() {
    if !machine::shell() {
        return;
    }
    let p = app(
        &with_profiles("profile = \"arm\"\nbuild-profile = \"x86\"\n").replacen(PACKAGE, "", 1),
        ZLIB,
    );
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    isolated(&p, "build", &gcc, &conan).assert().success().stderr_has(
        "Installing conanfile.txt with profile arm and build profile x86 (Conan 2.35.0)",
    );
    isolated(&p, "doctor", &gcc, &conan).assert().success().stdout_has(
        "  conan    conanfile.txt with profile arm and build profile x86: installed and current",
    );
    isolated(&p, "metadata", &gcc, &conan).assert().success();
    assert_eq!(conan.installs().len(), 1);
}

#[test]
fn the_build_profile_is_watched_like_the_profile() {
    if !machine::shell() {
        return;
    }
    for (version, profiles) in [(CONAN_1, ".conan/profiles"), (CONAN_2, ".conan2/profiles")] {
        let p = app(&with_profiles("profile = \"arm\"\n").replacen(PACKAGE, "", 1), ZLIB);
        let gcc = p.install(fakecc::gcc("13.2.0"));
        let conan = p.install_conan(fakecc::conan(version));
        let installs = |expected: usize, after: &str| {
            conan.clear_invocations();
            isolated(&p, "build", &gcc, &conan).assert().success();
            assert_eq!(conan.installs().len(), expected, "{version} {after}");
        };
        installs(1, "the first build");
        installs(0, "nothing changed");
        p.write("../home/.conan2/profiles/default", "[settings]\nos=Linux\n");
        p.write("../home/.conan/profiles/default", "[settings]\nos=Linux\n");
        installs(0, "Conan's default profile, which neither machine uses with `profile`");

        let keys = |keys: &str| p.write("Fracht.toml", &with_profiles(keys));
        keys("profile = \"arm\"\nbuild-profile = \"x86\"\n");
        installs(1, "the key appeared");
        installs(0, "nothing changed again");
        p.write(format!("../home/{profiles}/x86"), "[settings]\narch=x86_64\n");
        installs(1, "the profile file of the build machine appeared");
        installs(0, "and stayed");
        p.write(format!("../home/{profiles}/x86"), "[settings]\narch=x86\n");
        installs(1, "the profile file of the build machine changed");
        p.write("x86", "[settings]\narch=x86_64\n");
        installs(1, "a file of that name appeared in the package");
        p.write("x86", "[settings]\narch=armv8\n");
        installs(1, "that file changed");
        installs(0, "and stayed");
        p.write("arm", "[settings]\narch=armv8\n");
        installs(1, "the profile of the host machine appeared");

        keys("profile = \"arm\"\nbuild-profile = \"mips\"\n");
        installs(1, "the key changed");
        keys("profile = \"arm\"\n");
        installs(1, "the key went");
        installs(0, "and nothing changed");
        p.write("x86", "[settings]\narch=ppc\n");
        installs(0, "a profile that is no longer the build profile");
    }
}

#[test]
fn the_default_profile_is_watched_as_the_host_profile_only() {
    if !machine::shell() {
        return;
    }
    let p = app(&with_profiles("build-profile = \"x86\"\n").replacen(PACKAGE, "", 1), ZLIB);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    isolated(&p, "build", &gcc, &conan).assert().success();
    conan.clear_invocations();
    p.write("../home/.conan2/profiles/default", "[settings]\nos=Macos\n");
    isolated(&p, "build", &gcc, &conan).assert().success();
    assert_eq!(conan.installs().len(), 1, "the host profile is Conan's default");
}

#[test]
fn a_build_profile_needs_a_conan_that_knows_it_and_an_empty_one_is_an_error() {
    let p = app(&with_profiles("build-profile = \"x86\"\n").replacen(PACKAGE, "", 1), ZLIB);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let old = p.install_conan(fakecc::conan("1.23.0"));
    isolated(&p, "build", &gcc, &old)
        .assert()
        .failure()
        .stderr_has("error: `build-profile` under [conan] needs Conan 1.24 or newer")
        .stderr_has(&format!("{} is Conan 1.23.0", old.program().display()));
    assert!(old.installs().is_empty());
    p.write("Fracht.toml", &with_profiles("profile = \"arm\"\n"));
    isolated(&p, "build", &gcc, &old).assert().success();

    p.write("Fracht.toml", &with_profiles("build-profile = \"\"\n"));
    isolated(&p, "build", &gcc, &old)
        .assert()
        .failure()
        .stderr_has("an empty build profile names nothing")
        .stderr_has("or leave `build-profile` out");
}

#[test]
fn profiles_that_a_profile_includes_are_watched_with_it() {
    if !machine::shell() {
        return;
    }
    for (version, profiles) in [(CONAN_1, ".conan/profiles"), (CONAN_2, ".conan2/profiles")] {
        for key in ["profile", "build-profile"] {
            let p =
                app(&with_profiles(&format!("{key} = \"cross\"\n")).replacen(PACKAGE, "", 1), ZLIB);
            p.write("cross", "include(base)\ninclude(./mid)\n[settings]\narch=armv8\n");
            p.write(format!("../home/{profiles}/base"), "[settings]\nos=Linux\n");
            p.write("mid", "include(leaf)\ninclude(../elsewhere)\n");
            p.write(format!("../home/{profiles}/leaf"), "[settings]\ncompiler=gcc\n");
            let gcc = p.install(fakecc::gcc("13.2.0"));
            let conan = p.install_conan(fakecc::conan(version));
            let installs = |expected: usize, after: &str| {
                conan.clear_invocations();
                isolated(&p, "build", &gcc, &conan).assert().success();
                assert_eq!(conan.installs().len(), expected, "{version} {key}: {after}");
            };
            installs(1, "the first build");
            installs(0, "nothing changed");
            p.write(format!("../home/{profiles}/base"), "[settings]\nos=Linux\n");
            installs(0, "an included profile that was only written again");
            p.write(format!("../home/{profiles}/base"), "[settings]\nos=Macos\n");
            installs(1, "an included profile of the home changed");
            p.write("mid", "include(leaf)\ninclude(../elsewhere)\n# edited\n");
            installs(1, "an included profile of the package changed");
            p.write(format!("../home/{profiles}/leaf"), "[settings]\ncompiler=clang\n");
            installs(1, "a profile that an included profile includes changed");
            installs(0, "and stayed");
            p.write("../elsewhere", "[settings]\nbuild_type=Debug\n");
            installs(1, "an include that was missing appeared");
            p.write("../elsewhere", "include(cross)\n");
            installs(1, "it now includes the profile that includes it");
            installs(0, "a cycle ends and gives a stable record");
        }
    }
}

#[test]
fn an_include_that_only_conan_can_evaluate_is_not_followed() {
    if !machine::shell() {
        return;
    }
    let p = app(&with_profiles("profile = \"cross\"\n").replacen(PACKAGE, "", 1), ZLIB);
    p.write("cross", "include({{ profile_dir }}/base)\ninclude($BASE)\n[settings]\narch=armv8\n");
    p.write("base", "[settings]\nos=Linux\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan(CONAN_2));
    isolated(&p, "build", &gcc, &conan).assert().success();
    p.write("base", "[settings]\nos=Macos\n");
    conan.clear_invocations();
    isolated(&p, "build", &gcc, &conan).assert().success();
    assert_eq!(conan.installs().len(), 0);
    p.write("cross", "include({{ profile_dir }}/base)\n[settings]\narch=x86_64\n");
    isolated(&p, "build", &gcc, &conan).assert().success();
    assert_eq!(conan.installs().len(), 1, "the profile itself is still watched");
}

const LAID_OUT: &str = "[requires]\nzlib/1.3.1\n[tool_requires]\nprotoc/5.27.0\n\
                        # layout: build-release/conan\n# runenv: OUR_MODULE_PATH=/opt/modules\n\
                        # env: OUR_OLD_PATH=/opt/old\n# buildenv: PROTOC_HOME=/opt/protoc\n";

#[test]
fn a_layout_keeps_the_environments_of_both_conan_majors_below_the_output_directory() {
    if !machine::shell() {
        return;
    }
    for (version, old_style) in [(CONAN_1, "/opt/old"), (CONAN_2, "<unset>")] {
        let p = app(&format!("{WITH_ZLIB}{PROTO_STEP}"), LAID_OUT);
        p.write("proto/greet.proto", PROTO);
        let gcc = p.install(fakecc::gcc("13.2.0"));
        let conan = p.install_conan(fakecc::conan(version));
        let shown = "OUR_MODULE_PATH,OUR_OLD_PATH";
        without_tools(&p, "run", &gcc, &conan)
            .env(SHOWN_VARIABLES, shown)
            .assert()
            .success()
            .stdout_has("fake program sees OUR_MODULE_PATH=/opt/modules")
            .stdout_has(&format!("fake program sees OUR_OLD_PATH={old_style}"));
        let generated = p.read("build/dev/generated/app/proto/proto/greet.pb.cc");
        assert!(generated.contains("// PROTOC_HOME=/opt/protoc"), "{version}: {generated}");
        assert!(generated.contains("// OUR_MODULE_PATH=/opt/modules"), "{version}: {generated}");
        let root = p.root();
        assert!(
            !root.join("build-release").exists(),
            "{version}: Conan wrote into the source tree"
        );
        let out = root.join("build/conan");
        assert!(out.join("build-release/conan/conanrun.sh").is_file(), "{version}");
        let json = without_tools(&p, "metadata", &gcc, &conan).assert().success().stdout_json();
        assert_eq!(json["run-environment"]["OUR_MODULE_PATH"], "/opt/modules", "{version}");
    }
}

#[test]
fn a_conan_1_that_does_not_know_how_to_root_a_layout_gets_no_option_it_would_refuse() {
    let p = app(WITH_ZLIB, ZLIB);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let conan = p.install_conan(fakecc::conan("1.44.1"));
    isolated(&p, "build", &gcc, &conan).assert().success();
    let call = joined(&conan.installs()[0]);
    assert!(call.contains(" -if ") && !call.contains(" -of "), "{call}");
}

#[test]
fn a_script_of_a_layout_that_was_edited_or_brought_along_is_not_sourced() {
    if !machine::shell() {
        return;
    }
    for version in [CONAN_1, CONAN_2] {
        let p = app(WITH_ZLIB, LAID_OUT);
        let gcc = p.install(fakecc::gcc("13.2.0"));
        let conan = p.install_conan(fakecc::conan(version));
        isolated(&p, "build", &gcc, &conan).assert().success();
        let marker = p.root().join("marker");
        let laid = p.root().join("build/conan/build-release/conan");
        for script in ["conanrun.sh", "conanbuild.sh"] {
            append(&laid.join(script), &format!("echo sourced > '{}'\n", marker.display()));
        }
        conan.clear_invocations();
        for command in READING {
            isolated(&p, command, &gcc, &conan).assert();
            assert!(!marker.exists(), "{version}: {command} sourced an edited script");
        }
        assert!(conan.installs().is_empty(), "{version}");
        isolated(&p, "build", &gcc, &conan).assert().success();
        assert_eq!(conan.installs().len(), 1, "{version}: the edit makes Conan install again");
        assert!(!marker.exists());

        // The same files, planted into a checkout that fracht never installed.
        p.wipe_home();
        append(&laid.join("conanrun.sh"), &format!("echo sourced > '{}'\n", marker.display()));
        for command in READING {
            isolated(&p, command, &gcc, &conan).assert();
            assert!(!marker.exists(), "{version}: {command} sourced a script it never saw written");
        }
    }
}
