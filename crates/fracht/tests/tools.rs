use fracht_testkit::fakecc::{self, clang_tools};
use fracht_testkit::{package, project};

const UNFORMATTED_SOURCE: &str =
    "#include \"app/app.hpp\"\nint answer() { return 42; } // UNFORMATTED\n";
const UNFORMATTED_HEADER: &str = "#pragma once\nint answer(); // UNFORMATTED\n";
const WITH_FORMAT_REQUIREMENT: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\
     cxx-std = \"17\"\n\n[tools]\nclang-format = \">=18, <19\"\n";
const CXX11_PACKAGE: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"11\"\n";

#[test]
fn fmt_rewrites_the_packages_own_sources_and_headers_and_nothing_else() {
    let p = package("app")
        .file("src/app.cpp", UNFORMATTED_SOURCE)
        .file("include/app/app.hpp", UNFORMATTED_HEADER)
        .file("src/detail/table.inl", "// UNFORMATTED\n")
        .file("src/notes.txt", "UNFORMATTED\n")
        .file("build/generated.cpp", "// UNFORMATTED\n")
        .file("vendor/other.cpp", "// UNFORMATTED\n")
        .build();
    let tools = p.install_tools(clang_tools("18.1.8"));
    p.fracht("fmt -j 1").clang_tools(&tools).assert().success().stderr_has("Formatted 5 files");

    assert_eq!(p.read("src/app.cpp"), UNFORMATTED_SOURCE.replace("UNFORMATTED", "FORMATTED"));
    assert_eq!(p.read("include/app/app.hpp"), "#pragma once\nint answer(); // FORMATTED\n");
    assert_eq!(p.read("src/detail/table.inl"), "// FORMATTED\n");
    for untouched in ["src/notes.txt", "build/generated.cpp", "vendor/other.cpp"] {
        assert!(p.read(untouched).contains("UNFORMATTED"), "{untouched} was rewritten");
    }

    let runs = tools.runs();
    assert_eq!(runs.len(), 1, "one job formats everything in one call");
    assert_eq!(runs[0].program, "clang-format");
    assert_eq!(runs[0].cwd, p.root());
    assert_eq!(
        runs[0].args,
        [
            "-i",
            "include/app/app.hpp",
            "src/app.cpp",
            "src/detail/table.inl",
            "src/main.cpp",
            "tests/app_test.cpp"
        ]
    );
}

#[cfg(unix)]
#[test]
fn fmt_leaves_alone_what_a_link_out_of_the_package_leads_to() {
    let p = package("app").file("src/app.cpp", UNFORMATTED_SOURCE).build();
    p.write("../outside/shared.cpp", "// UNFORMATTED\n");
    std::os::unix::fs::symlink("../../outside", p.root().join("src/shared")).unwrap();
    std::os::unix::fs::symlink("app.cpp", p.root().join("src/again.cpp")).unwrap();
    let tools = p.install_tools(clang_tools("18.1.8"));
    for command in ["fmt --check", "fmt"] {
        p.fracht(command).clang_tools(&tools).assert().stderr_has(
            "warning: src/shared leads out of the package, so fracht fmt left what it leads to alone",
        );
    }
    assert_eq!(p.read("../outside/shared.cpp"), "// UNFORMATTED\n");
    assert_eq!(p.read("src/app.cpp"), UNFORMATTED_SOURCE.replace("UNFORMATTED", "FORMATTED"));
    let formatted = tools.runs().into_iter().flat_map(|run| run.args).collect::<Vec<_>>();
    assert!(formatted.iter().all(|file| !file.contains("shared")), "{formatted:?}");
    assert!(formatted.iter().any(|file| file == "src/again.cpp"), "{formatted:?}");
}

#[test]
fn fmt_covers_every_extension_the_build_compiles() {
    let p = package("app")
        .file("src/upper.C", "// UNFORMATTED\n")
        .file("src/plus.c++", "// UNFORMATTED\n")
        .file("src/loud.CPP", "// UNFORMATTED\n")
        .file("include/app/plus.h++", "// UNFORMATTED\n")
        .build();
    let tools = p.install_tools(clang_tools("18.1.8"));
    p.fracht("fmt -j 1").clang_tools(&tools).assert().success().stderr_has("Formatted 8 files");
    for file in ["src/upper.C", "src/plus.c++", "src/loud.CPP", "include/app/plus.h++"] {
        assert_eq!(p.read(file), "// FORMATTED\n", "{file}");
    }
}

#[test]
fn fmt_splits_the_files_among_the_jobs() {
    let p = package("app").file("src/extra.cpp", "int extra();\n").build();
    let tools = p.install_tools(clang_tools("18.1.8"));
    p.fracht("fmt -j 2 -v")
        .clang_tools(&tools)
        .assert()
        .success()
        .stderr_has("Running `[..]clang-format -i include/app/app.hpp src/app.cpp src/extra.cpp`")
        .stderr_has("Running `[..]clang-format -i src/main.cpp tests/app_test.cpp`")
        .stderr_has("Formatted 5 files");
    assert_eq!(tools.runs().len(), 2);
}

#[test]
fn fmt_check_lists_what_needs_formatting_and_changes_nothing() {
    let p = package("app")
        .file("src/app.cpp", UNFORMATTED_SOURCE)
        .file("include/app/app.hpp", UNFORMATTED_HEADER)
        .build();
    let tools = p.install_tools(clang_tools("18.1.8"));
    let check = p
        .fracht("fmt --check")
        .clang_tools(&tools)
        .assert()
        .failure()
        .stderr_has("error: 2 of 4 files need formatting")
        .stderr_has("`fracht fmt` formats them");
    assert_eq!(check.stdout(), "include/app/app.hpp\nsrc/app.cpp\n");

    assert_eq!(p.read("src/app.cpp"), UNFORMATTED_SOURCE);
    assert_eq!(p.read("include/app/app.hpp"), UNFORMATTED_HEADER);
    for run in tools.runs() {
        assert!(run.has("--dry-run") && run.has("--Werror") && !run.has("-i"), "{:?}", run.args);
    }

    p.fracht("fmt").clang_tools(&tools).assert().success();
    let clean = p
        .fracht("fmt --check")
        .clang_tools(&tools)
        .assert()
        .success()
        .stderr_has("Checked 4 files; none needs formatting");
    assert_eq!(clean.stdout(), "");
}

#[test]
fn fmt_refuses_a_clang_format_the_manifest_does_not_accept() {
    let p = package("app")
        .file("Fracht.toml", WITH_FORMAT_REQUIREMENT)
        .file("src/app.cpp", UNFORMATTED_SOURCE)
        .build();
    let old = p.install_tools(clang_tools("17.0.6"));
    p.fracht("fmt")
        .clang_tools(&old)
        .assert()
        .failure()
        .stderr_has(
            "error: clang-format 17.0.6 does not satisfy the requirement `>=18, <19` in Fracht.toml",
        )
        .stderr_has(
            "found at [..]/clang-format; install a matching version or set CLANG_FORMAT to one",
        );
    assert!(old.runs().is_empty());
    assert_eq!(p.read("src/app.cpp"), UNFORMATTED_SOURCE);

    let matching = p.install_tools(clang_tools("18.1.8"));
    p.fracht("fmt").clang_tools(&matching).assert().success();
    p.fracht("fmt --check").clang_tools(&matching).assert().success();
}

#[test]
fn fmt_finds_clang_format_on_the_path_and_explains_when_there_is_none() {
    let p = package("app").build();
    let tools = p.install_tools(clang_tools("18.1.8"));
    p.fracht("fmt").env("PATH", tools.dir()).assert().success().stderr_has("Formatted 4 files");

    p.fracht("fmt")
        .env("PATH", p.root())
        .assert()
        .failure()
        .stderr_has("error: clang-format not found")
        .stderr_has("looked for `clang-format` in PATH; set CLANG_FORMAT to point to it");
    p.fracht("fmt")
        .env("PATH", tools.dir())
        .env("CLANG_FORMAT", "/no/such/clang-format")
        .assert()
        .failure()
        .stderr_has("error: CLANG_FORMAT is set to `/no/such/clang-format`, which does not exist");
}

#[test]
fn fmt_outside_a_package_explains() {
    project()
        .build()
        .fracht("fmt")
        .assert()
        .failure()
        .stderr_has("error: no Fracht.toml in [..] or any directory above it");
}

#[test]
fn tidy_checks_each_source_of_the_package_once_and_none_of_its_dependencies() {
    let p =
        package("app").file("src/main.cpp", "int main() { return 0; } // TIDY_WARNING\n").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let tools = p.install_tools(clang_tools("18.1.8"));
    p.fracht("tidy")
        .toolchain(&gcc)
        .clang_tools(&tools)
        .assert()
        .success()
        .stderr_has("Checked src/app.cpp")
        .stderr_has("Checked tests/app_test.cpp")
        .stdout_has("[..]/src/main.cpp:1:29: warning: marker found [fake-warning]");

    assert_eq!(tools.tidied_sources(), ["app.cpp", "app_test.cpp", "main.cpp"]);
    assert!(gcc.compilations().is_empty(), "`tidy` compiles nothing");
    assert!(p.read("build/compile_commands.json").contains("gtest-all.cc"));

    let build_dir = p.root().join("build");
    for run in tools.runs() {
        assert_eq!(run.program, "clang-tidy");
        assert_eq!(run.value_of("-p"), build_dir.to_str());
        assert_eq!(run.cwd, p.root());
        assert!(run.has("--extra-arg=-Wno-unknown-warning-option"), "{:?}", run.args);
        assert!(!run.args.iter().any(|arg| arg.contains("fix")), "{:?}", run.args);
    }
}

#[test]
fn tidy_passes_no_gcc_workaround_when_the_compiler_is_clang() {
    let p = package("app").build();
    let clang = p.install(fakecc::clang("18.1.0"));
    let tools = p.install_tools(clang_tools("18.1.8"));
    p.fracht("tidy -j 1").toolchain(&clang).clang_tools(&tools).assert().success();

    let runs = tools.runs();
    assert_eq!(runs.len(), 3);
    assert!(runs.iter().all(|run| !run.args.iter().any(|arg| arg.starts_with("--extra-arg"))));
}

#[test]
fn tidy_restricts_itself_to_the_files_named() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let tools = p.install_tools(clang_tools("18.1.8"));
    p.fracht("tidy src/app.cpp ./tests/../tests/app_test.cpp")
        .toolchain(&gcc)
        .clang_tools(&tools)
        .assert()
        .success()
        .stderr_lacks("main.cpp");
    assert_eq!(tools.tidied_sources(), ["app.cpp", "app_test.cpp"]);

    p.fracht("-C src tidy main.cpp").toolchain(&gcc).clang_tools(&tools).assert().success();
    assert_eq!(tools.tidied_sources(), ["app.cpp", "app_test.cpp", "main.cpp"]);

    let runs_before = tools.runs().len();
    p.fracht("tidy include/app/app.hpp")
        .toolchain(&gcc)
        .clang_tools(&tools)
        .assert()
        .failure()
        .stderr_has("error: include/app/app.hpp is not a source file of package `app`")
        .stderr_has("headers are checked through the sources that include them");
    assert_eq!(tools.runs().len(), runs_before);
}

#[test]
fn tidy_fails_when_clang_tidy_reports_an_error_and_still_checks_the_rest() {
    let p = package("app").file("src/main.cpp", "int main() { TIDY_ERROR }\n").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let tools = p.install_tools(clang_tools("18.1.8"));
    p.fracht("tidy")
        .toolchain(&gcc)
        .clang_tools(&tools)
        .assert()
        .failure()
        .stdout_has("[..]/src/main.cpp:1:14: error: marker found [fake-error]")
        .stderr_has("error: clang-tidy reported errors in 1 of 3 files")
        .stderr_has("  src/main.cpp")
        .stderr_lacks("  src/app.cpp\n");
    assert_eq!(tools.tidied_sources(), ["app.cpp", "app_test.cpp", "main.cpp"]);
}

#[test]
fn tidy_fix_collects_the_fixes_and_applies_them_once_at_the_end() {
    let p = package("app")
        .file("src/main.cpp", "int main() { return 0; } // TIDY_WARNING\n")
        .file("src/extra.cpp", "int extra() { return 1; } // TIDY_WARNING\n")
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let tools = p.install_tools(clang_tools("18.1.8"));
    p.fracht("tidy --fix")
        .toolchain(&gcc)
        .clang_tools(&tools)
        .assert()
        .success()
        .stderr_has("Applying the fixes clang-tidy suggested");

    let runs = tools.runs();
    let (apply, tidy_runs) = runs.split_last().unwrap();
    assert_eq!(apply.program, "clang-apply-replacements");
    assert_eq!(tidy_runs.len(), 4);
    let mut fixes_files = Vec::new();
    for run in tidy_runs {
        assert_eq!(run.program, "clang-tidy", "nothing is applied before every check is done");
        assert!(!run.has("--fix") && !run.has("-fix"), "{:?}", run.args);
        let export = run.args.iter().find_map(|arg| arg.strip_prefix("--export-fixes=")).unwrap();
        let (dir, file) = export.rsplit_once('/').unwrap();
        assert_eq!(apply.args, [dir]);
        assert!(dir.starts_with(p.root().join("build").to_str().unwrap()), "{dir}");
        fixes_files.push(file.to_owned());
    }
    fixes_files.sort();
    assert_eq!(fixes_files, ["0.yaml", "1.yaml", "2.yaml", "3.yaml"]);

    assert_eq!(p.read("src/main.cpp"), "int main() { return 0; } // TIDY_FIXED\n");
    assert_eq!(p.read("src/extra.cpp"), "int extra() { return 1; } // TIDY_FIXED\n");
    assert!(!std::path::Path::new(&apply.args[0]).exists(), "the collected fixes are removed");
}

#[cfg(unix)]
#[test]
fn tidy_fix_checks_and_fixes_no_file_behind_a_link_out_of_the_package() {
    let p =
        package("app").file("src/main.cpp", "int main() { return 0; } // TIDY_WARNING\n").build();
    p.write("../outside/shared.cpp", "int shared() { return 1; } // TIDY_WARNING\n");
    std::os::unix::fs::symlink("../../outside", p.root().join("src/shared")).unwrap();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let tools = p.install_tools(clang_tools("18.1.8"));
    p.fracht("tidy --fix")
        .toolchain(&gcc)
        .clang_tools(&tools)
        .assert()
        .success()
        .stderr_lacks("shared.cpp")
        .stderr_has(
            "note: `src/shared` of package `app` is a symbolic link that leads out of the \
             package and is not followed; the files behind it are not compiled",
        )
        .stderr_has("Applying the fixes clang-tidy suggested");
    assert_eq!(p.read("../outside/shared.cpp"), "int shared() { return 1; } // TIDY_WARNING\n");
    assert_eq!(p.read("src/main.cpp"), "int main() { return 0; } // TIDY_FIXED\n");
}

#[test]
fn tidy_fix_with_nothing_to_fix_applies_nothing() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let tools = p.install_tools(clang_tools("18.1.8"));
    p.fracht("tidy --fix")
        .toolchain(&gcc)
        .clang_tools(&tools)
        .assert()
        .success()
        .stderr_has("note: clang-tidy suggested no fixes");
    assert!(tools.runs().iter().all(|run| run.program == "clang-tidy"));
}

#[test]
fn tidy_fix_without_clang_apply_replacements_stops_before_running_anything() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let tools = p.install_tools(clang_tools("18.1.8"));
    p.fracht("tidy --fix")
        .toolchain(&gcc)
        .env("CLANG_TIDY", tools.clang_tidy())
        .env("PATH", p.root())
        .assert()
        .failure()
        .stderr_has("error: clang-apply-replacements not found")
        .stderr_has(
            "looked for `clang-apply-replacements` in PATH; set CLANG_APPLY_REPLACEMENTS to point to it",
        );
    assert!(tools.runs().is_empty());

    p.fracht("tidy")
        .toolchain(&gcc)
        .env("PATH", p.root())
        .assert()
        .failure()
        .stderr_has("error: clang-tidy not found");
}

#[test]
fn tidy_refuses_a_clang_tidy_the_manifest_does_not_accept() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dev-dependencies]\ngoogletest = \"1\"\n\n[tools]\nclang-tidy = \"19\"\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let tools = p.install_tools(clang_tools("18.1.8"));
    p.fracht("tidy")
        .toolchain(&gcc)
        .clang_tools(&tools)
        .assert()
        .failure()
        .stderr_has(
            "error: clang-tidy 18.1.8 does not satisfy the requirement `^19` in Fracht.toml",
        )
        .stderr_has(
            "found at [..]/clang-tidy; install a matching version or set CLANG_TIDY to one",
        );
    assert!(tools.runs().is_empty());
}

#[test]
fn doctor_describes_an_old_gcc_and_the_package_it_can_only_partly_serve() {
    let p = package("app").file("Fracht.toml", CXX11_PACKAGE).build();
    let gcc = p.install(fakecc::gcc("4.4.7"));
    let tools = p.install_tools(clang_tools("18.1.8"));
    p.fracht("doctor")
        .toolchain(&gcc)
        .clang_tools(&tools)
        .assert()
        .success()
        .stdout_has(concat!("fracht ", env!("CARGO_PKG_VERSION")))
        .stdout_has("  platform  [..]")
        .stdout_has("  home      [..]/home/.fracht")
        .stdout_has("  c++        [..]/gcc-4.4.7/g++")
        .stdout_has("  identity   GCC 4.4.7")
        .stdout_has("  target     x86_64-pc-linux-gnu")
        .stdout_has("  standards  C++98, C++11 (draft only, -std=c++0x)")
        .stdout_has("  cc         [..]/gcc-4.4.7/gcc")
        .stdout_has("  ar         [..]/gcc-4.4.7/ar")
        .stdout_has("  clang-format              18.1.8[..]/clang-format")
        .stdout_has("  clang-tidy                18.1.8[..]/clang-tidy")
        .stdout_has("  clang-apply-replacements  18.1.8[..]/clang-apply-replacements")
        .stdout_has("  name     app")
        .stdout_has("  cxx-std  C++11, supported by GCC 4.4.7 only as a draft (-std=c++0x)")
        .stdout_has("  clangd needs `--query-driver=[..]/gcc-4.4.7/*` to find the system headers of GCC 4.4.7")
        .stdout_lacks("Problems");
}

#[test]
fn doctor_fails_when_the_compiler_or_a_tool_is_not_what_the_package_requires() {
    let p = package("app").file("Fracht.toml", WITH_FORMAT_REQUIREMENT).build();
    let gcc = p.install(fakecc::gcc("4.4.7"));
    let tools = p.install_tools(clang_tools("17.0.6"));
    p.fracht("doctor")
        .toolchain(&gcc)
        .clang_tools(&tools)
        .assert()
        .failure()
        .stdout_has("  cxx-std   C++17, not supported by GCC 4.4.7")
        .stdout_has("  requires  clang-format >=18, <19: not satisfied by 17.0.6 at [..]/clang-format")
        .stdout_has("Problems")
        .stdout_has("  GCC 4.4.7 ([..]/g++) does not support C++17, which package `app` requires")
        .stdout_has("  clang-format 17.0.6 ([..]) does not satisfy the requirement `>=18, <19` in Fracht.toml");

    let matching = p.install_tools(clang_tools("18.1.8"));
    let new_gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("doctor")
        .toolchain(&new_gcc)
        .clang_tools(&matching)
        .assert()
        .success()
        .stdout_has("  standards  C++98, C++11, C++14, C++17, C++20, C++23")
        .stdout_has("  cxx-std   C++17, supported by GCC 13.2.0")
        .stdout_has("  requires  clang-format >=18, <19: found 18.1.8");
}

#[test]
fn doctor_without_a_compiler_fails_and_names_what_each_missing_tool_is_for() {
    let p = package("app").build();
    p.fracht("doctor")
        .env("PATH", p.root())
        .assert()
        .failure()
        .stdout_has("Compiler")
        .stdout_has("  no C++ compiler found")
        .stdout_has("    looked for c++, g++ and clang++ in PATH; set CXX to choose one")
        .stdout_has("  clang-format              not found; `fracht fmt` needs it")
        .stdout_has("  clang-tidy                not found; `fracht tidy` needs it")
        .stdout_has("  clang-apply-replacements  not found; `fracht tidy --fix` needs it")
        .stdout_has("  cmake                     not found; packages built with CMake need it")
        .stdout_has("  git                       not found; git dependencies need it")
        .stdout_has("  cxx-std  C++17")
        .stdout_has("Problems")
        .stdout_lacks("clangd");
}

#[test]
fn doctor_works_outside_a_package() {
    let p = project().build();
    let clang = p.install(fakecc::clang("18.1.0"));
    p.fracht("doctor")
        .toolchain(&clang)
        .assert()
        .success()
        .stdout_has("  identity   Clang 18.1.0")
        .stdout_has("  standards  C++98, C++11, C++14, C++17, C++20, C++23, C++26")
        .stdout_lacks("Package")
        .stdout_lacks("clangd")
        .stdout_lacks("Problems");
}

#[test]
fn doctor_names_the_build_settings_of_the_environment_that_builds_do_not_get() {
    let p = project().build();
    let clang = p.install(fakecc::clang("18.1.0"));
    p.fracht("doctor")
        .toolchain(&clang)
        .env("CPATH", "/secret/include")
        .env("CFLAGS", "-O3")
        .assert()
        .success()
        .stdout_has("Environment")
        .stdout_has("  CFLAGS, CPATH: set, but builds do not get them")
        .stdout_has(
            "  flags belong in the profile or the manifest; see [..]environment-variables[..]",
        )
        .stdout_lacks("/secret/include")
        .stdout_lacks("-O3");
    p.fracht("doctor").toolchain(&clang).assert().success().stdout_lacks("Environment");
}

#[test]
fn doctor_reports_a_broken_manifest_instead_of_stopping_at_it() {
    let p = project().file("Fracht.toml", "[package]\nname = \"app\"\n").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("doctor")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stdout_has("  identity   GCC 13.2.0")
        .stdout_has("Package")
        .stdout_has("  [..]Fracht.toml: [..]");
}
