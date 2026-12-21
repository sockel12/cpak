//! `[features]`, `cfg(feature = …)` and the flags that choose features.

use fracht_testkit::fakecc::{self, Invocation};
use fracht_testkit::{Project, machine, package, project, registry, unchecked_archive};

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
fn a_dependency_gets_the_features_its_user_asks_for() {
    let p = app_with("zip = { version = \"1\", features = [\"small\"], default-features = false }");
    registry().package("zip", "1.0.0").manifest_tables(FAST).publish(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    let compile = joined(&gcc.compilation_of("src/main.cpp"));
    assert!(compile.contains("-DZIP_SMALL") && !compile.contains("ZIP_FAST"), "{compile}");
    p.fracht("tree").assert().success().stdout_has("└── zip 1.0.0 (default) features: small");
}

/// `net` switches on its optional dependency `ssl` with its feature `tls`;
/// the application asks for that with its own feature `secure`.
fn app_with_optional_ssl() -> (Project, fracht_testkit::Registry) {
    let p = package("app")
        .file(
            "Fracht.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
             [features]\nsecure = [\"net/tls\"]\n\n[dependencies]\nnet = \"1\"\n",
        )
        .build();
    let reg = registry()
        .package("net", "1.0.0")
        .manifest_tables(
            "ssl = { version = \"3\", optional = true }\n\n[features]\ntls = [\"dep:ssl\"]\n\n\
             [target.'cfg(feature = \"tls\")'.exports]\ndefines = [\"NET_TLS\"]\n",
        )
        .package("ssl", "3.0.0")
        .publish(&p);
    (p, reg)
}

#[test]
fn an_optional_dependency_is_locked_with_every_feature_but_built_only_where_switched_on() {
    let (p, reg) = app_with_optional_ssl();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let ssl_archive = reg.archive_path("ssl", "3.0.0");
    let archive = std::fs::read(&ssl_archive).unwrap();
    std::fs::remove_file(&ssl_archive).unwrap();

    p.fracht("build --offline --features secur")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: package `app` has no feature `secur`");
    p.fracht("build").toolchain(&gcc).assert().success().stderr_lacks("ssl");
    assert_eq!(gcc.compiled_sources(), ["app.cpp", "main.cpp", "net.cpp"]);
    let lock = p.read("Fracht.lock");
    assert!(lock.contains("name = \"ssl\"\nversion = \"3.0.0\"\nsource = \"default\""), "{lock}");
    p.fracht("tree").assert().success().stdout_lacks("ssl");

    std::fs::write(&ssl_archive, archive).unwrap();
    p.fracht("fetch").assert().success().stderr_has("Fetched 2 packages[..]");
    std::fs::remove_file(&ssl_archive).unwrap();
    gcc.clear_invocations();
    p.fracht("build --offline --features secure")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling ssl src/ssl.cpp");
    let compile = joined(&gcc.compilation_of("src/main.cpp"));
    assert!(compile.contains("-DNET_TLS"), "{compile}");
    p.fracht("tree --features secure")
        .assert()
        .success()
        .stdout_has("└── net 1.0.0 (default) features: tls")
        .stdout_has("    └── ssl 3.0.0 (default)");

    for flags in ["--all-features", "--no-default-features", "--features secure", ""] {
        p.fracht(&format!("build --offline {flags}")).toolchain(&gcc).assert().success();
        assert_eq!(p.read("Fracht.lock"), lock, "{flags}");
    }
    p.fracht("build --locked --features secure").toolchain(&gcc).assert().success();
    p.fracht("vendor").assert().success().stderr_has("Vendored ssl 3.0.0");
}

#[test]
fn an_optional_dependency_of_a_dependency_that_nobody_asks_for_is_not_locked() {
    let (p, _reg) = app_with_optional_ssl();
    p.write("Fracht.toml", &p.read("Fracht.toml").replace("secure = [\"net/tls\"]", "secure = []"));
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build --all-features").toolchain(&gcc).assert().success();
    assert!(!p.read("Fracht.lock").contains("ssl"));
}

#[test]
fn mistakes_in_what_is_asked_of_dependencies_are_named() {
    let (p, _reg) = app_with_optional_ssl();
    let manifest = p.read("Fracht.toml");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let fails = |manifest: String| {
        p.write("Fracht.toml", &manifest);
        p.fracht("build").toolchain(&gcc).assert().failure()
    };
    fails(manifest.replace("net = \"1\"", "net = { version = \"1\", features = [\"tsl\"] }"))
        .stderr_has(
            "Because app depends on net ^1 with feature `tsl` and net 1.0.0 does not declare the \
             feature `tsl` (its features are `tls`), the dependencies of app cannot be satisfied.",
        );
    fails(manifest.replace("net/tls", "net/tsl"))
        .stderr_has("net 1.0.0 does not declare the feature `tsl` (its features are `tls`)");
    fails(manifest.replace("net/tls", "dep:net")).stderr_has(
        "the feature `secure` under [features] lists `dep:net`, but `net` is not optional",
    );
    fails(manifest.replace("net/tls", "dep:ssl"))
        .stderr_has("the feature `secure` under [features] lists `dep:ssl`, but `ssl` is not under [dependencies]")
        .stderr_has("  its dependencies are `net`; correct the name or add the dependency");
    fails(
        manifest
            .replace("net = \"1\"", "net = { version = \"1\", optional = true }")
            .replace("[\"net/tls\"]", "[]"),
    )
    .stderr_has("`net` under [dependencies] is optional, but no feature switches it on");
    fails(format!(
        "{manifest}\n[dev-dependencies]\nmock = {{ version = \"1\", optional = true }}\n"
    ))
    .stderr_has("`mock` under [dev-dependencies] is optional, but only [dependencies] can be");
}

/// The application depends on `zip` with its defaults; its dev-dependency
/// `mock` asks for `small` as well.
fn app_whose_tests_want_more_of_zip() -> Project {
    let p = package("app")
        .file(
            "Fracht.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
             [dependencies]\nzip = \"1\"\n\n[dev-dependencies]\nmock = \"1\"\n",
        )
        .build();
    registry()
        .package("zip", "1.0.0")
        .manifest_tables(FAST)
        .package("mock", "1.0.0")
        .manifest_tables("zip = { version = \"1\", features = [\"small\"] }\n")
        .publish(&p);
    p
}

#[test]
fn the_tests_get_their_own_features_without_disturbing_the_build() {
    let p = app_whose_tests_want_more_of_zip();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    p.fracht("test").toolchain(&gcc).assert().success();
    p.fracht("build").toolchain(&gcc).assert().success().stderr_lacks("Compiling");
    p.fracht("test").toolchain(&gcc).assert().success().stderr_lacks("Compiling");

    let program = joined(&gcc.compilation_of("src/main.cpp"));
    assert!(program.contains("-DZIP_FAST") && !program.contains("ZIP_SMALL"), "{program}");
    let tests = joined(&gcc.compilation_of("tests/app_test.cpp"));
    assert!(tests.contains("-DZIP_FAST -DZIP_SMALL"), "{tests}");

    let zips: Vec<String> = std::fs::read_dir(p.root().join("build/dev/deps"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("zip-1.0.0-"))
        .collect();
    assert_eq!(zips.len(), 2, "{zips:?}");
    assert!(p.root().join("build/dev/lib/libapp.a").is_file());
    assert!(p.root().join("build/dev/test/lib/libapp.a").is_file());

    let database: serde_json::Value =
        serde_json::from_str(&p.read("build/compile_commands.json")).unwrap();
    let entries = database.as_array().unwrap();
    let of = |file: &str| -> Vec<String> {
        entries
            .iter()
            .filter(|entry| entry["file"].as_str().unwrap().ends_with(file))
            .map(|entry| entry["arguments"].to_string())
            .collect()
    };
    for file in ["src/app.cpp", "src/main.cpp", "tests/app_test.cpp", "src/zip.cpp"] {
        assert_eq!(of(file).len(), 1, "{file} in {database}");
    }
    assert!(!of("src/app.cpp")[0].contains("ZIP_SMALL"));
    assert!(of("tests/app_test.cpp")[0].contains("ZIP_SMALL"));

    p.fracht("tree")
        .assert()
        .success()
        .stdout_has(
            "├── zip 1.0.0 (default) features: default, fast; with tests: default, fast, small",
        )
        .stdout_has("└── mock 1.0.0 (default) [dev]");
}

#[test]
fn add_writes_features_and_makes_an_optional_dependency_switchable() {
    let (p, _reg) = app_with_optional_ssl();
    p.fracht("add ssl --optional --features x")
        .assert()
        .failure()
        .stderr_has("ssl 3.0.0 does not declare the feature `x` (it declares no features)");
    p.fracht("add ssl@3 --optional")
        .assert()
        .success()
        .stderr_has("Added ssl to [dependencies]")
        .stderr_has("note: the feature `ssl` under [features] switches it on: `fracht build --features ssl`");
    let manifest = p.read("Fracht.toml");
    assert!(manifest.contains("ssl = { version = \"3\", optional = true }"), "{manifest}");
    assert!(manifest.contains("ssl = [\"dep:ssl\"]"), "{manifest}");
    p.fracht("add net@1 --features tls").assert().success();
    assert!(p.read("Fracht.toml").contains("net = { version = \"1\", features = [\"tls\"] }"));
    p.fracht("add mock --dev --optional").assert().failure().stderr_has("cannot be used with");
}

#[test]
fn metadata_and_tree_show_the_features_that_are_on() {
    let p = http();
    let json = p.fracht("metadata --features compress").assert().success().stdout_json();
    assert_eq!(json["package"]["features"]["full"], serde_json::json!(["tls", "compress"]));
    assert_eq!(json["build"]["features"], serde_json::json!(["compress", "default", "tls"]));

    p.fracht("tree").assert().success().stdout_has("http 1.0.0 features: default, tls");
    p.fracht("tree --features compress")
        .assert()
        .success()
        .stdout_has("http 1.0.0 features: compress, default, tls");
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

#[test]
fn an_older_version_that_declares_a_requested_feature_is_chosen() {
    let p = package("app")
        .file(
            "Fracht.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
             [dependencies]\nnet = { version = \"1\", features = [\"tls\"] }\n",
        )
        .build();
    registry()
        .package("net", "1.0.0")
        .manifest_tables("[features]\ntls = []\n")
        .package("net", "1.1.0")
        .package("net", "1.2.0")
        .publish(&p);

    p.fracht("tree").assert().success().stdout_has("└── net 1.0.0 (default) features: tls");

    p.write("Fracht.toml", &p.read("Fracht.toml").replace("\"1\"", "\"^1.1\""));
    p.fracht("tree").assert().failure().stderr_has(
        "Because app depends on net ^1.1 with feature `tls` and no version of net matching ^1.1 \
         declares the feature `tls` (net 1.1.0 and 1.2.0 do not), the dependencies of app \
         cannot be satisfied.",
    );
}

#[test]
fn switching_off_defaults_that_a_newer_version_no_longer_has_changes_nothing() {
    let p = package("app")
        .file(
            "Fracht.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
             [dependencies]\nlibx = \"1\"\n",
        )
        .build();
    registry()
        .package("base", "1.0.0")
        .manifest_tables("[features]\ndefault = []\n")
        .package("base", "1.1.0")
        .package("libx", "1.0.0")
        .manifest_tables("base = { version = \"1\", default-features = false }\n")
        .publish(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));

    p.fracht("build").toolchain(&gcc).assert().success();
    p.fracht("tree").assert().success().stdout_has("    └── base 1.1.0");
}

const NOWHERE_GIT: &str = "file:///nowhere/g.git";

/// `net`, a path dependency, has an optional git dependency `g` behind its
/// feature `tls` and an optional url dependency `blob` behind `zip`; `blob`
/// has an optional git dependency of its own.
fn app_with_optional_sources(git: &str, url: &str, sha256: &str) -> Project {
    let p = app_with("net = { path = \"../net\" }");
    p.write(
        "../net/Fracht.toml",
        &format!(
            "[package]\nname = \"net\"\nversion = \"1.0.0\"\ncxx-std = \"17\"\n\n\
             [dependencies]\ng = {{ git = \"{git}\", tag = \"v1.0.0\", optional = true }}\n\
             blob = {{ url = \"{url}\", sha256 = \"{sha256}\", optional = true }}\n\n\
             [features]\ntls = [\"dep:g\"]\nzip = [\"dep:blob\"]\n"
        ),
    );
    p
}

fn switch_on(p: &Project, features: &str) {
    let manifest = p.read("Fracht.toml");
    p.write("Fracht.toml", &format!("{manifest}\n[features]\n{features}\n"));
}

#[test]
fn an_optional_git_or_url_dependency_that_nothing_switches_on_is_not_fetched() {
    let p = app_with_optional_sources(NOWHERE_GIT, "file:///nowhere/blob.fracht", &"0".repeat(64));
    let gcc = p.install(fakecc::gcc("13.2.0"));
    for command in ["build", "build --offline", "build --offline --locked", "test --offline"] {
        p.fracht(command).toolchain(&gcc).assert().success();
    }
    let lock = p.read("Fracht.lock");
    assert!(!lock.contains("name = \"g\"") && !lock.contains("blob"), "{lock}");
    p.fracht("tree --offline").assert().success().stdout_lacks("blob").stdout_lacks("── g ");
    p.fracht("metadata").assert().success();
    p.fracht("fetch --offline").assert().success();
    p.fracht("vendor --offline").assert().success();
    let vendored = p.root().join("vendor").read_dir().into_iter().flatten().flatten();
    assert!(vendored.map(|entry| entry.file_name()).all(|name| {
        !name.to_string_lossy().starts_with("g-") && !name.to_string_lossy().starts_with("blob-")
    }));

    switch_on(&p, "secure = [\"net/tls\"]");
    p.fracht("build").toolchain(&gcc).assert().failure().stderr_has("error: the dependency `g`: ");
    p.fracht("build --offline")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("the dependency `g`: ");
    p.write("Fracht.toml", &p.read("Fracht.toml").replace("net/tls", "net/zip"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: the dependency `blob`: ");
}

#[test]
fn an_optional_url_dependency_is_fetched_once_a_feature_switches_it_on() {
    let manifest = format!(
        "[package]\nname = \"blob\"\nversion = \"1.0.0\"\ncxx-std = \"17\"\n\n\
         [dependencies]\ndeep = {{ git = \"{NOWHERE_GIT}\", branch = \"main\", optional = true }}\n\n\
         [features]\nextra = [\"dep:deep\"]\n\n\
         [target.'cfg(feature = \"extra\")'.exports]\ndefines = [\"BLOB_EXTRA\"]\n"
    );
    let contents = unchecked_archive(&[
        ("Fracht.toml", &manifest),
        ("src/blob.cpp", "int blob() { return 1; }\n"),
    ]);
    let sha256 = fracht_core::checksum::Sha256::of(&contents);
    let tmp = package("tmp").build();
    let archive = tmp.root().with_file_name("blob-1.0.0.fracht");
    std::fs::write(&archive, &contents).unwrap();
    let url = format!("file://{}", archive.display());
    let p = app_with_optional_sources(NOWHERE_GIT, &url, sha256.as_str());
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success().stderr_lacks("blob");

    switch_on(&p, "wide = [\"net/zip\"]");
    p.fracht("build").toolchain(&gcc).assert().success().stderr_lacks("Compiling blob");
    let lock = p.read("Fracht.lock");
    assert!(
        lock.contains(&format!("name = \"blob\"\nversion = \"1.0.0\"\nsource = \"url+{url}\""))
    );
    assert!(!lock.contains("deep"), "{lock}");

    std::fs::remove_file(&archive).unwrap();
    p.fracht("build --offline --locked --features wide")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling blob src/blob.cpp");
    let compile = joined(&gcc.compilation_of("src/main.cpp"));
    assert!(!compile.contains("BLOB_EXTRA"), "{compile}");
    p.fracht("tree --offline --features wide")
        .assert()
        .success()
        .stdout_has("└── net 1.0.0 ([..]) features: zip")
        .stdout_has("    └── blob 1.0.0 (file://[..]blob-1.0.0.fracht)")
        .stdout_lacks("deep");
}

#[test]
fn an_optional_git_dependency_is_cloned_once_a_feature_switches_it_on() {
    let p = package("tmp").build();
    let Some(git) = machine::git() else { return };
    let repository = p.root().with_file_name("g");
    p.write("../g/Fracht.toml", "[package]\nname = \"g\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n");
    p.write("../g/src/g.cpp", "int g() { return 1; }\n");
    for args in ["init --quiet", "add .", "commit --quiet -m one", "tag v1.0.0"] {
        p.command(git.to_str().unwrap())
            .args("-c user.name=t -c user.email=t@example.invalid -C ../g")
            .args(args)
            .assert()
            .success();
    }
    let url = format!("file://{}", repository.display());
    let p2 = app_with_optional_sources(&url, "file:///nowhere/blob.fracht", &"0".repeat(64));
    let gcc = p2.install(fakecc::gcc("13.2.0"));
    p2.fracht("build").toolchain(&gcc).assert().success();
    assert!(!p2.home().join(".fracht/git").exists());

    switch_on(&p2, "secure = [\"net/tls\"]");
    p2.fracht("build").toolchain(&gcc).assert().success().stderr_lacks("Compiling g");
    assert!(p2.read("Fracht.lock").contains(&format!("source = \"git+{url}?tag=v1.0.0#")));
    std::fs::remove_dir_all(&repository).unwrap();
    p2.fracht("build --offline --locked --features secure")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling g src/g.cpp");
    p2.fracht("tree --offline --features secure")
        .assert()
        .success()
        .stdout_has("    └── g 1.0.0 (file://[..]/g#[..])");
}
