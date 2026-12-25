//! `[target.'cfg(…)'.dependencies]` and its dev- and build- forms: every
//! table is locked on every system, and a package is fetched, built and
//! linked only where the condition of an entry that leads to it holds.

use std::fs;

use fracht_testkit::fakecc::{self, Toolchain};
use fracht_testkit::{Project, ProjectBuilder, RegistryBuilder, project, registry};

const MAC: &str = "arm64-apple-darwin25.1.0";
const LINUX: &str = "x86_64-pc-linux-gnu";
const ARM_LINUX: &str = "aarch64-fake-linux-gnu";
const WINDOWS: &str = "x86_64-w64-mingw32";

const HEAD: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n";

const BY_SYSTEM: &str = "[dependencies]\nfmt = \"10\"\n\n\
    [target.'cfg(os = \"linux\")'.dependencies]\nepoll = \"1\"\n\n\
    [target.'cfg(windows)'.dependencies]\nwinsock = \"2\"\n";

fn app_with(tables: &str) -> ProjectBuilder {
    project()
        .file("Fracht.toml", &format!("{HEAD}{tables}"))
        .file("src/main.cpp", "int main() {}\n")
        .file("include/.keep", "")
        .file("tests/.keep", "")
}

fn app(tables: &str) -> Project {
    app_with(tables).build()
}

fn packages() -> RegistryBuilder {
    registry()
        .package("fmt", "10.2.1")
        .package("epoll", "1.0.0")
        .package("winsock", "2.0.0")
        .package("mock", "1.0.0")
}

fn mac(p: &Project) -> Toolchain {
    p.install(fakecc::clang("17.0.0").target(MAC))
}

/// Whether the home holds a copy of `name`, as a download leaves one.
fn fetched(p: &Project, name: &str) -> bool {
    p.home_files().keys().any(|file| file.contains(&format!("/{name}-")))
}

#[test]
fn a_dependency_is_built_where_its_condition_holds_and_locked_everywhere() {
    let p = app(BY_SYSTEM);
    packages().publish(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling epoll src/epoll.cpp")
        .stderr_lacks("winsock");
    let link = gcc.link_of("bin/app");
    assert!(link.args.iter().any(|arg| arg.ends_with("libepoll.a")), "{:?}", link.args);
    assert!(!link.args.iter().any(|arg| arg.contains("winsock")), "{:?}", link.args);
    let lock = p.read("Fracht.lock");
    for name in ["epoll", "fmt", "winsock"] {
        assert!(lock.contains(&format!("name = \"{name}\"")), "{lock}");
    }
    assert!(fetched(&p, "epoll") && !fetched(&p, "winsock"));

    let clang = mac(&p);
    p.fracht("build")
        .toolchain(&clang)
        .assert()
        .success()
        .stderr_has("Compiling fmt src/fmt.cpp")
        .stderr_lacks("epoll")
        .stderr_lacks("winsock");
    assert_eq!(clang.compiled_sources(), ["fmt.cpp", "main.cpp"]);
    assert_eq!(p.read("Fracht.lock"), lock, "the lockfile is the same on every system");
    p.fracht("build --locked").toolchain(&clang).assert().success();
}

#[test]
fn target_flips_which_conditions_hold() {
    let p = app(BY_SYSTEM);
    packages().publish(&p);
    let clang = mac(&p);
    let arm = p.install(fakecc::gcc("13.2.0").cross(ARM_LINUX));
    p.fracht("build").toolchain(&clang).assert().success().stderr_lacks("epoll");
    p.fracht(&format!("build --target {ARM_LINUX}"))
        .on_path_only(&[&arm])
        .assert()
        .success()
        .stderr_has("Compiling epoll src/epoll.cpp")
        .stderr_lacks("winsock");
    assert!(arm.compiled_sources().contains(&"epoll.cpp".to_owned()));
}

#[test]
fn a_conditional_dev_dependency_counts_for_the_tests_where_it_holds() {
    let p = app_with("[target.'cfg(os = \"linux\")'.dev-dependencies]\nmock = \"1\"\n")
        .file("tests/app_test.cpp", "int main() {}\n")
        .build();
    packages().publish(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test").toolchain(&gcc).assert().success().stderr_has("Compiling mock src/mock.cpp");
    let clang = mac(&p);
    p.fracht("test").toolchain(&clang).assert().success().stderr_lacks("mock");
}

#[test]
fn a_conditional_build_dependency_is_built_for_this_machine_where_it_holds_for_the_target() {
    let tables = "[target.'cfg(arch = \"aarch64\")'.build-dependencies]\n\
                  schemac = { path = \"../schemac\" }\n\n\
                  [[target.'cfg(arch = \"aarch64\")'.generate]]\nname = \"schema\"\n\
                  tool = \"${bin:schemac}\"\ninputs = [\"greeting.schema\"]\n\
                  args = [\"greeting.schema\", \"-o\", \"${output}\"]\noutputs = [\"greeting.hpp\"]\n";
    let p = project()
        .file("app/Fracht.toml", &format!("{HEAD}{tables}"))
        .file("app/greeting.schema", "// fakegen output: #define GREETING 1\n")
        .file("app/include/.keep", "")
        .file("app/tests/.keep", "")
        .file("app/src/main.cpp", "int main() {}\n")
        .file(
            "schemac/Fracht.toml",
            "[package]\nname = \"schemac\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n",
        )
        .file("schemac/include/.keep", "")
        .file("schemac/tests/.keep", "")
        .file("schemac/src/main.cpp", "// fakecc generator\nint main() {}\n")
        .build();
    let app = p.root().join("app");
    let native = p.install(fakecc::gcc("13.2.0"));
    let arm = p.install(fakecc::gcc("13.2.0").cross(ARM_LINUX));
    p.fracht("build").dir(&app).toolchain(&native).assert().success().stderr_lacks("schemac");
    native.clear_invocations();
    p.fracht(&format!("build --target {ARM_LINUX}"))
        .dir(&app)
        .on_path_only(&[&native, &arm])
        .env("CXX", arm.cxx())
        .assert()
        .success()
        .stderr_has("  Generating app schema");
    assert!(native.compilation_of("schemac/src/main.cpp").program.ends_with("g++"));

    // No tool is built for a target its condition does not hold for, so
    // the build asks for no compiler of this machine.
    let manifest = fs::read_to_string(app.join("Fracht.toml")).unwrap();
    fs::write(app.join("Fracht.toml"), manifest.replace("aarch64", "x86")).unwrap();
    p.fracht(&format!("build --target {ARM_LINUX}"))
        .dir(&app)
        .on_path_only(&[&arm])
        .assert()
        .success()
        .stderr_lacks("schemac");
}

#[test]
fn a_published_package_passes_its_conditions_on_in_the_index_line() {
    let p = app("[dependencies]\nnet = \"1\"\n");
    let registry = packages()
        .package("net", "1.0.0")
        .manifest_tables(
            "[target.'cfg(unix)'.dependencies]\nepoll = \"1\"\n\
             [target.'cfg(windows)'.dependencies]\nwinsock = \"2\"\n\
             [target.'cfg(windows)'.dev-dependencies]\nmock = \"1\"\n",
        )
        .publish(&p);
    let index = fs::read_to_string(registry.dir().join("3/n/net")).unwrap();
    assert!(index.contains(r#"{"name":"epoll","req":"^1","target":"cfg(unix)"}"#), "{index}");
    assert!(index.contains(r#""v":4"#), "{index}");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling epoll src/epoll.cpp")
        .stderr_lacks("winsock");
    let lock = p.read("Fracht.lock");
    assert!(lock.contains("name = \"winsock\"") && !lock.contains("mock"), "{lock}");
    assert!(!fetched(&p, "winsock"));
    p.fracht(&format!("tree --target {LINUX}"))
        .assert()
        .success()
        .stdout_has("    └── winsock 2.0.0 [cfg(windows), not for this target]")
        .stdout_lacks("mock");
}

#[test]
fn entries_of_one_dependency_in_several_tables_add_up_where_they_hold() {
    let p = app("[dependencies]\nnet = \"1\"\n\n\
         [target.'cfg(os = \"linux\")'.dependencies]\nnet = { version = \"1\", features = [\"epoll\"] }\n\n\
         [target.'cfg(windows)'.dependencies]\nnet = { version = \"2\" }\n");
    packages().package("net", "1.0.0").manifest_tables("[features]\nepoll = []\n").publish(&p);
    p.fracht("tree").assert().failure().stderr_has(
        "`net` is under [dependencies] and under [target.'cfg(windows)'.dependencies] with another \
         version requirement",
    );
    let manifest = p.read("Fracht.toml").replace("version = \"2\"", "version = \"1\"");
    p.write("Fracht.toml", &manifest);
    p.fracht(&format!("tree --target {LINUX}"))
        .assert()
        .success()
        .stdout_has("└── net 1.0.0 (default) features: epoll");
    p.fracht(&format!("tree --target {MAC}")).assert().success().stdout_lacks("features: epoll");
}

#[test]
fn tree_and_metadata_show_each_condition_and_whether_it_holds() {
    let p = app(BY_SYSTEM);
    packages().publish(&p);
    p.fracht(&format!("tree --target {LINUX}")).assert().success().stdout_has(
        "app 0.1.0\n├── epoll 1.0.0 (default) [cfg(os = \"linux\")]\n├── fmt 10.2.1 (default)\n\
             └── winsock 2.0.0 [cfg(windows), not for this target]",
    );
    p.fracht(&format!("tree --target {WINDOWS}"))
        .assert()
        .success()
        .stdout_has("├── winsock 2.0.0 (default) [cfg(windows)]")
        .stdout_has("epoll 1.0.0 [cfg(os = \"linux\"), not for this target]");

    let json = p.fracht(&format!("metadata --target {MAC}")).assert().success().stdout_json();
    let shown: Vec<String> = json["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| format!("{} {} {}", entry["name"], entry["targets"], entry["on-target"]))
        .collect();
    assert_eq!(
        shown,
        [
            r#""epoll" ["cfg(os = \"linux\")"] false"#,
            r#""fmt" null null"#,
            r#""winsock" ["cfg(windows)"] false"#
        ]
    );
    let json = p.fracht(&format!("metadata --target {LINUX}")).assert().success().stdout_json();
    assert_eq!(json["dependencies"][0]["on-target"], true);
}

#[test]
fn fetch_downloads_every_system_so_any_target_builds_offline() {
    let p = app(BY_SYSTEM);
    let registry = packages().publish(&p);
    p.fracht("fetch").assert().success().stderr_has("Fetched 3 packages");
    assert!(fetched(&p, "epoll") && fetched(&p, "winsock"));
    fs::remove_dir_all(registry.dir()).unwrap();
    let clang = mac(&p);
    let arm = p.install(fakecc::gcc("13.2.0").cross(ARM_LINUX));
    p.fracht("build --offline").toolchain(&clang).assert().success();
    p.fracht(&format!("build --offline --target {ARM_LINUX}"))
        .on_path_only(&[&arm])
        .assert()
        .success()
        .stderr_has("Compiling epoll src/epoll.cpp");
}

#[test]
fn vendor_copies_the_dependencies_of_every_system() {
    let p = app(BY_SYSTEM);
    packages().publish(&p);
    p.fracht("vendor")
        .assert()
        .success()
        .stderr_has("Vendored epoll 1.0.0")
        .stderr_has("Vendored winsock 2.0.0");
    assert!(p.root().join("vendor/winsock-2.0.0/Fracht.toml").is_file());
}

#[test]
fn add_and_remove_take_the_condition_of_the_target_table() {
    let p = app("[dependencies]\nfmt = \"10\"\n");
    packages().publish(&p);
    p.fracht("add epoll --target")
        .arg("cfg(os = \"linux\")")
        .assert()
        .success()
        .stderr_has("Added epoll to [target.'cfg(os = \"linux\")'.dependencies]");
    let manifest = p.read("Fracht.toml");
    assert!(
        manifest.ends_with("\n[target.'cfg(os = \"linux\")'.dependencies]\nepoll = \"1.0.0\"\n"),
        "{manifest}"
    );
    assert!(p.read("Fracht.lock").contains("name = \"epoll\""));
    p.fracht("add --dev mock --target cfg(unix)").assert().success();
    assert!(p.read("Fracht.toml").contains("[target.'cfg(unix)'.dev-dependencies]\nmock = "));
    p.fracht("add winsock --target")
        .arg("cfg(feature = \"x\")")
        .assert()
        .failure()
        .stderr_has("names the feature `x`, but a dependency cannot depend on a feature");

    p.fracht("remove epoll").assert().failure().stderr_has(
        "it is under [target.'cfg(os = \"linux\")'.dependencies]; to remove it from there, run \
         `fracht remove epoll --target 'cfg(os = \"linux\")'`",
    );
    p.fracht("remove epoll --target")
        .arg("cfg(os = \"linux\")")
        .assert()
        .success()
        .stderr_has("Removed epoll from the tables of [target.'cfg(os = \"linux\")']");
    let manifest = p.read("Fracht.toml");
    assert!(!manifest.contains("epoll") && !manifest.contains("linux"), "{manifest}");
    assert!(manifest.contains("[target.'cfg(unix)'.dev-dependencies]\nmock = "), "{manifest}");
    assert!(!p.read("Fracht.lock").contains("epoll"));
}

#[test]
fn a_workspace_member_takes_a_conditional_dependency_from_the_workspace() {
    let member = |name: &str, tables: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n{tables}")
    };
    let p = project()
        .file(
            "Fracht.toml",
            "[workspace]\nmembers = [\"a\", \"b\"]\n\n[workspace.dependencies]\nnet = \"1\"\n",
        )
        .file(
            "a/Fracht.toml",
            &member(
                "a",
                "[target.'cfg(windows)'.dependencies]\nnet = { workspace = true, features = [\"tls\"] }\n",
            ),
        )
        .file("a/include/.keep", "")
        .file("a/tests/.keep", "")
        .file("a/src/main.cpp", "int main() {}\n")
        .file("b/Fracht.toml", &member("b", "[dependencies]\nnet = { workspace = true }\n"))
        .file("b/include/.keep", "")
        .file("b/tests/.keep", "")
        .file("b/src/main.cpp", "int main() {}\n")
        .build();
    packages().package("net", "1.0.0").manifest_tables("[features]\ntls = []\n").publish(&p);
    p.fracht(&format!("tree -p b --target {LINUX}"))
        .assert()
        .success()
        .stdout_has("└── net 1.0.0 (default)")
        .stdout_lacks("tls");
    p.fracht(&format!("tree -p b --target {WINDOWS}"))
        .assert()
        .success()
        .stdout_has("└── net 1.0.0 (default) features: tls");
    p.fracht(&format!("tree -p a --target {LINUX}"))
        .assert()
        .success()
        .stdout_has("└── net 1.0.0 [cfg(windows), not for this target]");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build -p a").toolchain(&gcc).assert().success().stderr_lacks("Compiling net");
}
