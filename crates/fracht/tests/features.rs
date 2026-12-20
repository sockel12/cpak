//! `[features]`, `cfg(feature = …)` and the flags that choose features.

use fracht_testkit::fakecc::{self, Invocation};
use fracht_testkit::{Project, package, project, registry};

const HTTP: &str = "[package]\nname = \"http\"\nversion = \"1.0.0\"\ncxx-std = \"17\"\n\n\
[features]\ndefault = [\"tls\"]\ntls = []\ncompress = []\nfull = [\"tls\", \"compress\"]\n\n\
[target.'cfg(feature = \"tls\")'.exports]\ndefines = [\"HTTP_TLS\"]\n\n\
[target.'cfg(not(feature = \"tls\"))'.build]\nexclude = [\"src/tls/**\"]\n\n\
[target.'cfg(feature = \"compress\")'.build]\ndefines = [\"HTTP_COMPRESS\"]\n";

fn http() -> Project {
    package("http")
        .file("Fracht.toml", HTTP)
        .file("src/tls/session.cpp", "int session() { return 1; }\n")
        .file("tests/http_test.cpp", "int main() {}\n")
        .build()
}

fn joined(call: &Invocation) -> String {
    call.args.join(" ")
}

#[test]
fn features_choose_the_tables_that_apply() {
    let p = http();
    let gcc = p.install(fakecc::gcc("13.2.0"));

    p.fracht("build").toolchain(&gcc).assert().success();
    assert_eq!(gcc.compiled_sources(), ["http.cpp", "main.cpp", "session.cpp"]);
    let compile = joined(&gcc.compilation_of("src/http.cpp"));
    assert!(compile.contains(" -DHTTP_TLS -MD "), "{compile}");

    gcc.clear_invocations();
    p.fracht("build --no-default-features --features compress").toolchain(&gcc).assert().success();
    assert!(!gcc.compiled_sources().contains(&"session.cpp".to_owned()));
    let compile = joined(&gcc.compilation_of("src/http.cpp"));
    assert!(compile.contains(" -DHTTP_COMPRESS -MD ") && !compile.contains("TLS"), "{compile}");

    gcc.clear_invocations();
    p.fracht("build --no-default-features --features full").toolchain(&gcc).assert().success();
    let compile = joined(&gcc.compilation_of("src/http.cpp"));
    assert!(compile.contains(" -DHTTP_TLS -DHTTP_COMPRESS -MD "), "{compile}");

    gcc.clear_invocations();
    p.fracht("build --all-features").toolchain(&gcc).assert().success().stderr_lacks("Compiling");
    p.fracht("build --features tls,compress --features full")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_lacks("Compiling");

    p.fracht("test --no-default-features").toolchain(&gcc).assert().success();
    let database = p.read("build/compile_commands.json");
    assert!(!database.contains("session.cpp") && !database.contains("HTTP_TLS"), "{database}");
    p.fracht("compdb --features compress").toolchain(&gcc).assert().success();
    let database = p.read("build/compile_commands.json");
    assert!(database.contains("session.cpp") && database.contains("HTTP_COMPRESS"), "{database}");
    p.fracht("run --features full").toolchain(&gcc).assert().success();

    let tools = p.install_tools(fakecc::clang_tools("18.1.8"));
    p.fracht("tidy --no-default-features").toolchain(&gcc).clang_tools(&tools).assert().success();
    assert_eq!(tools.tidied_sources(), ["http.cpp", "http_test.cpp", "main.cpp"]);
}

#[test]
fn a_feature_that_does_not_exist_is_named_with_those_that_do() {
    let p = http();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build --features tsl")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: package `http` has no feature `tsl`")
        .stderr_has(
            "  its features are `compress`, `default`, `full` and `tls`; correct the name given \
             to --features, or declare the feature under [features] in its Fracht.toml",
        );
    p.fracht("metadata --features tsl").assert().failure().stderr_has("has no feature `tsl`");
    p.fracht("tree --features tsl").assert().failure().stderr_has("has no feature `tsl`");

    p.write("Fracht.toml", &HTTP.replace("feature = \"compress\"", "feature = \"compres\""));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has(
            "[target.'cfg(feature = \"compres\")'] names the feature `compres`, which this \
             package does not declare, so the table would never apply",
        )
        .stderr_has(
            "  its features are `compress`, `default`, `full` and `tls`; correct the name or \
             declare the feature under [features]",
        );

    p.write("Fracht.toml", &HTTP.replace("[\"tls\", \"compress\"]", "[\"tls\", \"zip\"]"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has(
            "the feature `full` under [features] lists `zip`, which is not a feature of this package",
        )
        .stderr_has(
            "  its features are `compress`, `default`, `full` and `tls`; list only features \
             declared under [features]",
        );

    p.write("Fracht.toml", &HTTP.replace("compress = []", "Compress = []"));
    p.fracht("build").toolchain(&gcc).assert().failure().stderr_has(
        "invalid feature name `Compress`: it must start with a lowercase letter or a digit",
    );
}

#[test]
fn a_package_without_features_refuses_only_named_ones() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build --all-features --no-default-features").toolchain(&gcc).assert().success();
    p.fracht("build --features tls")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has(
            "error: package `app` declares no features, so --features cannot switch on `tls`",
        )
        .stderr_has("  declare it under [features] in its Fracht.toml, or leave out --features");
}

const FAST: &str = "[features]\ndefault = [\"fast\"]\nfast = []\nsmall = []\n\n\
[target.'cfg(feature = \"fast\")'.exports]\ndefines = [\"ZIP_FAST\"]\n\n\
[target.'cfg(feature = \"small\")'.exports]\ndefines = [\"ZIP_SMALL\"]\n";

#[test]
fn a_dependency_is_built_with_its_default_features() {
    let p = app_with("zip = \"1\"");
    registry().package("zip", "1.0.0").manifest_tables(FAST).publish(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build --no-default-features").toolchain(&gcc).assert().success();
    let compile = joined(&gcc.compilation_of("src/main.cpp"));
    assert!(compile.contains("-DZIP_FAST") && !compile.contains("ZIP_SMALL"), "{compile}");

    p.fracht("tree")
        .assert()
        .success()
        .stdout_has("└── zip 1.0.0 (default) features: default, fast");
}

fn app_with(dependency: &str) -> Project {
    let manifest = format!(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
         [dependencies]\n{dependency}\n"
    );
    package("app").file("Fracht.toml", &manifest).build()
}

#[test]
fn a_mistake_in_the_features_of_a_dependency_is_reported_too() {
    let p = app_with("zip = { path = \"../zip\" }");
    let broken = FAST.replace("feature = \"small\"", "feature = \"smal\"");
    p.write(
        "../zip/Fracht.toml",
        &format!("[package]\nname = \"zip\"\nversion = \"1.0.0\"\n\n{broken}"),
    );
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("names the feature `smal`, which this package does not declare");
}

#[test]
fn features_of_dependencies_are_not_chosen_yet() {
    let p = app_with("zip = { version = \"1\", features = [\"small\"] }");
    p.fracht("tree").assert().failure().stderr_has("unknown field `features`");
}

#[test]
fn metadata_and_tree_show_the_features_that_are_on() {
    let p = http();
    let json = p.fracht("metadata --features compress").assert().success().stdout_json();
    assert_eq!(json["package"]["features"]["full"], serde_json::json!(["tls", "compress"]));
    assert_eq!(json["build"]["features"], serde_json::json!(["compress", "default", "tls"]));

    p.fracht("tree").assert().success().stdout_has("http 1.0.0 features: default, tls");
    p.fracht("tree --no-default-features").assert().success().stdout_lacks("features");

    package("app").build().fracht("metadata").assert().success().stdout_lacks("features");
}

#[test]
fn a_cmake_option_follows_a_feature() {
    let manifest = "[package]\nname = \"greet\"\nversion = \"1.2.0\"\ncxx-std = \"11\"\n\n\
        [features]\ndefault = [\"shout\"]\nshout = []\n\n\
        [build]\nsystem = \"cmake\"\n\n[build.cmake]\noptions = { GREET_SHOUT = \"OFF\" }\n\n\
        [target.'cfg(feature = \"shout\")'.build.cmake]\noptions = { GREET_SHOUT = \"ON\" }\n\n\
        [exports]\nlibs = [\"greet\"]\n";
    let p = project()
        .file("Fracht.toml", manifest)
        .file("CMakeLists.txt", "project(greet CXX)\n# installs: lib/libgreet.a\n")
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build").toolchain(&gcc).cmake(&cmake).assert().success();
    assert!(cmake.configurations().last().unwrap().has("-DGREET_SHOUT=ON"));
    p.fracht("build --no-default-features").toolchain(&gcc).cmake(&cmake).assert().success();
    assert!(cmake.configurations().last().unwrap().has("-DGREET_SHOUT=OFF"));
}
