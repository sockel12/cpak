use fracht_testkit::fakecc;
use fracht_testkit::{machine, package, project};

#[test]
fn closed_output_neither_hangs_nor_fails_a_build_and_releases_the_build_directory() {
    let p = package("app").file("src/two.cpp", "int two() { return 2; }\n").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    for jobs in ["-j1", "-j4"] {
        p.fracht("clean").assert().success();
        p.fracht(&format!("build {jobs}")).toolchain(&gcc).assert_with_closed_output().success();
        // Ends in time; its exit code is that of the test program, which writes to the same pipe.
        p.fracht(&format!("test {jobs}")).toolchain(&gcc).assert_with_closed_output();
    }
    p.fracht("build").toolchain(&gcc).assert().success().stderr_lacks("Blocking");
    p.fracht("build --dry-run").toolchain(&gcc).assert_with_closed_output().success();
    p.fracht("tree").assert_with_closed_output().success();
    p.fracht("package --list").assert_with_closed_output().success();
}

#[test]
fn closed_output_keeps_the_exit_code_of_a_failure() {
    let p = package("app").file("src/broken.cpp", "#error broken\n").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let failed = p.fracht("build -j4").toolchain(&gcc).assert_with_closed_output().failure();
    assert_eq!(failed.code(), Some(1));
}

#[test]
fn programs_and_tests_run_in_the_directory_given_with_dash_c() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    std::fs::create_dir(p.root().join("outside")).unwrap();
    let root = p.root().canonicalize().unwrap();
    let runs_in_root = format!("fake program runs in {}", root.display());
    p.fracht("-C .. run")
        .dir(p.root().join("outside"))
        .toolchain(&gcc)
        .assert()
        .success()
        .stdout_has(&runs_in_root);
    p.fracht("-C .. test")
        .dir(p.root().join("outside"))
        .toolchain(&gcc)
        .assert()
        .success()
        .stdout_has(&runs_in_root);
    p.fracht("-C src run")
        .toolchain(&gcc)
        .assert()
        .success()
        .stdout_has(&format!("fake program runs in {}", root.join("src").display()));
}

#[test]
fn dash_c_with_a_directory_that_does_not_exist_is_an_error_for_every_command() {
    let p = package("app").build();
    for command in ["build", "new x", "init", "clean", "doctor"] {
        p.fracht(&format!("-C nowhere {command}"))
            .assert()
            .failure()
            .stderr_has("`-C nowhere` does not exist");
    }
    assert!(!p.root().join("nowhere").exists());
    p.fracht("-C Fracht.toml build").assert().failure().stderr_has("is not a directory");
}

#[test]
fn relative_home_is_taken_from_the_directory_fracht_was_started_in() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test")
        .dir(p.root().join("src"))
        .env("FRACHT_HOME", "rel-home")
        .toolchain(&gcc)
        .assert()
        .success();
    assert!(p.root().join("src/rel-home/src").is_dir());
    p.fracht("-C src doctor")
        .env("FRACHT_HOME", "rel-home")
        .toolchain(&gcc)
        .assert()
        .stdout_has(&format!("{}", p.root().join("src/rel-home").display()));
}

#[test]
fn add_without_any_registry_says_that_none_is_configured() {
    let p = package("app").build();
    p.fracht("add fmt")
        .assert()
        .failure()
        .stderr_has("`fmt` was not found in any source")
        .stderr_has("no registry is configured; add [registries.default] with its `index` to [..]config.toml");
}

#[test]
fn unknown_key_in_tools_is_an_error_that_lists_the_known_tools() {
    let p = package("app").build();
    let manifest = p.read("Fracht.toml");
    p.write("Fracht.toml", &format!("{manifest}\n[tools]\nclang_format = \"18\"\n"));
    p.fracht("build")
        .assert()
        .failure()
        .stderr_has("unknown field `clang_format`, expected one of `clang-format`, `clang-tidy`, `clang-apply-replacements`, `cmake`, `conan`, `git`");
}

/// Ctrl-C then reaches the program alone, and the shell waits for it.
#[cfg(unix)]
#[test]
fn run_and_a_single_test_program_take_the_place_of_fracht() {
    let p = package("app").file("tests/more/more.cpp", "\n").build();
    let more = "\n[[test]]\nname = \"more\"\nsources = [\"tests/more/**\"]\n";
    p.write("Fracht.toml", &(p.read("Fracht.toml") + more));
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let started_by_this_test = format!("fake program was started by {}", std::process::id());
    for command in ["run", "test --test app"] {
        p.fracht(command).toolchain(&gcc).assert().success().stdout_has(&started_by_this_test);
    }
    p.fracht("test").toolchain(&gcc).assert().success().stdout_lacks(&started_by_this_test);
}

#[cfg(unix)]
#[test]
fn program_ended_by_a_signal_ends_fracht_by_that_signal() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    for (command, program) in [("run", "app"), ("test", "app-tests")] {
        let aborted = p
            .fracht(command)
            .toolchain(&gcc)
            .env(fakecc::ABORTING_PROGRAMS, program)
            .assert()
            .failure()
            .stderr_lacks("was stopped");
        assert_eq!(aborted.signal(), Some(6));
    }
}

#[test]
fn usage_error_exits_with_2() {
    let p = package("app").build();
    let usage = p.fracht("build --relase").assert().failure();
    assert_eq!(usage.code(), Some(2));
}

/// Built only where the language server is left out; the tests of the server
/// itself are built only where it is linked in.
#[cfg(not(target_pointer_width = "64"))]
#[test]
fn lsp_in_a_32_bit_build_says_that_it_needs_a_64_bit_build() {
    let p = project().build();
    let refused = p.fracht("lsp").assert().failure().stderr_has(
        "error: the language server is not part of 32-bit builds of fracht; \
         run `fracht lsp` from a 64-bit build (x86_64 or arm64)",
    );
    assert_eq!(refused.code(), Some(1));
    assert_eq!(refused.stdout(), "");
}

#[test]
fn mistakes_with_files_and_directories_are_named_as_they_are() {
    let p = project().file("afile", "text\n").file("full/x", "x\n").build();
    p.fracht("new afile")
        .assert()
        .failure()
        .stderr_has("afile exists and is not a directory")
        .stderr_lacks("`init`");
    p.fracht("new --eject-template full")
        .assert()
        .failure()
        .stderr_has("full is not empty")
        .stderr_has("`--eject-template` writes into a new or empty directory")
        .stderr_lacks("`init`");

    std::fs::create_dir_all(p.root().join("odd/Fracht.toml")).unwrap();
    p.fracht("-C odd build").assert().failure().stderr_has("cannot read [..]Fracht.toml: ");

    let app = package("app").file("build", "not a directory\n").build();
    for command in ["build", "clean"] {
        app.fracht(command)
            .assert()
            .failure()
            .stderr_has("build is not a directory, but fracht keeps its build output in a directory of that name");
    }
}

#[test]
fn new_refuses_names_whose_generated_code_would_not_compile() {
    let p = project().build();
    for (name, reason) in [
        ("class", "`class` is a C++ keyword and cannot name the namespace `class`"),
        ("and-eq", "`and_eq` is a C++ keyword"),
        ("main", "would clash with the program's function `main`"),
        ("std", "the namespace `std` belongs to the standard library"),
        ("googletest", "the template makes `googletest` a dependency"),
    ] {
        p.fracht(&format!("new {name}"))
            .assert()
            .failure()
            .stderr_has(&format!("the package name `{name}` cannot be used"))
            .stderr_has(reason)
            .stderr_has(&format!("`--name` gives the package another name, such as `my-{name}`"));
        assert!(!p.root().join(name).exists(), "{name}");
    }
    p.fracht("new class --name my-class").assert().success();
    p.fracht("new Hello")
        .assert()
        .failure()
        .stderr_has("`--name hello` keeps the directory `Hello` and names the package `hello`");
    p.fracht("new über")
        .assert()
        .failure()
        .stderr_has("it must start with a lowercase letter from `a` to `z`");
}

#[test]
fn template_must_have_its_layout_and_be_chosen_by_name() {
    let p = project().build();
    let templates = p.home().join(".fracht/templates");
    std::fs::create_dir_all(templates.join("flat/src")).unwrap();
    std::fs::write(templates.join("flat/Fracht.toml"), "[package]\n").unwrap();
    p.fracht("new m7 --template flat")
        .assert()
        .failure()
        .stderr_has("the template in [..]flat has no directory `base/`")
        .stderr_has("bin/src/main.cpp  the program of an application");
    assert!(!p.root().join("m7").exists());

    for path in ["/etc", "../x", "flat/base"] {
        p.fracht(&format!("new m8 --template {path}"))
            .assert()
            .failure()
            .stderr_has(&format!(
                "`--template {path}` looks like a path, but `--template` takes the name of a template, a directory in [..]templates"
            ));
    }
}

#[test]
fn template_copies_files_that_are_not_text_and_refuses_unknown_placeholders() {
    let p = project().build();
    let template = p.home().join(".fracht/templates/pictures");
    std::fs::create_dir_all(template.join("base")).unwrap();
    std::fs::create_dir_all(template.join("bin/src")).unwrap();
    std::fs::write(template.join("base/Fracht.toml"), "# {{name}}\n").unwrap();
    std::fs::write(template.join("bin/src/main.cpp"), "int main() {}\n").unwrap();
    let image =
        [0x89, b'P', b'N', b'G', 0xff, 0xfe, b'{', b'{', b'n', b'a', b'm', b'e', b'}', b'}'];
    std::fs::write(template.join("base/logo.png"), image).unwrap();
    p.fracht("new pic --template pictures").assert().success();
    assert_eq!(std::fs::read(p.root().join("pic/logo.png")).unwrap(), image);
    assert_eq!(p.read("pic/Fracht.toml"), "# pic\n");

    std::fs::write(template.join("base/README.md"), "# {{name}} by {{author}}\n").unwrap();
    p.fracht("new other --template pictures").assert().failure().stderr_has(
        "template file `README.md` uses the placeholder `{{author}}`, which fracht does not know",
    );
    assert!(!p.root().join("other").exists());
}

#[test]
fn init_in_a_package_takes_the_name_from_its_manifest() {
    let p = project().build();
    p.fracht("new --vcs none w --name widget").assert().success();
    std::fs::remove_file(p.root().join("w/.clang-tidy")).unwrap();
    p.fracht("init --vcs none w")
        .assert()
        .success()
        .stderr_has("Created application `widget`; added .clang-tidy")
        .stderr_lacks("src/");
    for stray in ["include/w", "src/w.cpp", "tests/w_test.cpp"] {
        assert!(!p.root().join("w").join(stray).exists(), "{stray}");
    }
    p.fracht("init --vcs none w --name other")
        .assert()
        .failure()
        .stderr_has("Fracht.toml names the package `widget`, but `--name other` was given");
    p.fracht("init --vcs none w --name widget")
        .assert()
        .success()
        .stderr_has("`widget` already has every file of the template");
}

#[test]
fn init_adds_no_code_next_to_existing_code() {
    let p = project()
        .file("legacy/src/app.cpp", "int main() { return 0; }\n")
        .file("legacy/src/helper.cpp", "int helper() { return 1; }\n")
        .file("legacy/tests/old_test.cpp", "// a test\n")
        .build();
    p.fracht("init --vcs none legacy")
        .assert()
        .success()
        .stderr_has("Created library `legacy`; added .clang-format, .clang-tidy, .gitignore, Fracht.toml")
        .stderr_has("note: src/ already has sources, so the template's sources, headers and tests were left out: include/legacy/legacy.hpp, src/legacy.cpp, tests/legacy_test.cpp")
        .stderr_has("without src/main.cpp the package is a library; a program's source goes in src/main.cpp or src/bin/<name>.cpp");
    for absent in ["src/main.cpp", "src/legacy.cpp", "include/legacy", "tests/legacy_test.cpp"] {
        assert!(!p.root().join("legacy").join(absent).exists(), "{absent}");
    }
    assert!(p.root().join("legacy/include").is_dir());

    let q = project().file("tool/tests/old_test.cpp", "// a test\n").build();
    q.fracht("init --vcs none tool")
        .assert()
        .success()
        .stderr_has("Created application `tool`; added [..]src/main.cpp")
        .stderr_has("note: tests/ already has sources, so the template's tests were left out: tests/tool_test.cpp");
    assert!(q.root().join("tool/src/tool.cpp").is_file());
}

#[test]
fn init_takes_a_main_source_in_c_for_a_program() {
    let p = project().file("legacy/src/main.c", "int main(void) { return 0; }\n").build();
    // `init` picks the C++ standard of the compiler it finds; GCC 13 has C++17.
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("init --vcs none legacy")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Created application `legacy`; added [..]")
        .stderr_has("src/main.c makes the package an application")
        .stderr_has("the package has C sources, so Fracht.toml sets c-std = \"gnu11\"");
    let manifest = p.read("legacy/Fracht.toml");
    assert!(manifest.contains("\ncxx-std = \"17\"\nc-std = \"gnu11\"\n"), "{manifest}");

    p.fracht("build").dir(p.root().join("legacy")).toolchain(&gcc).assert().success();
    assert!(gcc.compilation_of("src/main.c").has("-std=gnu11"));
    assert_eq!(gcc.link_of("bin/legacy").program, "gcc");
}

#[test]
fn init_lowers_the_c_standard_to_what_the_c_compiler_knows() {
    let p = project().file("legacy/src/main.c", "int main(void) { return 0; }\n").build();
    let gcc = p.install(fakecc::gcc("4.4.7"));
    p.fracht("init --vcs none legacy").toolchain(&gcc).assert().success().stderr_has(&format!(
        "note: the package has C sources, so Fracht.toml sets c-std = \"gnu99\", the GNU dialect \
         of C99, the newest that {} supports",
        gcc.cc().display()
    ));
    assert!(p.read("legacy/Fracht.toml").contains("\nc-std = \"gnu99\"\n"));

    p.fracht("build").dir(p.root().join("legacy")).toolchain(&gcc).assert().success();
    assert!(gcc.compilation_of("src/main.c").has("-std=gnu99"));
}

#[test]
fn init_adds_the_missing_entries_to_an_existing_gitignore() {
    let p = project().file("legacy/.gitignore", "my ignore\n/.cache").build();
    p.fracht("init --vcs none legacy")
        .assert()
        .success()
        .stderr_has("added [..], .gitignore entries /build");
    assert_eq!(p.read("legacy/.gitignore"), "my ignore\n/.cache\n/build\n");
    p.fracht("init --vcs none legacy")
        .assert()
        .success()
        .stderr_has("already has every file of the template; nothing was changed");
}

#[test]
fn cxx_may_hold_a_program_with_arguments() {
    let manifest =
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\nc-std = \"99\"\n";
    let p = package("app")
        .file("Fracht.toml", manifest)
        .file("src/legacy.c", "int legacy(void) { return 0; }\n")
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cxx = format!("{} -stdlib=libc++", gcc.cxx().display());
    p.fracht("build").env("CXX", &cxx).env("CC", gcc.cc()).env("AR", gcc.ar()).assert().success();
    assert_eq!(gcc.compilation_of("src/app.cpp").args[0], "-stdlib=libc++");
    assert_eq!(gcc.link_of("bin/app").args[0], "-stdlib=libc++");
    assert_ne!(gcc.compilation_of("src/legacy.c").args[0], "-stdlib=libc++");
    let probes = gcc.invocations().into_iter().filter(|call| call.has("-E") && call.has("c++"));
    assert!(probes.into_iter().all(|call| call.args[0] == "-stdlib=libc++"));
    assert!(p.read("build/compile_commands.json").contains("-stdlib=libc++"));

    gcc.clear_invocations();
    p.fracht("build")
        .env("CXX", gcc.cxx())
        .env("CC", gcc.cc())
        .env("AR", gcc.ar())
        .assert()
        .success();
    assert!(!gcc.compilations().is_empty(), "other arguments are another compiler");

    // `env` stands in for a launcher such as ccache, which takes the compiler as its first argument.
    if machine::env() {
        gcc.clear_invocations();
        let launched = format!("/usr/bin/env {}", gcc.cxx().display());
        p.fracht("build -v").env("CXX", &launched).assert().success().stderr_has(&format!(
            "Running `/usr/bin/env {}[..]-c [..]src/legacy.c",
            gcc.cc().display()
        ));
        assert!(!gcc.compilations().is_empty());
    }

    p.fracht("build")
        .env("CXX", "ccache-that-is-not-there g++")
        .assert()
        .failure()
        .stderr_has("CXX is set to `ccache-that-is-not-there g++`, but its first word `ccache-that-is-not-there` names no program");
}
