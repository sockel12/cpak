//! `[build-dependencies]`: packages whose programs `[[generate]]` steps run
//! as `${bin:<package>}`. fracht builds them first, for the machine that
//! builds, and runs a step again only when a program it runs changed.

use std::fs;
use std::path::Path;

use fracht_testkit::fakecc::{self, Generator, Toolchain};
use fracht_testkit::{Project, ProjectBuilder, project, registry};

const SCHEMA_STEP: &str = "[[generate]]\nname = \"schema\"\ntool = \"${bin:schemac}\"\n\
                           for-each = \"schemas/*.schema\"\n\
                           args = [\"${input}\", \"-o\", \"${output}\"]\noutputs = [\"${stem}.hpp\"]\n";

/// The source of a program that the fake compiler links as a fake generator.
const TOOL_MAIN: &str = "// fakecc generator\nint main() {}\n";

fn manifest(name: &str, tables: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n{tables}")
}

/// A program in `dir` that includes the header the step writes for its schema.
fn app(builder: ProjectBuilder, dir: &str, tables: &str) -> ProjectBuilder {
    builder
        .file(&format!("{dir}/Fracht.toml"), &manifest("app", tables))
        .file(&format!("{dir}/schemas/greeting.schema"), "// fakegen output: #define GREETING 1\n")
        .file(&format!("{dir}/src/main.cpp"), "#include \"greeting.hpp\"\nint main() {}\n")
        .file(&format!("{dir}/include/.keep"), "")
        .file(&format!("{dir}/tests/.keep"), "")
}

/// A package in `dir` whose one program, named like it, is a tool.
fn tool(builder: ProjectBuilder, dir: &str, name: &str, tables: &str) -> ProjectBuilder {
    builder
        .file(&format!("{dir}/Fracht.toml"), &manifest(name, tables))
        .file(&format!("{dir}/src/main.cpp"), TOOL_MAIN)
        .file(&format!("{dir}/include/.keep"), "")
        .file(&format!("{dir}/tests/.keep"), "")
}

/// A workspace of `app` and the tool `schemac`, a member too.
fn workspace() -> Project {
    let builder =
        project().file("Fracht.toml", "[workspace]\nmembers = [\"app\", \"tools/schemac\"]\n");
    let tables = format!(
        "[build-dependencies]\nschemac = {{ path = \"../tools/schemac\" }}\n\n{SCHEMA_STEP}"
    );
    tool(app(builder, "app", &tables), "tools/schemac", "schemac", "").build()
}

fn schemac(p: &Project, dir: &str) -> Generator {
    Generator::at(p.root().join(dir), "schemac")
}

#[test]
fn a_member_of_the_workspace_is_built_first_and_runs_in_the_step() {
    let p = workspace();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let output = p.fracht("build -p app").toolchain(&gcc).assert().success();
    let stderr = output.stderr();
    let linked = stderr.find("Linking schemac").unwrap();
    assert!(linked < stderr.find("Generating app schema").unwrap(), "{stderr}");
    assert!(stderr.contains("  Generating app schema schemas/greeting.schema"), "{stderr}");
    let header = p.read("build/dev/app/generated/app/schema/schemas/greeting.hpp");
    assert!(header.contains("#define GREETING 1"), "{header}");
    let calls = schemac(&p, "build/dev/schemac/bin").calls();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(
        calls[0].args[1..],
        [
            "-o".to_owned(),
            p.root()
                .join("build/dev/app/generated/app/schema/schemas/greeting.hpp")
                .display()
                .to_string()
        ]
    );

    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_lacks("Generating")
        .stderr_lacks("Compiling");
}

#[test]
fn members_that_run_one_tool_member_build_it_once_before_their_steps() {
    let builder =
        project().file("Fracht.toml", "[workspace]\nmembers = [\"apps/*\", \"tools/schemac\"]\n");
    let tables = format!(
        "[build-dependencies]\nschemac = {{ path = \"../../tools/schemac\" }}\n\n{SCHEMA_STEP}"
    );
    let builder = app(builder, "apps/one", &tables);
    let builder =
        app(builder, "apps/two", &tables).file("apps/two/Fracht.toml", &manifest("two", &tables));
    let p = tool(builder, "tools/schemac", "schemac", "").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let built = p.fracht("build -j 4").toolchain(&gcc).assert().success();
    let stderr = built.stderr();
    assert_eq!(stderr.matches("Compiling schemac src/main.cpp").count(), 1, "{stderr}");
    assert_eq!(stderr.matches("Linking schemac").count(), 1, "{stderr}");
    let linked = stderr.find("Linking schemac").unwrap();
    for member in ["app", "two"] {
        let generating = stderr.find(&format!("Generating {member} schema")).unwrap();
        assert!(linked < generating, "{stderr}");
        let header =
            p.read(&format!("build/dev/{member}/generated/{member}/schema/schemas/greeting.hpp"));
        assert!(header.contains("#define GREETING 1"), "{header}");
    }
    assert_eq!(schemac(&p, "build/dev/schemac/bin").calls().len(), 2);

    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_lacks("Generating")
        .stderr_lacks("Compiling")
        .stderr_lacks("Linking");
}

#[test]
fn a_tool_built_again_to_the_same_program_runs_no_step_again() {
    let p = workspace();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build -p app").toolchain(&gcc).assert().success();
    // The fake compiler links every program to the same bytes.
    p.write("tools/schemac/src/main.cpp", &format!("{TOOL_MAIN}// edited\n"));
    p.fracht("build -p app")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("   Compiling schemac src/main.cpp")
        .stderr_has("     Linking schemac")
        .stderr_lacks("Generating");

    p.write("app/schemas/greeting.schema", "// fakegen output: #define GREETING 2\n");
    p.fracht("build -p app").toolchain(&gcc).assert().success().stderr_has("Generating app schema");
}

#[test]
fn a_path_dependency_that_tool_and_program_share_is_built_once() {
    let builder = project();
    let tables = format!(
        "[dependencies]\ncommon = {{ path = \"../common\" }}\n\n\
         [build-dependencies]\nschemac = {{ path = \"../schemac\" }}\n\n{SCHEMA_STEP}"
    );
    let builder = app(builder, "app", &tables);
    let builder =
        tool(builder, "schemac", "schemac", "[dependencies]\ncommon = { path = \"../common\" }\n");
    let p = builder
        .file("common/Fracht.toml", &manifest("common", ""))
        .file("common/include/common/common.hpp", "#pragma once\nint common();\n")
        .file("common/src/common.cpp", "int common() { return 1; }\n")
        .file("common/tests/.keep", "")
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let app_dir = p.root().join("app");
    let output = p.fracht("build").dir(&app_dir).toolchain(&gcc).assert().success();
    let stderr = output.stderr();
    assert_eq!(stderr.matches("Compiling common").count(), 1, "{stderr}");
    assert!(stderr.contains("Generating app schema"), "{stderr}");
    let built: Vec<_> = gcc.compiled_sources();
    assert_eq!(built.iter().filter(|source| *source == "common.cpp").count(), 1, "{built:?}");

    p.fracht("tree")
        .dir(&app_dir)
        .toolchain(&gcc)
        .assert()
        .success()
        .stdout_has("└── schemac 0.1.0 ([..]/schemac) [build]")
        .stdout_has("    └── common 0.1.0 ([..]/common)");
}

#[test]
fn a_program_of_a_build_dependency_is_passed_as_an_argument() {
    let tables = "[build-dependencies]\nplugin = { path = \"../plugin\" }\n\n\
                  [[generate]]\nname = \"proto\"\ntool = \"protoc\"\ninputs = [\"proto/app.proto\"]\n\
                  args = [\"--plugin=protoc-gen-x=${bin:plugin:protoc-gen-x}\", \"--cpp_out=${output-dir}\", \"proto/app.proto\"]\n\
                  outputs = [\"proto/app.pb.cc\", \"proto/app.pb.h\"]\n";
    let p = project()
        .file("app/Fracht.toml", &manifest("app", tables))
        .file("app/proto/app.proto", "syntax = \"proto3\";\n")
        .file("app/src/main.cpp", "int main() {}\n")
        .file("app/include/.keep", "")
        .file("app/tests/.keep", "")
        .file(
            "plugin/Fracht.toml",
            &manifest("plugin", "[[bin]]\nname = \"protoc-gen-x\"\nsources = [\"gen/**\"]\n"),
        )
        .file("plugin/gen/main.cpp", "int main() {}\n")
        .file("plugin/include/.keep", "")
        .file("plugin/tests/.keep", "")
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let protoc = p.install_generator(fakecc::generator("protoc"));
    let app_dir = p.root().join("app");
    p.fracht("build")
        .dir(&app_dir)
        .toolchain(&gcc)
        .generators(&[&protoc])
        .assert()
        .success()
        .stderr_has("     Linking protoc-gen-x")
        .stderr_has("  Generating app proto");
    let call = protoc.calls().pop().unwrap();
    let plugin = call.args[0].strip_prefix("--plugin=protoc-gen-x=").unwrap();
    assert!(plugin.ends_with("/bin/protoc-gen-x"), "{plugin}");
    assert!(Path::new(plugin).is_file(), "{plugin}");
}

#[test]
fn each_wrong_use_of_a_program_placeholder_says_what_to_write() {
    let step = |tool: &str| {
        format!(
            "[[generate]]\nname = \"schema\"\ntool = \"{tool}\"\ninputs = [\"a.schema\"]\noutputs = [\"a.hpp\"]\n"
        )
    };
    let gcc_for = |p: &Project| p.install(fakecc::gcc("13.2.0"));
    for (tables, expected) in [
        (
            step("${bin:app}"),
            "error: [..]`${bin:app}` in `tool` of [[generate]] `schema` names the package itself",
        ),
        (
            format!(
                "[dependencies]\nschemac = {{ path = \"../schemac\" }}\n{}",
                step("${bin:schemac}")
            ),
            "names `schemac`, which is under [dependencies], not under [build-dependencies]",
        ),
        (step("bin/${bin:schemac}"), "a program that fracht builds stands alone in `tool`"),
    ] {
        let p = tool(
            project()
                .file("app/Fracht.toml", &manifest("app", &tables))
                .file("app/src/main.cpp", "int main() {}\n")
                .file("app/include/.keep", "")
                .file("app/tests/.keep", "")
                .file("app/a.schema", ""),
            "schemac",
            "schemac",
            "",
        )
        .build();
        let gcc = gcc_for(&p);
        p.fracht("build")
            .dir(p.root().join("app"))
            .toolchain(&gcc)
            .assert()
            .failure()
            .stderr_has(expected);
    }

    let tables = format!(
        "[build-dependencies]\nschemac = {{ path = \"../schemac\" }}\n{}",
        step("${bin:schemac:nope}")
    );
    let p = tool(
        project()
            .file("app/Fracht.toml", &manifest("app", &tables))
            .file("app/src/main.cpp", "int main() {}\n")
            .file("app/include/.keep", "")
            .file("app/tests/.keep", "")
            .file("app/a.schema", ""),
        "schemac",
        "schemac",
        "",
    )
    .build();
    let gcc = gcc_for(&p);
    p.fracht("build")
        .dir(p.root().join("app"))
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has(
            "error: `${bin:schemac:nope}` of [[generate]] `schema` in package `app` names the program `nope` of `schemac` 0.1.0, which has no such program",
        )
        .stderr_has("  its programs are `schemac`; write `${bin:schemac}`");
}

/// A registry with the tool `schemac` and the library `greet`, whose step runs it.
fn greet_registry(p: &Project) -> fracht_testkit::Registry {
    registry()
        .package("schemac", "1.4.0")
        .file("src/main.cpp", TOOL_MAIN)
        .package("greet", "1.0.0")
        .file("schemas/greeting.schema", "// fakegen output: #define GREETING 1\n")
        .file("src/uses.cpp", "#include \"greeting.hpp\"\n")
        .manifest_tables(&format!("\n[build-dependencies]\nschemac = \"1.4\"\n\n{SCHEMA_STEP}"))
        .publish(p)
}

#[test]
fn a_package_of_a_registry_brings_its_build_dependency_and_works_offline() {
    let p = project()
        .file("Fracht.toml", &manifest("app", "[dependencies]\ngreet = \"1\"\n"))
        .file("src/main.cpp", "int main() {}\n")
        .file("include/.keep", "")
        .file("tests/.keep", "")
        .build();
    let registry = greet_registry(&p);
    let index = fracht_core::index::index_path(&"greet".parse().unwrap());
    let line = fs::read_to_string(registry.dir().join(index)).unwrap();
    assert!(
        line.contains(r#""build-deps":[{"name":"schemac","req":"^1.4"}]"#)
            && line.contains(r#""v":3"#),
        "{line}"
    );

    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("     Linking schemac")
        .stderr_has("  Generating greet schema schemas/greeting.schema");
    let lock = p.read("Fracht.lock");
    assert!(lock.contains("name = \"schemac\"\nversion = \"1.4.0\""), "{lock}");
    p.fracht("tree")
        .toolchain(&gcc)
        .assert()
        .success()
        .stdout_has("    └── schemac 1.4.0 (default) [build]");

    p.fracht("vendor").assert().success();
    assert!(p.root().join("vendor/schemac-1.4.0/Fracht.toml").is_file());
    fs::remove_dir_all(registry.dir()).unwrap();
    p.fracht("clean").assert().success();
    p.fracht("build --offline")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("  Generating greet schema schemas/greeting.schema");
}

#[test]
fn compdb_after_clean_builds_the_tool_and_runs_the_step() {
    let p = workspace();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build -p app").toolchain(&gcc).assert().success();
    p.fracht("clean").assert().success();
    p.fracht("compdb -p app")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("     Linking schemac")
        .stderr_has("  Generating app schema schemas/greeting.schema");
    assert!(p.root().join("build/dev/app/generated/app/schema/schemas/greeting.hpp").is_file());
}

#[test]
fn metadata_names_the_package_a_tool_is_built_from() {
    let p = workspace();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("metadata -p app")
        .toolchain(&gcc)
        .assert()
        .success()
        .stdout_has("      \"tool\": \"${bin:schemac}\",\n      \"built-from\": \"schemac\",");
}

#[test]
fn add_and_remove_take_build_dependencies() {
    let p = tool(
        project()
            .file("app/Fracht.toml", &manifest("app", ""))
            .file("app/src/main.cpp", "int main() {}\n")
            .file("app/include/.keep", "")
            .file("app/tests/.keep", ""),
        "schemac",
        "schemac",
        "",
    )
    .build();
    let app_dir = p.root().join("app");
    p.fracht("add --build --path ../schemac schemac")
        .dir(&app_dir)
        .assert()
        .success()
        .stderr_has("Added schemac to [build-dependencies]");
    let manifest = p.read("app/Fracht.toml");
    assert!(
        manifest.contains("[build-dependencies]\nschemac = { path = \"../schemac\" }\n"),
        "{manifest}"
    );
    p.fracht("add --build --dev --path ../schemac schemac").dir(&app_dir).assert().failure();
    p.fracht("remove schemac").dir(&app_dir).assert().success();
    assert!(!p.read("app/Fracht.toml").contains("schemac"));
}

#[test]
fn with_a_target_the_tool_is_built_by_the_compiler_of_this_machine() {
    const ARM: &str = "aarch64-fake-linux-gnu";
    let p = workspace();
    let native = p.install(fakecc::gcc("13.2.0"));
    let arm: Toolchain = p.install(fakecc::gcc("13.2.0").cross(ARM));
    p.fracht(&format!("build -p app --target {ARM}"))
        .on_path_only(&[&native, &arm])
        .env("CXX", arm.cxx())
        .assert()
        .success()
        .stderr_has("  Generating app schema schemas/greeting.schema");
    assert!(native.compiled_sources().contains(&"main.cpp".to_owned()));
    let tool_compile = native.compilation_of("tools/schemac/src/main.cpp");
    assert!(tool_compile.program.ends_with("g++"), "{tool_compile:?}");
    // Built for this machine, not as the member's own build for the target.
    let tool = native.invocations().into_iter().find(|call| {
        call.has("-o") && call.value_of("-o").is_some_and(|out| out.ends_with("/bin/schemac"))
    });
    let tool = tool.unwrap().value_of("-o").unwrap().to_owned();
    assert!(tool.starts_with(&p.root().join("build/dev/schemac/").display().to_string()), "{tool}");
    assert!(p.root().join(format!("build/target/{ARM}/dev/app/bin/app")).is_file());
    let app_compile = arm.compilation_of("app/src/main.cpp");
    assert!(app_compile.program.ends_with(&format!("{ARM}-g++")), "{app_compile:?}");
}

#[test]
fn a_tool_that_only_the_tests_reach_is_built_and_run_by_fracht_test_alone() {
    let checker = "[build-dependencies]\nschemac = { path = \"../schemac\" }\n\n\
                   [[generate]]\nname = \"schema\"\ntool = \"${bin:schemac}\"\n\
                   inputs = [\"check.schema\"]\nargs = [\"check.schema\", \"-o\", \"${output}\"]\n\
                   outputs = [\"check.hpp\"]\n";
    let builder = project()
        .file(
            "app/Fracht.toml",
            &manifest("app", "[dev-dependencies]\nchecker = { path = \"../checker\" }\n"),
        )
        .file("app/src/main.cpp", "int main() {}\n")
        .file("app/include/.keep", "")
        .file("app/tests/app_test.cpp", "int main() {}\n")
        .file("checker/Fracht.toml", &manifest("checker", checker))
        .file("checker/check.schema", "// fakegen output: #define CHECKED 1\n")
        .file("checker/src/checker.cpp", "#include \"check.hpp\"\n")
        .file("checker/include/.keep", "")
        .file("checker/tests/.keep", "");
    let p = tool(builder, "schemac", "schemac", "").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let app_dir = p.root().join("app");
    p.fracht("build")
        .dir(&app_dir)
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_lacks("schemac")
        .stderr_lacks("Generating");
    p.fracht("test")
        .dir(&app_dir)
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("     Linking schemac")
        .stderr_has("  Generating checker schema");
}

#[test]
fn fetch_downloads_a_build_dependency_for_an_offline_build() {
    let p = project()
        .file("Fracht.toml", &manifest("app", "[dependencies]\ngreet = \"1\"\n"))
        .file("src/main.cpp", "int main() {}\n")
        .file("include/.keep", "")
        .file("tests/.keep", "")
        .build();
    let registry = greet_registry(&p);
    p.fracht("fetch").assert().success().stderr_has("Fetched 2 packages[..]");
    assert!(p.read("Fracht.lock").contains("name = \"schemac\""));

    fs::remove_dir_all(registry.dir()).unwrap();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build --offline")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("     Linking schemac")
        .stderr_has("  Generating greet schema schemas/greeting.schema");
}

#[test]
fn locked_refuses_a_new_build_dependency_and_update_keeps_one() {
    let p = project()
        .file("Fracht.toml", &manifest("app", "[dependencies]\ngreet = \"1\"\n"))
        .file("src/main.cpp", "int main() {}\n")
        .file("include/.keep", "")
        .file("tests/.keep", "")
        .build();
    greet_registry(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    p.fracht("update").assert().success();
    let lock = p.read("Fracht.lock");
    assert!(lock.contains("name = \"schemac\"\nversion = \"1.4.0\""), "{lock}");
    p.fracht("build --locked").toolchain(&gcc).assert().success();

    let tables =
        "[dependencies]\ngreet = \"1\"\n\n[build-dependencies]\nhelper = { path = \"helper\" }\n";
    p.write("Fracht.toml", &manifest("app", tables));
    p.write("helper/Fracht.toml", &manifest("helper", ""));
    p.write("helper/src/main.cpp", TOOL_MAIN);
    p.fracht("build --locked")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: Fracht.lock is out of date and `--locked` forbids changing it")
        .stderr_has("  run without `--locked` to update it");
    assert_eq!(p.read("Fracht.lock"), lock);
}
