//! Workspaces: several packages under one top manifest share one lockfile
//! and one build directory; commands at the top act on every member, `-p`
//! picks members, and inside a member a command acts on that member.

use fracht_core::archive;
use fracht_testkit::fakecc::{self, Toolchain};
use fracht_testkit::{Project, ProjectBuilder, Registry, project, registry};

const TOP: &str = "[workspace]\nmembers = [\"app\", \"libs/*\"]\n\n\
                   [workspace.package]\nversion = \"0.4.0\"\ncxx-std = \"17\"\nlicense = \"MIT\"\n\n\
                   [workspace.dependencies]\nfmt = \"10\"\n";

const APP: &str = "[package]\nname = \"app\"\nversion.workspace = true\ncxx-std.workspace = true\n\n\
                   [dependencies]\ncore = { path = \"../libs/core\" }\nfmt = { workspace = true }\n";

const CORE: &str = "[package]\nname = \"core\"\nversion = { workspace = true }\n\
                    cxx-std = { workspace = true }\nlicense = { workspace = true }\n\n\
                    [dependencies]\nfmt = { workspace = true }\n";

const TEXT: &str = "[package]\nname = \"text\"\nversion = \"1.0.0\"\ncxx-std = \"14\"\n";

/// A library in `dir` whose one function is `name()`, with a test.
fn library(builder: ProjectBuilder, dir: &str, name: &str, manifest: &str) -> ProjectBuilder {
    builder
        .file(&format!("{dir}/Fracht.toml"), manifest)
        .file(
            &format!("{dir}/include/{name}/{name}.hpp"),
            &format!("#pragma once\nint {name}();\n"),
        )
        .file(
            &format!("{dir}/src/{name}.cpp"),
            &format!("#include \"{name}/{name}.hpp\"\nint {name}() {{ return 1; }}\n"),
        )
        .file(&format!("{dir}/tests/{name}_test.cpp"), "int main() {}\n")
}

/// A virtual top over an application and two libraries; the application and
/// `core` take `fmt` from the top, which the registry has.
fn shop() -> (Project, Registry) {
    let builder = project()
        .file("Fracht.toml", TOP)
        .file("app/Fracht.toml", APP)
        .file("app/include/app/app.hpp", "#pragma once\n")
        .file("app/tests/.keep", "")
        .file(
            "app/src/main.cpp",
            "#include \"core/core.hpp\"\nint main() { return core() - 1; }\n",
        );
    let builder = library(builder, "libs/core", "core", CORE);
    let p = library(builder, "libs/text", "text", TEXT).build();
    let registry = registry().package("fmt", "10.2.1").package("fmt", "9.1.0").publish(&p);
    (p, registry)
}

fn gcc(p: &Project) -> Toolchain {
    p.install(fakecc::gcc("13.2.0"))
}

const LOCK: &str = "# Written by fracht. Commit this file; do not edit it by hand.\nversion = 1\n\n\
                    [[package]]\nname = \"app\"\nversion = \"0.4.0\"\n\n\
                    [[package]]\nname = \"core\"\nversion = \"0.4.0\"\n\n";

#[test]
fn the_top_builds_every_member_with_one_lockfile_and_compiles_shared_dependencies_once() {
    let (p, _registry) = shop();
    let gcc = gcc(&p);
    let built = p.fracht("build").toolchain(&gcc).assert().success();
    let lock = p.read("Fracht.lock");
    assert!(lock.starts_with(LOCK), "{lock}");
    assert!(lock.contains("name = \"fmt\"\nversion = \"10.2.1\""), "{lock}");
    assert!(!p.root().join("app/Fracht.lock").exists());
    assert!(!p.root().join("app/build").exists());

    let fmt = gcc
        .compilations()
        .into_iter()
        .filter(|call| call.value_of("-c").unwrap().ends_with("fmt.cpp"))
        .count();
    assert_eq!(fmt, 1, "{}", built.stderr());
    let objects: Vec<String> = gcc
        .compilations()
        .into_iter()
        .map(|call| call.value_of("-o").unwrap().to_owned())
        .collect();
    let in_build = |part: &str| objects.iter().any(|object| object.contains(part));
    assert!(in_build("/project/build/dev/deps/fmt-10.2.1-"), "{objects:?}");
    assert!(in_build("/project/build/dev/app/"), "{objects:?}");
    assert!(in_build("/project/build/dev/text/"), "{objects:?}");
    assert!(p.root().join("build/dev/app/bin/app").is_file());

    let database = p.read("build/compile_commands.json");
    for source in ["app/src/main.cpp", "libs/core/src/core.cpp", "libs/text/src/text.cpp"] {
        assert!(database.contains(source), "{source}: {database}");
    }
    assert!(!p.root().join("app/build").exists());
}

#[test]
fn a_member_and_dash_p_resolve_the_whole_workspace_into_the_same_lockfile() {
    let (p, _registry) = shop();
    let gcc = gcc(&p);
    p.fracht("build").toolchain(&gcc).assert().success();
    let everything = p.read("Fracht.lock");

    for (dir, command) in [(".", "build -p text"), ("libs/text", "build"), ("app", "build")] {
        std::fs::remove_file(p.root().join("Fracht.lock")).unwrap();
        gcc.clear_invocations();
        p.fracht(command).dir(p.root().join(dir)).toolchain(&gcc).assert().success();
        assert_eq!(p.read("Fracht.lock"), everything, "{command} in {dir}");
    }
    gcc.clear_invocations();
    p.fracht("build").dir(p.root().join("libs/text")).toolchain(&gcc).assert().success();
    assert!(gcc.compilations().is_empty(), "{:?}", gcc.compiled_sources());

    p.fracht("build --locked").toolchain(&gcc).assert().success();
    p.write("Fracht.toml", &TOP.replace("fmt = \"10\"", "fmt = \"9\""));
    p.fracht("build --locked -p text")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("[..]--locked[..]");
}

#[test]
fn members_that_need_different_versions_of_a_package_conflict() {
    let (p, _registry) = shop();
    p.write("libs/text/Fracht.toml", &format!("{TEXT}\n[dependencies]\nfmt = \"9\"\n"));
    let gcc = gcc(&p);
    p.fracht("build -p text")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("Because text 1.0.0 depends on fmt ^9 and app 0.4.0 depends on fmt ^10, [..]")
        .stderr_has("And because the workspace depends on app =0.4.0 and text =1.0.0, [..]");
}

#[test]
fn a_package_below_the_top_that_is_no_member_is_an_error() {
    let (p, _registry) = shop();
    p.write("tools/gen/Fracht.toml", TEXT.replace("text", "gen").as_str());
    p.write("tools/gen/src/main.cpp", "int main() {}\n");
    p.write("tools/gen/include/.keep", "");
    p.write("tools/gen/tests/.keep", "");
    p.fracht("build").dir(p.root().join("tools/gen")).assert().failure().stderr_has(
        "[..]tools/gen is below the workspace in [..], but is neither a member nor excluded",
    );
    p.write(
        "Fracht.toml",
        &TOP.replace(
            "members = [\"app\", \"libs/*\"]",
            "members = [\"app\", \"libs/*\"]\nexclude = [\"tools\"]",
        ),
    );
    let gcc = gcc(&p);
    p.fracht("build").dir(p.root().join("tools/gen")).toolchain(&gcc).assert().success();
    assert!(p.root().join("tools/gen/build/dev/bin/gen").is_file());
}

#[test]
fn a_nested_workspace_is_an_error() {
    let (p, _registry) = shop();
    p.write("libs/text/Fracht.toml", &format!("{TEXT}\n[workspace]\nmembers = []\n"));
    p.fracht("build")
        .assert()
        .failure()
        .stderr_has("error: the workspace in [..]/libs/text is a member of the workspace in [..]")
        .stderr_has("  a workspace cannot hold another: remove [workspace] from [..]/libs/text/Fracht.toml, or add \"libs/text\" to `exclude` under [workspace] in [..]/Fracht.toml");
}

#[test]
fn run_needs_one_program_and_test_reports_each_member() {
    let (p, _registry) = shop();
    let gcc = gcc(&p);
    p.fracht("run").toolchain(&gcc).assert().success().stdout_has("fake program app");
    p.write("libs/text/src/main.cpp", "int main() {}\n");
    p.fracht("run")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("the selected members of the workspace have several programs: [..]")
        .stderr_has("  choose one with `fracht run -p <member>` or `fracht run --bin <name>`");
    p.fracht("run -p text").toolchain(&gcc).assert().success().stdout_has("fake program text");
    p.fracht("run")
        .dir(p.root().join("libs/text"))
        .toolchain(&gcc)
        .assert()
        .success()
        .stdout_has("fake program text");

    p.fracht("test")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("[..]Testing member `core`[..]")
        .stderr_has("[..]Testing member `text`[..]")
        .stdout_has("fake program core-tests")
        .stdout_has("fake program text-tests");
}

#[test]
fn features_need_one_member() {
    let (p, _registry) = shop();
    p.fracht("build --features x")
        .assert()
        .failure()
        .stderr_has("error: `--features` names features of one package, but 3 members of the workspace are selected\n  choose the member with `-p <name>`");
}

#[test]
fn clean_removes_the_one_build_directory_from_a_member_too() {
    let (p, _registry) = shop();
    let gcc = gcc(&p);
    p.fracht("build").toolchain(&gcc).assert().success();
    p.fracht("clean").dir(p.root().join("app")).assert().success();
    assert!(!p.root().join("build").exists());
}

#[test]
fn tree_add_update_and_remove_work_on_the_workspace() {
    let (p, _registry) = shop();
    p.fracht("tree")
        .assert()
        .success()
        .stdout_has("app 0.4.0")
        .stdout_has("text 1.0.0")
        .stdout_has("[..]fmt 10.2.1[..]");
    p.fracht("tree -p core").assert().success().stdout_has("core 0.4.0").stdout_lacks("text 1.0.0");

    p.fracht("add fmt").dir(p.root().join("libs/text")).assert().success();
    let text = p.read("libs/text/Fracht.toml");
    assert!(text.contains("fmt = { workspace = true }"), "{text}");
    p.fracht("remove fmt -p text").assert().success();
    assert!(!p.read("libs/text/Fracht.toml").contains("fmt"));
    assert!(p.read("Fracht.toml").contains("fmt = \"10\""));

    p.fracht("update").assert().success();
    assert!(p.read("Fracht.lock").contains("10.2.1"));
}

#[test]
fn fmt_and_tidy_act_on_every_member_at_the_top() {
    let (p, _registry) = shop();
    p.write("libs/core/src/core.cpp", "int core() { return 1; } // UNFORMATTED\n");
    p.write("libs/text/src/text.cpp", "int text() { return 1; } // UNFORMATTED\n");
    let tools = p.install_tools(fakecc::clang_tools("18.1.8"));
    let check = p
        .fracht("fmt --check")
        .clang_tools(&tools)
        .assert()
        .failure()
        .stderr_has("error: 2 of 8 files need formatting");
    assert_eq!(check.stdout(), "libs/core/src/core.cpp\nlibs/text/src/text.cpp\n");
    let inside = p
        .fracht("fmt --check")
        .dir(p.root().join("libs/text"))
        .clang_tools(&tools)
        .assert()
        .failure();
    assert_eq!(inside.stdout(), "src/text.cpp\n");

    let gcc = gcc(&p);
    p.fracht("tidy")
        .toolchain(&gcc)
        .clang_tools(&tools)
        .assert()
        .success()
        .stderr_has("Checked src/main.cpp")
        .stderr_has("Checked src/core.cpp")
        .stderr_has("Checked src/text.cpp");
}

#[test]
fn package_of_a_member_writes_out_what_it_takes() {
    let (p, _registry) = shop();
    p.fracht("package -p core").assert().success();
    let bytes = std::fs::read(p.root().join("build/package/core-0.4.0.fracht")).unwrap();
    let entries = archive::unpack(&bytes).unwrap();
    let manifest = entries.iter().find(|entry| entry.path == "Fracht.toml").unwrap();
    let manifest = String::from_utf8(manifest.contents.clone()).unwrap();
    assert!(manifest.contains("version = \"0.4.0\""), "{manifest}");
    assert!(manifest.contains("license = \"MIT\""), "{manifest}");
    assert!(manifest.contains("fmt = { version = \"10\" }"), "{manifest}");
    assert!(!manifest.contains("workspace"), "{manifest}");
}

#[test]
fn root_only_tables_of_a_member_are_ignored_with_a_warning() {
    let (p, _registry) = shop();
    p.write("libs/text/Fracht.toml", &format!("{TEXT}\n[profile.dev]\nopt-level = 2\n"));
    let gcc = gcc(&p);
    p.fracht("build -p text")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("warning: [profile] of member `text` is ignored: in a workspace only the Fracht.toml at its top sets [profile]")
        .stderr_has("  move it to [..]/Fracht.toml, where it applies to every member");
}

#[test]
fn every_command_says_a_warning_about_a_member_once() {
    let (p, _registry) = shop();
    p.write("libs/text/Fracht.toml", &format!("{TEXT}\n[profile.dev]\nopt-level = 2\n"));
    let gcc = gcc(&p);
    let warning = "warning: [profile] of member `text` is ignored";
    let commands = [
        ("add fmt", "libs/text"),
        ("remove fmt", "libs/text"),
        ("add fmt", "libs/text"),
        ("update", "."),
        ("fetch", "."),
        ("tree", "."),
        ("tree", "libs/text"),
        ("build", "."),
        ("build", "libs/text"),
    ];
    for (command, dir) in commands {
        let done = p.fracht(command).dir(p.root().join(dir)).toolchain(&gcc).assert().success();
        let stderr = done.stderr();
        assert_eq!(stderr.matches(warning).count(), 1, "{command} in {dir}: {stderr}");
    }
}

#[test]
fn status_lines_name_files_relative_to_the_directory_or_the_top() {
    let (p, _registry) = shop();
    let gcc = gcc(&p);
    let shown = |command: &str, dir: &str| {
        let done = p.fracht(command).dir(p.root().join(dir)).toolchain(&gcc).assert().success();
        done.stderr().to_string()
    };
    for dir in [".", "app", "libs/core"] {
        let stderr = shown("run -p app", dir);
        assert!(stderr.contains("Running build/dev/app/bin/app\n"), "run in {dir}: {stderr}");
        let stderr = shown("test -p core", dir);
        assert!(
            stderr.contains("Running build/dev/core/bin/core-tests\n"),
            "test in {dir}: {stderr}"
        );
    }
    let stderr = shown("compdb", "libs/core");
    assert!(stderr.contains("Wrote build/compile_commands.json\n"), "{stderr}");
    let stderr = shown("run -p app", "build/dev/app");
    assert!(stderr.contains("Running bin/app\n"), "{stderr}");
}

#[test]
fn metadata_names_the_workspace() {
    let (p, _registry) = shop();
    let top = p.fracht("metadata").assert().success().stdout_json();
    let members = &top["workspace"]["members"];
    assert_eq!(members[0]["name"], "app", "{top}");
    assert_eq!(members.as_array().unwrap().len(), 3, "{top}");
    let member =
        p.fracht("metadata").dir(p.root().join("libs/core")).assert().success().stdout_json();
    assert_eq!(member["package"]["version"], "0.4.0", "{member}");
    assert!(member["workspace"]["directory"].is_string(), "{member}");
}

#[test]
fn metadata_of_a_member_lists_only_what_its_own_graph_reaches() {
    let (p, _registry) = shop();
    p.fracht("fetch").assert().success();
    let names = |dir: &str| {
        let described =
            p.fracht("metadata").dir(p.root().join(dir)).assert().success().stdout_json();
        let listed = described["dependencies"].as_array().unwrap_or_else(|| panic!("{described}"));
        listed
            .iter()
            .map(|dependency| dependency["name"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(names("app"), ["core", "fmt"]);
    assert_eq!(names("libs/core"), ["fmt"]);
    assert!(names("libs/text").is_empty());
    let picked = p.fracht("metadata -p core").assert().success().stdout_json();
    assert_eq!(picked["dependencies"].as_array().unwrap().len(), 1, "{picked}");
}

#[test]
fn bundle_acts_on_one_member() {
    let (p, _registry) = shop();
    let gcc = gcc(&p);
    gcc.link_elf();
    p.fracht("bundle")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: `fracht bundle` acts on one package, but 3 members of the workspace in [..] are selected")
        .stderr_has("  choose one with `-p <name>`, or run the command in its directory; the members are [..]");
    p.fracht("bundle -p app")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Bundled build/dev/app/bundle: 1 program, 0 shared libraries");
    assert!(p.root().join("build/dev/app/bundle/bin/app").is_file());
}

#[test]
fn a_top_that_is_a_package_is_a_member_too() {
    let top = "[package]\nname = \"tool\"\nversion = \"2.0.0\"\ncxx-std = \"17\"\n\n\
               [workspace]\nmembers = [\"libs/*\"]\n";
    let builder = project()
        .file("Fracht.toml", top)
        .file("include/tool/tool.hpp", "#pragma once\n")
        .file("src/main.cpp", "int main() {}\n")
        .file("tests/.keep", "");
    let p = library(builder, "libs/text", "text", TEXT).build();
    let gcc = gcc(&p);
    p.fracht("build").toolchain(&gcc).assert().success();
    assert!(p.root().join("build/dev/tool/bin/tool").is_file());
    assert!(p.root().join("build/dev/text/lib/libtext.a").is_file());
    let lock = p.read("Fracht.lock");
    assert!(lock.contains("name = \"text\"") && lock.contains("name = \"tool\""), "{lock}");
    p.fracht("run -p tool").toolchain(&gcc).assert().success().stdout_has("fake program tool");
}

#[test]
fn conan_of_the_top_reaches_the_members() {
    let top = format!("{TOP}\n[conan]\nconanfile = \"conanfile.txt\"\n");
    let (p, _registry) = shop();
    p.write("Fracht.toml", &top);
    p.write("conanfile.txt", "[requires]\nzlib/1.3.1\n");
    p.write("libs/text/Fracht.toml", &format!("{TEXT}\n[system-dependencies]\nzlib = \">=1.3\"\n"));
    let gcc = gcc(&p);
    let conan = p.install_conan(fakecc::conan("2.35.0"));
    p.fracht("build -p text")
        .dir(p.root().join("libs/text"))
        .toolchain(&gcc)
        .conan(&conan)
        .env("PKG_CONFIG_PATH", "")
        .env("PKG_CONFIG_LIBDIR", "")
        .assert()
        .success()
        .stderr_has("[..]Installing conanfile.txt (Conan 2.35.0)[..]");
    let installs = conan.installs();
    assert_eq!(installs.len(), 1);
    assert_eq!(installs[0].cwd, p.root().canonicalize().unwrap());
    assert!(p.root().join("build/conan").is_dir());

    let out = p.root().canonicalize().unwrap().join("build/conan");
    p.fracht("doctor")
        .dir(p.root().join("libs/text"))
        .toolchain(&gcc)
        .conan(&conan)
        .env("PKG_CONFIG_PATH", "")
        .env("PKG_CONFIG_LIBDIR", "")
        .assert()
        .success()
        .stdout_has(&format!(
            "  conan    conanfile.txt: installed and current in {}",
            out.display()
        ))
        .stdout_has(&format!("  system   zlib >=1.3: found 1.3.1 at {}/zlib.pc", out.display()));
}

#[test]
fn a_missing_conan_names_the_workspace_and_says_what_to_do() {
    let top = format!("{TOP}\n[conan]\nconanfile = \"conanfile.txt\"\n");
    let (p, _registry) = shop();
    p.write("Fracht.toml", &top);
    p.write("conanfile.txt", "[requires]\nzlib/1.3.1\n");
    let gcc = gcc(&p);
    let here = p.root().display().to_string();
    p.fracht("build")
        .toolchain(&gcc)
        .env("CONAN", "/nonexistent")
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: the workspace in {here} has [conan], but CONAN is set to `/nonexistent`, which does not exist"
        ))
        .stderr_has("  set CONAN to a program that exists, or unset it to use the one in PATH");
}

#[test]
fn new_and_init_in_a_workspace_take_what_the_top_sets() {
    let (p, _registry) = shop();
    p.fracht("new libs/shapes --lib --vcs none").assert().success().stderr_has(
        "note: `shapes` is a member of the workspace in [..]; it shares its Fracht.lock and build/",
    );
    let manifest = p.read("libs/shapes/Fracht.toml");
    for line in [
        "version = { workspace = true }\n",
        "cxx-std = { workspace = true }\n",
        "license = { workspace = true }\n",
    ] {
        assert!(manifest.contains(line), "{manifest}");
    }
    let gcc = gcc(&p);
    p.fracht("build -p shapes").toolchain(&gcc).assert().success();
    let described = p.fracht("metadata -p shapes").assert().success().stdout_json();
    assert_eq!(described["package"]["version"], "0.4.0", "{described}");

    p.fracht("new libs/old --lib --vcs none --cxx-std 14 --license Apache-2.0").assert().success();
    let manifest = p.read("libs/old/Fracht.toml");
    assert!(manifest.contains("version = { workspace = true }\n"), "{manifest}");
    assert!(manifest.contains("cxx-std = \"14\"\n"), "{manifest}");
    assert!(manifest.contains("license = \"Apache-2.0\"\n"), "{manifest}");

    p.write("libs/plain/src/plain.cpp", "int plain() { return 1; }\n");
    p.fracht("init libs/plain --vcs none").assert().success();
    assert!(p.read("libs/plain/Fracht.toml").contains("version = { workspace = true }\n"));

    p.fracht("new tools/gen --vcs none")
        .assert()
        .success()
        .stderr_has("warning: `gen` is below the workspace in [..] but not one of its members, so commands in it fail");
    assert!(p.read("tools/gen/Fracht.toml").contains("version = \"0.1.0\"\n"));
}

/// A virtual top with `tables` over `app`, which uses `core` by path, and
/// the libraries `core` and `text`.
fn with_libraries(tables: &str, core: &str) -> Project {
    let top = format!(
        "[workspace]\nmembers = [\"app\", \"libs/*\"]\n\n\
         [workspace.package]\nversion = \"0.4.0\"\ncxx-std = \"17\"\n\n{tables}"
    );
    let app = "[package]\nname = \"app\"\nversion.workspace = true\ncxx-std.workspace = true\n\n\
               [dependencies]\ncore = { path = \"../libs/core\" }\n";
    let core = format!(
        "[package]\nname = \"core\"\nversion.workspace = true\ncxx-std.workspace = true\n\n{core}"
    );
    let builder = project()
        .file("Fracht.toml", &top)
        .file("app/Fracht.toml", app)
        .file("app/include/app/app.hpp", "#pragma once\n")
        .file("app/src/main.cpp", "int main() {}\n")
        .file("app/tests/app_test.cpp", "int main() {}\n");
    let builder = library(builder, "libs/core", "core", &core);
    library(builder, "libs/text", "text", TEXT).build()
}

const SHARED_CORE: &str = "[libraries]\nshared = [\"core\"]\n";

#[test]
fn the_libraries_of_the_top_decide_for_every_member() {
    let p = with_libraries(SHARED_CORE, "");
    let gcc = gcc(&p);
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("     Linking libcore.so.0.4");
    let app_lib = p.root().join("build/dev/app/lib");
    let app_link = gcc.link_of("dev/app/bin/app").args.join(" ");
    assert!(
        app_link.contains(&format!(
            "{}/libcore.so.0.4 -Wl,-rpath,{}",
            app_lib.display(),
            app_lib.display()
        )),
        "{app_link}"
    );
    let own = gcc.link_of("dev/core/lib/libcore.so.0.4").args.join(" ");
    assert!(own.starts_with("-shared -Wl,-soname,libcore.so.0.4 "), "{own}");
    let text = gcc.compilation_of("text.cpp");
    assert!(!text.has("-fPIC"), "the graph of `text` has no shared package");

    for (dir, command) in [(".", "build -p app"), ("app", "build")] {
        gcc.clear_invocations();
        std::fs::remove_dir_all(p.root().join("build")).unwrap();
        p.fracht(command).dir(p.root().join(dir)).toolchain(&gcc).assert().success();
        let link = gcc.link_of("dev/app/bin/app").args.join(" ");
        assert_eq!(link, app_link, "{command} in {dir}");
    }
    gcc.clear_invocations();
    p.fracht("build").dir(p.root().join("libs/core")).toolchain(&gcc).assert().success();
    let own_again = gcc.link_of("dev/core/lib/libcore.so.0.4").args.join(" ");
    assert_eq!(own_again, own, "in its own directory `core` is the shared root");

    p.fracht("tree -p app")
        .assert()
        .success()
        .stdout_has("└── core 0.4.0 ([..]) shared library: named in `shared` under [libraries]");
    let app = p.fracht("metadata -p app").assert().success().stdout_json();
    assert_eq!(app["dependencies"][0]["library"]["kind"], "shared", "{app}");
    assert!(app["workspace"]["members"].is_array(), "{app}");
    let core =
        p.fracht("metadata").dir(p.root().join("libs/core")).assert().success().stdout_json();
    assert_eq!(core["package"]["library"]["kind"], "shared", "{core}");
    let file = if cfg!(target_os = "macos") { "libcore.0.4.dylib" } else { "libcore.so.0.4" };
    assert_eq!(
        core["package"]["library"]["path"],
        p.root().join("build/dev/core/lib").join(file).display().to_string(),
        "{core}"
    );
}

#[test]
fn libraries_of_a_member_and_names_of_no_member_are_warned_about_once() {
    let p = with_libraries(
        "[libraries]\nshared = [\"core\", \"text\", \"nosuch\"]\n",
        "[libraries]\nshared = [\"core\"]\n",
    );
    let gcc = gcc(&p);
    let built = p.fracht("build").toolchain(&gcc).assert().success().stderr_has(
        "warning: [libraries] of member `core` is ignored: in a workspace only the Fracht.toml at its top sets [libraries]",
    );
    let stderr = built.stderr();
    assert_eq!(
        stderr
            .matches("`nosuch` under [libraries] is no package of any member of the workspace")
            .count(),
        1,
        "{stderr}"
    );
    assert!(
        !stderr.contains("`text` under [libraries]"),
        "text is a package of its own graph: {stderr}"
    );
    assert_eq!(stderr.matches("[libraries] of").count(), 1, "one message for core: {stderr}");
    assert!(
        gcc.link_of("dev/text/lib/libtext.so.1").args.join(" ").contains("-soname,libtext.so.1")
    );
}

#[test]
fn a_static_package_in_two_images_names_the_member_and_the_top() {
    let p = with_libraries(SHARED_CORE, "[dependencies]\ntext = { path = \"../text\" }\n");
    let manifest = p.read("app/Fracht.toml");
    p.write("app/Fracht.toml", &format!("{manifest}text = {{ path = \"../libs/text\" }}\n"));
    let gcc = gcc(&p);
    p.fracht("build -p app").toolchain(&gcc).assert().failure().stderr_has(&format!(
        "error: package `text` is a static library that both the programs of `app` and the shared library of `core` would link in, \
         so its code and its global variables would exist twice in one running program\n  \
         build `text` as a shared library too: add it to `shared` under [libraries] of {}: shared = [\"core\", \"text\"]",
        p.root().canonicalize().unwrap().join("Fracht.toml").display()
    ));
}

#[test]
fn a_shared_member_is_no_unknown_name_for_a_member_that_does_not_use_it() {
    let p = with_libraries("[libraries]\nshared = [\"core\", \"nosuch\"]\n", "");
    let gcc = gcc(&p);
    for (dir, command) in [(".", "build -p text"), ("libs/text", "build"), ("libs/text", "tree")] {
        let done = p.fracht(command).dir(p.root().join(dir)).toolchain(&gcc).assert().success();
        let stderr = done.stderr();
        assert!(!stderr.contains("`core` under [libraries]"), "{command} in {dir}: {stderr}");
        assert_eq!(
            stderr.matches("`nosuch` under [libraries] is no package of any member").count(),
            usize::from(!command.starts_with("tree")),
            "{command} in {dir}: {stderr}"
        );
    }
}

#[test]
fn conan_of_a_path_dependency_that_two_members_use_is_noted_once_naming_the_top() {
    let p = with_libraries("", "[dependencies]\nlow = { path = \"../../../low\" }\n");
    let app = p.read("app/Fracht.toml");
    p.write("app/Fracht.toml", &format!("{app}low = {{ path = \"../../low\" }}\n"));
    p.write(
        "../low/Fracht.toml",
        "[package]\nname = \"low\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
         [conan]\nconanfile = \"conanfile.txt\"\n",
    );
    p.write("../low/conanfile.txt", "[requires]\nzlib/1.3.1\n");
    p.write("../low/include/low/low.hpp", "#pragma once\n");
    p.write("../low/src/low.cpp", "\n");
    let gcc = gcc(&p);
    let built = p.fracht("build").toolchain(&gcc).assert().success();
    let stderr = built.stderr();
    assert_eq!(stderr.matches("[conan] of package `low` is not used").count(), 1, "{stderr}");
    assert!(
        stderr.contains(&format!(
            "note: [conan] of package `low` is not used: only the [conan] at the top of the workspace installs anything\n  \
             have the [conan] of {} install what `low` needs under [system-dependencies]",
            p.root().canonicalize().unwrap().join("Fracht.toml").display()
        )),
        "{stderr}"
    );
}
