//! Workspaces: several packages under one top manifest share one lockfile
//! and one build directory; commands at the top act on every member, `-p`
//! picks members, and inside a member a command acts on that member.

use fracht_core::archive;
use fracht_testkit::fakecc::{self, Invocation, Toolchain};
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

/// What the compiler and the archiver wrote since the invocations were
/// last cleared, besides finding out what they are.
fn outputs(toolchain: &Toolchain) -> Vec<String> {
    let calls = toolchain.invocations().into_iter();
    let written = calls.filter_map(|call| {
        let archived = call.args.first().is_some_and(|arg| arg == "rcs");
        if archived { call.args.get(1).cloned() } else { call.value_of("-o").map(str::to_owned) }
    });
    written
        .map(|path| path.rsplit_once("/build/").map_or(path.clone(), |(_, below)| below.to_owned()))
        .collect()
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
fn what_a_member_printed_is_repeated_once_per_command() {
    let (p, _registry) = shop();
    let core = format!(
        "{CORE}\n[[generate]]\nname = \"gen\"\ntool = \"gen\"\nfor-each = \"data/*.txt\"\n\
         args = [\"${{input}}\", \"-o\", \"${{output}}\"]\noutputs = [\"${{stem}}.hpp\"]\n"
    );
    p.write("libs/core/Fracht.toml", &core);
    p.write("libs/core/data/a.txt", "// fakegen prints: gen ran for a\n");
    p.write("libs/core/src/core.cpp", "#warning from core\nint core() { return 1; }\n");
    let gcc = gcc(&p);
    let generator = p.install_generator(fakecc::generator("gen"));
    let count = |command: &str, text: &str| {
        let done = p.fracht(command).toolchain(&gcc).generators(&[&generator]).assert().success();
        let stderr = done.stderr().to_string();
        (stderr.matches(text).count(), stderr)
    };
    for command in ["build", "build", "build", "build -p app", "test", "test"] {
        for text in ["gen ran for a", "from core", "Fresh core gen"] {
            let (found, stderr) = count(command, text);
            assert!(found <= 1, "{command}: `{text}` {found} times: {stderr}");
        }
    }
    let (found, stderr) = count("build", "gen ran for a");
    assert_eq!(found, 1, "{stderr}");
    let (found, stderr) = count("build", "from core");
    assert_eq!(found, 1, "{stderr}");

    let json = p.fracht("build --message-format json").toolchain(&gcc).generators(&[&generator]);
    let done = json.assert().success();
    let lines = done.json_lines(true);
    let warnings = lines.iter().filter(|line| line["reason"] == "compiler-message").count();
    assert_eq!(warnings, 1, "{lines:?}");
    let printed = lines.iter().filter(|line| line.to_string().contains("gen ran for a")).count();
    assert_eq!(printed, 1, "{lines:?}");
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
fn a_target_build_of_a_workspace_installs_conan_at_the_top_below_the_target() {
    let top = format!("{TOP}\n[conan]\nconanfile = \"conanfile.txt\"\n");
    let (p, _registry) = shop();
    p.write("Fracht.toml", &top);
    p.write("conanfile.txt", "[requires]\nzlib/1.3.1\n");
    p.write("libs/text/Fracht.toml", &format!("{TEXT}\n[system-dependencies]\nzlib = \">=1.3\"\n"));
    let gcc = gcc(&p);
    let triple = "aarch64-fake-linux-gnu";
    let cross = p.install(fakecc::gcc("13.2.0").cross(triple).target("aarch64-unknown-linux-gnu"));
    let conan = p.install_conan(fakecc::conan("2.35.0"));
    let run = |command: &str, on: &Toolchain| {
        let cmd = p.fracht(command).dir(p.root().join("libs/text"));
        let cmd = if command.contains("--target") { cmd.on_path(&[on]) } else { cmd.toolchain(on) };
        cmd.conan(&conan).env("PKG_CONFIG_PATH", "").env("PKG_CONFIG_LIBDIR", "")
    };
    run("build -p text", &gcc).assert().success();
    run(&format!("build -p text --target {triple}"), &cross).assert().success();
    let installs = conan.installs();
    assert_eq!(installs.len(), 2);
    let top_dir = p.root().canonicalize().unwrap();
    assert_eq!(installs[1].cwd, top_dir);
    assert!(top_dir.join("build/conan").is_dir());
    let target_dir = top_dir.join("build/target").join(triple).join("conan");
    assert!(target_dir.is_dir());
    assert!(!p.root().join("libs/text/build").exists());
    assert!(installs[1].args.join(" ").contains(&format!("-of {}", target_dir.display())));

    conan.clear_invocations();
    run("build -p text", &gcc).assert().success();
    run(&format!("build -p text --target {triple}"), &cross).assert().success();
    assert!(conan.installs().is_empty(), "switching installs nothing");
}

#[test]
fn the_build_profile_of_the_top_reaches_conan_and_is_watched() {
    let top = format!(
        "{TOP}\n[conan]\nconanfile = \"conanfile.txt\"\nprofile = \"arm\"\nbuild-profile = \"x86\"\n"
    );
    let (p, _registry) = shop();
    p.write("Fracht.toml", &top);
    p.write("conanfile.txt", "[requires]\nzlib/1.3.1\n");
    p.write("libs/text/Fracht.toml", &format!("{TEXT}\n[system-dependencies]\nzlib = \">=1.3\"\n"));
    let gcc = gcc(&p);
    let conan = p.install_conan(fakecc::conan("2.35.0"));
    let build = || {
        p.fracht("build -p text")
            .dir(p.root().join("libs/text"))
            .toolchain(&gcc)
            .conan(&conan)
            .env("PKG_CONFIG_PATH", "")
            .env("PKG_CONFIG_LIBDIR", "")
            .assert()
            .success()
    };
    build().stderr_has(
        "[..]Installing conanfile.txt with profile arm and build profile x86 (Conan 2.35.0)[..]",
    );
    let installs = conan.installs();
    assert!(installs[0].args.join(" ").ends_with(" -pr:h arm -pr:b x86"));
    build();
    assert_eq!(conan.installs().len(), 1);
    p.write("x86", "[settings]\narch=x86_64\n");
    build();
    assert_eq!(conan.installs().len(), 2, "the profile file of the top changed");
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
        .stderr_has("added \"tools/gen\" to `members` of [workspace] in [..]/Fracht.toml");
    assert!(p.read("tools/gen/Fracht.toml").contains("version = { workspace = true }\n"));
    assert!(p.read("Fracht.toml").contains("members = [\"app\", \"libs/*\", \"tools/gen\"]"));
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
    let built = p.fracht("build").toolchain(&gcc).assert().success();
    assert_eq!(
        built.stderr().matches("     Linking libcore.so.0.4").count(),
        1,
        "{}",
        built.stderr()
    );
    let core_lib = p.root().join("build/dev/core/lib");
    let app_link = gcc.link_of("dev/app/bin/app").args.join(" ");
    assert!(
        app_link.contains(&format!(
            "{}/libcore.so.0.4 -Wl,-rpath,{}",
            core_lib.display(),
            core_lib.display()
        )),
        "the one library of `core`, in its own directory: {app_link}"
    );
    let own = gcc.link_of("dev/core/lib/libcore.so.0.4").args.join(" ");
    assert!(own.starts_with("-shared -Wl,-soname,libcore.so.0.4 "), "{own}");
    let text = gcc.compilation_of("text.cpp");
    assert!(!text.has("-fPIC"), "the graph of `text` has no shared package");
    let libraries: Vec<String> = p
        .files_below("build")
        .into_iter()
        .filter(|path| path.contains("/lib/libcore"))
        .filter(|path| !path.contains("fingerprint/"))
        .collect();
    assert_eq!(libraries, ["dev/core/lib/libcore.so.0.4"]);

    for (dir, command) in [(".", "build -p app"), ("app", "build")] {
        gcc.clear_invocations();
        std::fs::remove_dir_all(p.root().join("build")).unwrap();
        p.fracht(command).dir(p.root().join(dir)).toolchain(&gcc).assert().success();
        let link = gcc.link_of("dev/app/bin/app").args.join(" ");
        assert_eq!(link, app_link, "{command} in {dir}");
        let core = gcc.link_of("dev/core/lib/libcore.so.0.4").args.join(" ");
        assert_eq!(core, own, "{command} in {dir} links `core` as its own build does");
    }
    gcc.clear_invocations();
    p.fracht("build").dir(p.root().join("libs/core")).toolchain(&gcc).assert().success();
    assert_eq!(outputs(&gcc), Vec::<String>::new(), "`app` built `core` as `core` is built alone");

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

/// A virtual top with `tables` over `app`, whose manifest ends with
/// `app_tables` and which uses `core` by path as `core` says, and the
/// library `core`, whose manifest ends with `core_tables`.
fn app_and_core(tables: &str, app_tables: &str, core: &str, core_tables: &str) -> Project {
    let top = format!(
        "[workspace]\nmembers = [\"app\", \"libs/*\"]\n\n\
         [workspace.package]\nversion = \"0.4.0\"\ncxx-std = \"17\"\n\n{tables}"
    );
    let app = format!(
        "[package]\nname = \"app\"\nversion.workspace = true\ncxx-std.workspace = true\n\n\
         [dependencies]\ncore = {core}\n{app_tables}"
    );
    let core = format!(
        "[package]\nname = \"core\"\nversion.workspace = true\ncxx-std.workspace = true\n\n{core_tables}"
    );
    let builder = project()
        .file("Fracht.toml", &top)
        .file("app/Fracht.toml", &app)
        .file("app/include/app/app.hpp", "#pragma once\n")
        .file("app/src/main.cpp", "#include \"core/core.hpp\"\nint main() { return core() - 1; }\n")
        .file("app/tests/app_test.cpp", "int main() {}\n");
    library(builder, "libs/core", "core", &core).build()
}

const CORE_BY_PATH: &str = "{ path = \"../libs/core\" }";

/// How often the build compiled `core.cpp`, and into which directories
/// below `build/`.
fn core_compiled(gcc: &Toolchain) -> Vec<String> {
    let compiled = gcc
        .compilations()
        .into_iter()
        .filter(|call| call.value_of("-c").is_some_and(|source| source.ends_with("/core.cpp")));
    let object = |call: Invocation| {
        let object = call.value_of("-o").unwrap_or_default().to_owned();
        let below =
            object.rsplit_once("/build/").map_or(object.clone(), |(_, below)| below.to_owned());
        below.split("/obj/").next().unwrap_or_default().to_owned()
    };
    compiled.map(object).collect()
}

#[test]
fn a_member_that_another_uses_is_compiled_once_wherever_the_command_runs() {
    let p = app_and_core("", "", CORE_BY_PATH, "");
    let gcc = gcc(&p);
    let built = p.fracht("build").toolchain(&gcc).assert().success();
    assert_eq!(core_compiled(&gcc), ["dev/core"], "{}", built.stderr());
    assert_eq!(built.stderr().matches("Compiling core src/core.cpp").count(), 1);
    assert_eq!(built.stderr().matches("Archiving libcore.a").count(), 1);
    let archives: Vec<String> =
        outputs(&gcc).into_iter().filter(|out| out.ends_with(".a")).collect();
    assert_eq!(archives, ["dev/core/lib/libcore.a"]);
    let compile = gcc.compilation_of("core.cpp");
    assert!(
        compile.has("-Wall") && compile.has("-Wextra") && !compile.has("-w"),
        "{:?}",
        compile.args
    );
    let link = gcc.link_of("dev/app/bin/app").args.join(" ");
    assert!(
        link.contains(&format!("{}/libcore.a", p.root().join("build/dev/core/lib").display())),
        "{link}"
    );
    gcc.clear_invocations();
    p.fracht("test").toolchain(&gcc).assert().success();
    assert_eq!(core_compiled(&gcc), Vec::<String>::new(), "the tests use the same library");

    let orders = [
        [(".", "build -p app"), (".", "build -p core")],
        [(".", "build -p core"), (".", "build -p app")],
        [("app", "build"), ("libs/core", "build")],
        [("libs/core", "build"), ("app", "build")],
        [(".", "build -p app -p core"), (".", "build -p core -p app")],
    ];
    for order in orders {
        std::fs::remove_dir_all(p.root().join("build")).unwrap();
        gcc.clear_invocations();
        for (dir, command) in order {
            p.fracht(command).dir(p.root().join(dir)).toolchain(&gcc).assert().success();
        }
        assert_eq!(core_compiled(&gcc), ["dev/core"], "{order:?}");
        let archived = outputs(&gcc).into_iter().filter(|out| out.ends_with("libcore.a")).count();
        assert_eq!(archived, 1, "{order:?}");
    }
}

#[test]
fn the_compile_database_lists_each_source_of_a_member_once_with_the_object_built() {
    let p = app_and_core("", "", CORE_BY_PATH, "");
    let gcc = gcc(&p);
    p.fracht("build -p app").toolchain(&gcc).assert().success();
    p.fracht("compdb").toolchain(&gcc).assert().success();
    let database: serde_json::Value =
        serde_json::from_str(&p.read("build/compile_commands.json")).unwrap();
    let entries = database.as_array().unwrap();
    let core: Vec<&serde_json::Value> = entries
        .iter()
        .filter(|entry| entry["file"].as_str().unwrap().ends_with("/core.cpp"))
        .collect();
    assert_eq!(core.len(), 1, "{database:#}");
    let object = core[0]["output"].as_str().unwrap();
    assert_eq!(
        object,
        p.root().join("build/dev/core/obj/core/src/core.cpp.o").display().to_string()
    );
    assert!(std::path::Path::new(object).is_file(), "the object of the build: {object}");
    let arguments: Vec<&str> =
        core[0]["arguments"].as_array().unwrap().iter().map(|arg| arg.as_str().unwrap()).collect();
    assert!(arguments.contains(&"-Wall") && !arguments.contains(&"-w"), "{arguments:?}");
}

/// Builds `first` and `second` one after another, twice, and returns what
/// each build of `core.cpp` went to.
fn switching(p: &Project, gcc: &Toolchain, first: &str, second: &str) -> Vec<String> {
    gcc.clear_invocations();
    for command in [first, second, first, second] {
        p.fracht(command).toolchain(gcc).assert().success();
    }
    core_compiled(gcc)
}

/// The directory below `build/dev/core/` that is not the member's own
/// configuration, as the build of `app` used it.
fn other_configuration(gcc: &Toolchain) -> String {
    let link = gcc.link_of("dev/app/bin/app");
    let library =
        link.args.iter().find(|arg| arg.contains("/core/as-")).cloned().unwrap_or_default();
    let below =
        library.rsplit_once("/build/").map_or(library.clone(), |(_, below)| below.to_owned());
    below.split("/lib/").next().unwrap_or_default().to_owned()
}

#[test]
fn a_member_that_another_uses_with_a_feature_is_built_once_with_it() {
    let features = "[features]\nfast = []\nslow = []\n\n\
                    [target.'cfg(feature = \"fast\")'.build]\ndefines = [\"CORE_FAST\"]\n\n\
                    [target.'cfg(feature = \"slow\")'.build]\ndefines = [\"CORE_SLOW\"]\n";
    let p = app_and_core("", "", "{ path = \"../libs/core\", features = [\"fast\"] }", features);
    let gcc = gcc(&p);
    p.fracht("build").toolchain(&gcc).assert().success();
    assert_eq!(core_compiled(&gcc), ["dev/core"]);
    assert!(gcc.compilation_of("core.cpp").has("-DCORE_FAST"));
    assert!(!p.files_below("build/dev/core").iter().any(|path| path.contains("as-")));
    assert_eq!(switching(&p, &gcc, "build -p core", "build -p app"), Vec::<String>::new());

    gcc.clear_invocations();
    p.fracht("build -p core --features slow").toolchain(&gcc).assert().success();
    assert!(gcc.compilation_of("core.cpp").has("-DCORE_SLOW"));
    assert_eq!(core_compiled(&gcc), ["dev/core"], "the selected member's own build changes");
}

#[test]
fn a_member_used_with_a_higher_standard_is_built_apart_and_neither_build_is_redone() {
    let p = app_and_core("", "", CORE_BY_PATH, "");
    let app = p.read("app/Fracht.toml").replace("cxx-std.workspace = true", "cxx-std = \"20\"");
    p.write("app/Fracht.toml", &app);
    let gcc = gcc(&p);
    p.fracht("build -p app").toolchain(&gcc).assert().success();
    let apart = other_configuration(&gcc);
    assert!(apart.starts_with("dev/core/as-"), "{apart}");
    assert_eq!(core_compiled(&gcc), [apart]);
    assert!(gcc.compilation_of("core.cpp").has("-std=c++20"));
    p.fracht("build -p core").toolchain(&gcc).assert().success();
    assert!(gcc.compilations().iter().any(|call| call.has("-std=c++17")));
    assert_eq!(switching(&p, &gcc, "build -p core", "build -p app"), Vec::<String>::new());
}

#[test]
fn a_member_that_only_another_members_graph_compiles_position_independent_is_built_apart() {
    let p = app_and_core(
        "[libraries]\nshared = [\"text\"]\n",
        "text = { path = \"../libs/text\" }\n",
        CORE_BY_PATH,
        "",
    );
    p.write(
        "libs/text/Fracht.toml",
        "[package]\nname = \"text\"\nversion = \"1.0.0\"\ncxx-std = \"14\"\n",
    );
    for (path, contents) in [
        ("libs/text/include/text/text.hpp", "#pragma once\nint text();\n"),
        ("libs/text/src/text.cpp", "int text() { return 1; }\n"),
        ("libs/text/tests/text_test.cpp", "int main() {}\n"),
    ] {
        p.write(path, contents);
    }
    let gcc = gcc(&p);
    p.fracht("build -p app").toolchain(&gcc).assert().success();
    let apart = other_configuration(&gcc);
    assert!(apart.starts_with("dev/core/as-"), "{apart}");
    assert!(gcc.compilation_of("core.cpp").has("-fPIC"));
    gcc.clear_invocations();
    p.fracht("build -p core").toolchain(&gcc).assert().success();
    let own = gcc.compilation_of("core.cpp");
    assert!(!own.has("-fPIC"), "the graph of `core` has no shared package");
    assert_eq!(core_compiled(&gcc), ["dev/core"]);
    assert_eq!(switching(&p, &gcc, "build -p core", "build -p app"), Vec::<String>::new());
    assert_eq!(switching(&p, &gcc, "build", "build -p app"), Vec::<String>::new());
}

#[test]
fn a_path_dependency_that_is_no_member_is_shared_by_the_members_that_use_it() {
    let p = app_and_core(
        "",
        "zlib = { path = \"../../zlib\" }\n",
        CORE_BY_PATH,
        "[dependencies]\nzlib = { path = \"../../../zlib\" }\n",
    );
    p.write(
        "../zlib/Fracht.toml",
        "[package]\nname = \"zlib\"\nversion = \"1.3.1\"\ncxx-std = \"11\"\n",
    );
    p.write("../zlib/include/zlib/zlib.hpp", "#pragma once\n");
    p.write("../zlib/src/zlib.cpp", "int zlib() { return 1; }\n");
    let gcc = gcc(&p);
    p.fracht("build").toolchain(&gcc).assert().success();
    assert_eq!(core_compiled(&gcc), ["dev/core"]);
    let zlib: Vec<String> =
        outputs(&gcc).into_iter().filter(|out| out.ends_with("libzlib.a")).collect();
    assert_eq!(zlib.len(), 1, "{zlib:?}");
    assert!(zlib[0].starts_with("dev/deps/zlib-1.3.1-"), "{zlib:?}");
    assert!(gcc.compilation_of("zlib.cpp").has("-w"), "no member: someone else's code");
    assert_eq!(switching(&p, &gcc, "build -p core", "build -p app"), Vec::<String>::new());
}

/// `core` is shared, and its tests need it in another form: its
/// dev-dependency `mock` switches on a feature of `headers`, which `core`
/// uses. Neither is a member, so its request counts for the tests of `core` only.
fn shared_core_with_a_test_form() -> Project {
    let p = app_and_core(
        SHARED_CORE,
        "",
        CORE_BY_PATH,
        "[dependencies]\nheaders = { path = \"../../ext/headers\" }\n\n\
         [dev-dependencies]\nmock = { path = \"../../ext/mock\" }\n",
    );
    p.write(
        "ext/headers/Fracht.toml",
        "[package]\nname = \"headers\"\nversion = \"1.0.0\"\n\n\
         [features]\nsmall = []\n\n\
         [target.'cfg(feature = \"small\")'.exports]\ndefines = [\"HEADERS_SMALL\"]\n",
    );
    p.write("ext/headers/include/headers/headers.hpp", "#pragma once\n");
    p.write(
        "ext/mock/Fracht.toml",
        "[package]\nname = \"mock\"\nversion = \"1.0.0\"\n\n\
         [dependencies]\nheaders = { path = \"../headers\", features = [\"small\"] }\n",
    );
    p.write("ext/mock/include/mock/mock.hpp", "#pragma once\n");
    for member in ["headers", "mock"] {
        p.write(format!("ext/{member}/src/.keep"), "");
        p.write(format!("ext/{member}/tests/.keep"), "");
    }
    p
}

#[test]
fn a_shared_member_is_one_library_that_the_others_load_and_its_tests_keep_their_own() {
    let p = shared_core_with_a_test_form();
    let gcc = gcc(&p);
    gcc.link_elf();
    p.fracht("test --no-run").toolchain(&gcc).assert().success();
    let lib = p.root().join("build/dev/core/lib");
    let test_lib = p.root().join("build/dev/core/test/lib");
    let libraries: Vec<String> = p
        .files_below("build")
        .into_iter()
        .filter(|path| path.contains("libcore") && !path.contains("fingerprint/"))
        .collect();
    assert_eq!(libraries, ["dev/core/lib/libcore.so.0.4", "dev/core/test/lib/libcore.so.0.4"]);
    let core_tests = gcc.link_of("dev/core/bin/core-tests").args.join(" ");
    assert!(core_tests.contains(&format!("-Wl,-rpath,{}", test_lib.display())), "{core_tests}");
    for program in ["dev/app/bin/app", "dev/app/bin/app-tests"] {
        let link = gcc.link_of(program).args.join(" ");
        assert!(
            link.contains(&format!("{0}/libcore.so.0.4 -Wl,-rpath,{0} ", lib.display())),
            "{program}: {link}"
        );
        assert!(!link.contains("/test/lib"), "{program}: {link}");
    }

    gcc.clear_invocations();
    p.fracht("build").toolchain(&gcc).assert().success();
    assert_eq!(outputs(&gcc), Vec::<String>::new());
    p.fracht("bundle -p app")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Bundled build/dev/app/bundle: 1 program, 1 shared library");
    let bundled = p.root().join("build/dev/app/bundle/lib/libcore.so.0.4");
    assert_eq!(
        std::fs::read(&bundled).unwrap(),
        std::fs::read(lib.join("libcore.so.0.4")).unwrap()
    );
    let relinked = gcc.link_of("bundle-bin/app").args.join(" ");
    assert!(relinked.contains(&format!("-Wl,-rpath-link,{}", lib.display())), "{relinked}");

    let core =
        p.fracht("metadata").dir(p.root().join("libs/core")).assert().success().stdout_json();
    let file = if cfg!(target_os = "macos") { "libcore.0.4.dylib" } else { "libcore.so.0.4" };
    assert_eq!(core["package"]["library"]["path"], lib.join(file).display().to_string());
}

#[test]
fn a_member_whose_tests_need_the_member_that_uses_it_is_built_for_that_member_apart() {
    let p =
        app_and_core("", "", CORE_BY_PATH, "[dev-dependencies]\napp = { path = \"../../app\" }\n");
    let gcc = gcc(&p);
    p.fracht("build -p app").toolchain(&gcc).assert().success();
    assert!(other_configuration(&gcc).starts_with("dev/core/as-"));
    p.fracht("build -p core")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: the dependencies form a cycle[..]");
}

const PAIR: &str = "[workspace]\nmembers = [\"members/*\"]\n";

/// A workspace of independent members, each a library of one source with
/// the text that `sources` gives it, by name.
fn members(sources: &[(&str, &str)]) -> Project {
    let mut builder = project().file("Fracht.toml", PAIR);
    for (name, text) in sources {
        let manifest =
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n");
        builder = builder
            .file(&format!("members/{name}/Fracht.toml"), &manifest)
            .file(&format!("members/{name}/include/{name}/{name}.hpp"), "#pragma once\n")
            .file(&format!("members/{name}/src/{name}.cpp"), text)
            .file(&format!("members/{name}/tests/.keep"), "");
    }
    builder.build()
}

/// A source that waits until the one of `other` has started compiling.
fn meeting(me: &str, other: &str) -> String {
    format!(
        "// fakecc meet: ../../../meet/{me} ../../../meet/{other}\nint {me}() {{ return 1; }}\n"
    )
}

#[test]
fn the_members_compile_at_the_same_time() {
    let p = members(&[("left", &meeting("left", "right")), ("right", &meeting("right", "left"))]);
    let gcc = gcc(&p);
    p.fracht("build -j 2").toolchain(&gcc).assert().success();
    assert_eq!(gcc.compiled_sources(), ["left.cpp", "right.cpp"]);

    p.fracht("clean").assert().success();
    std::fs::remove_dir_all(p.root().join("meet")).unwrap();
    p.fracht("build -j 2 -p left -p right").toolchain(&gcc).assert().success();
}

#[test]
fn with_one_job_the_members_compile_one_after_the_other() {
    let alone =
        |name: &str| format!("// fakecc alone: ../../../alone\nint {name}() {{ return 1; }}\n");
    let p = members(&[("one", &alone("one")), ("two", &alone("two")), ("three", &alone("three"))]);
    let gcc = gcc(&p);
    p.fracht("build -j 1").toolchain(&gcc).assert().success();
    assert_eq!(gcc.compiled_sources(), ["one.cpp", "three.cpp", "two.cpp"]);
}

#[test]
fn a_failing_member_lets_the_step_of_another_member_that_runs_finish() {
    let failing = format!("{}#error broken\n", meeting("bad", "good"));
    let p = members(&[("bad", &failing), ("good", &meeting("good", "bad"))]);
    let gcc = gcc(&p);
    let failed = p.fracht("build -j 2").toolchain(&gcc).assert().failure();
    let stderr = failed.stderr();
    assert!(stderr.contains("   Compiling good src/good.cpp\n"), "{stderr}");
    assert!(stderr.contains("bad.cpp:3:2: error: broken"), "{stderr}");
    assert!(
        stderr.ends_with("error: Compiling bad src/bad.cpp failed (exit status: 1)\n"),
        "{stderr}"
    );
    assert!(p.root().join("build/dev/good/obj/good/src/good.cpp.o").is_file(), "{stderr}");
}

#[test]
fn two_failing_members_show_both_errors() {
    let failing = |me: &str, other: &str| format!("{}#error broken\n", meeting(me, other));
    let p =
        members(&[("first", &failing("first", "second")), ("second", &failing("second", "first"))]);
    let gcc = gcc(&p);
    let failed = p.fracht("build -j 2").toolchain(&gcc).assert().failure();
    let stderr = failed.stderr();
    for name in ["first", "second"] {
        assert!(stderr.contains(&format!("{name}.cpp:3:2: error: broken")), "{stderr}");
        assert!(
            stderr.contains(&format!("Compiling {name} src/{name}.cpp failed (exit status: 1)")),
            "{stderr}"
        );
    }
}

/// Two programs that use the member `core`.
fn two_users_of_core() -> Project {
    let user = |name: &str| {
        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
             [dependencies]\ncore = {{ path = \"../../libs/core\" }}\n"
        )
    };
    let mut builder =
        project().file("Fracht.toml", "[workspace]\nmembers = [\"apps/*\", \"libs/*\"]\n");
    for name in ["left", "right"] {
        builder = builder
            .file(&format!("apps/{name}/Fracht.toml"), &user(name))
            .file(
                &format!("apps/{name}/src/main.cpp"),
                "#include \"core/core.hpp\"\nint main() { return core(); }\n",
            )
            .file(&format!("apps/{name}/include/.keep"), "")
            .file(&format!("apps/{name}/tests/.keep"), "");
    }
    let core = "[package]\nname = \"core\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n";
    library(builder, "libs/core", "core", core).build()
}

#[test]
fn a_member_that_two_members_use_is_built_once_when_they_are_built_together() {
    let p = two_users_of_core();
    let gcc = gcc(&p);
    for command in ["build", "build -p left -p right"] {
        p.fracht("clean").assert().success();
        gcc.clear_invocations();
        let built = p.fracht(command).toolchain(&gcc).assert().success();
        let stderr = built.stderr();
        assert_eq!(stderr.matches("Compiling core src/core.cpp").count(), 1, "{command}: {stderr}");
        assert_eq!(stderr.matches("Archiving libcore.a").count(), 1, "{command}: {stderr}");
        assert_eq!(gcc.compiled_sources(), ["core.cpp", "main.cpp", "main.cpp"], "{command}");
        for program in ["left", "right"] {
            assert!(p.root().join(format!("build/dev/{program}/bin/{program}")).is_file());
        }
        assert!(p.root().join("build/dev/core/lib/libcore.a").is_file());
    }

    let dry = p.fracht("build --dry-run").toolchain(&gcc).assert().success();
    let lines: Vec<&str> = dry.stdout().lines().collect();
    let compiles_core = lines.iter().filter(|line| line.contains("src/core.cpp -o ")).count();
    assert_eq!(compiles_core, 1, "{}", dry.stdout());
    let mut unique = lines.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), lines.len(), "{}", dry.stdout());

    gcc.clear_invocations();
    p.fracht("test --no-run").toolchain(&gcc).assert().success();
    let tested = gcc.compiled_sources();
    assert_eq!(tested.iter().filter(|source| *source == "core.cpp").count(), 0, "{tested:?}");
}

#[test]
fn the_database_lists_each_source_once_with_the_command_that_compiled_it() {
    let (p, _registry) = shop();
    let gcc = gcc(&p);
    p.fracht("build").toolchain(&gcc).assert().success();
    let written = p.read("build/compile_commands.json");
    let database: serde_json::Value = serde_json::from_str(&written).unwrap();
    let entries = database.as_array().unwrap();
    let mut files: Vec<&str> =
        entries.iter().map(|entry| entry["file"].as_str().unwrap()).collect();
    let listed = files.len();
    files.sort_unstable();
    files.dedup();
    assert_eq!(files.len(), listed, "{written}");
    for (source, member) in [
        ("app/src/main.cpp", "app"),
        ("libs/core/src/core.cpp", "core"),
        ("libs/text/src/text.cpp", "text"),
    ] {
        let entry =
            entries.iter().find(|entry| entry["file"].as_str().unwrap().ends_with(source)).unwrap();
        let output = entry["output"].as_str().unwrap();
        assert!(output.contains(&format!("/build/dev/{member}/obj/")), "{written}");
        let arguments: Vec<String> = entry["arguments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|arg| arg.as_str().unwrap().to_owned())
            .collect();
        let compiled = gcc.compilation_of(source);
        assert_eq!(arguments[1..], compiled.args[..], "{source}");
    }
    p.fracht("compdb").toolchain(&gcc).assert().success();
    assert_eq!(p.read("build/compile_commands.json"), written);
}
