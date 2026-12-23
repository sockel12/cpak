//! The test sources of a package are compiled with `FRACHT_BIN_<NAME>`, the
//! path of each program of the same package.

use fracht_testkit::fakecc::{self, Invocation};
use fracht_testkit::{Project, package, project};

const TOOL: &str = "int main() { return 0; }\n";

fn app() -> Project {
    package("app").file("src/bin/my-tool.cpp", TOOL).build()
}

/// The value of the macro `name` the compilation defines, its quotes included.
fn defined(compile: &Invocation, name: &str) -> Option<String> {
    let prefix = format!("-D{name}=");
    compile.args.iter().find_map(|arg| arg.strip_prefix(&prefix).map(str::to_owned))
}

fn quoted(path: std::path::PathBuf) -> String {
    format!("\"{}\"", path.display())
}

#[test]
fn test_sources_know_where_the_programs_of_the_package_are_built() {
    let p = app();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Linking app")
        .stderr_has("Linking my-tool")
        .stdout_has("fake program app-tests");

    let test = gcc.compilation_of("tests/app_test.cpp");
    let bin = p.root().join("build/dev/bin");
    assert_eq!(defined(&test, "FRACHT_BIN_APP"), Some(quoted(bin.join("app"))), "{:?}", test.args);
    assert_eq!(defined(&test, "FRACHT_BIN_MY_TOOL"), Some(quoted(bin.join("my-tool"))));
    for source in ["src/app.cpp", "src/main.cpp", "src/bin/my-tool.cpp"] {
        let compile = gcc.compilation_of(source);
        assert!(!compile.args.iter().any(|arg| arg.contains("FRACHT_BIN_")), "{source}");
    }
    assert!(bin.join("app").is_file() && bin.join("my-tool").is_file());

    gcc.clear_invocations();
    p.fracht("test").toolchain(&gcc).assert().success();
    assert!(gcc.compilations().is_empty(), "{:?}", gcc.compiled_sources());
}

#[test]
fn the_programs_are_built_also_for_one_test_program_and_with_a_filter() {
    let p = app();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test --test app Answer").toolchain(&gcc).assert().success();
    assert!(p.root().join("build/dev/bin/my-tool").is_file());
    assert!(p.root().join("build/dev/bin/app").is_file());
}

#[test]
fn the_path_is_the_one_of_the_release_profile() {
    let p = app();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test --release").toolchain(&gcc).assert().success();
    let test = gcc.compilation_of("tests/app_test.cpp");
    let wanted = quoted(p.root().join("build/release/bin/my-tool"));
    assert_eq!(defined(&test, "FRACHT_BIN_MY_TOOL"), Some(wanted));
}

#[test]
fn the_path_is_the_one_of_a_cross_build() {
    let p = app();
    let triple = "aarch64-fake-linux-gnu";
    let arm = p.install(fakecc::gcc("13.2.0").cross(triple));
    p.fracht(&format!("test --no-run --target {triple}")).on_path(&[&arm]).assert().success();
    let test = arm.compilation_of("tests/app_test.cpp");
    let wanted = quoted(p.root().join(format!("build/target/{triple}/dev/bin/app")));
    assert_eq!(defined(&test, "FRACHT_BIN_APP"), Some(wanted));
}

#[test]
fn a_member_of_a_workspace_gets_the_path_of_its_own_program_only() {
    let manifest = |name: &str| {
        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
             [dev-dependencies]\ngoogletest = \"1\"\n"
        )
    };
    let member = |builder: fracht_testkit::ProjectBuilder, name: &str| {
        builder
            .file(&format!("{name}/Fracht.toml"), &manifest(name))
            .file(&format!("{name}/include/.keep"), "")
            .file(&format!("{name}/src/main.cpp"), TOOL)
            .file(&format!("{name}/tests/{name}_test.cpp"), "int main() {}\n")
    };
    let top = project().file("Fracht.toml", "[workspace]\nmembers = [\"one\", \"two\"]\n");
    let p = member(member(top, "one"), "two").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test").toolchain(&gcc).assert().success();

    let one = gcc.compilation_of("one/tests/one_test.cpp");
    let program = gcc.link_of("one").value_of("-o").map(str::to_owned);
    assert_eq!(defined(&one, "FRACHT_BIN_ONE"), program.map(|path| format!("\"{path}\"")));
    assert_eq!(defined(&one, "FRACHT_BIN_TWO"), None);
    let two = gcc.compilation_of("two/tests/two_test.cpp");
    assert!(defined(&two, "FRACHT_BIN_TWO").is_some_and(|path| path.contains("/two\"")));
    assert_eq!(defined(&two, "FRACHT_BIN_ONE"), None);
}

#[test]
fn programs_with_one_macro_are_refused_with_both_named() {
    let p =
        package("app").file("src/bin/my-tool.cpp", TOOL).file("src/bin/my_tool.cpp", TOOL).build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("the program `my-tool` of src/bin/my-tool.cpp")
        .stderr_has("the program `my_tool` of src/bin/my_tool.cpp")
        .stderr_has("would both be the macro `FRACHT_BIN_MY_TOOL`")
        .stderr_has("rename one of the programs");
    assert!(gcc.compilations().is_empty());
}

#[test]
fn a_package_without_programs_gets_no_macros() {
    let p = package("app").build();
    std::fs::remove_file(p.root().join("src/main.cpp")).unwrap();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test").toolchain(&gcc).assert().success();
    let test = gcc.compilation_of("tests/app_test.cpp");
    assert!(!test.args.iter().any(|arg| arg.contains("FRACHT_BIN_")), "{:?}", test.args);
}

#[test]
fn the_compilation_database_shows_the_macro_for_the_editor() {
    let p = app();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("compdb").toolchain(&gcc).assert().success();
    let database: serde_json::Value =
        serde_json::from_str(&p.read("build/compile_commands.json")).unwrap();
    let entry = |file: &str| {
        let entries = database.as_array().unwrap().iter();
        let mut found = entries.filter(|entry| entry["file"].as_str().unwrap().ends_with(file));
        found.next().unwrap()["arguments"].to_string()
    };
    let wanted =
        format!("-DFRACHT_BIN_MY_TOOL=\\\"{}", p.root().join("build/dev/bin/my-tool").display());
    assert!(entry("tests/app_test.cpp").contains(&wanted), "{}", entry("tests/app_test.cpp"));
    assert!(!entry("src/app.cpp").contains("FRACHT_BIN_"));
}
