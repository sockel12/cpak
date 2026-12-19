use cpak_testkit::{fakecc, project};

#[test]
fn new_creates_an_application_that_builds_runs_and_tests() {
    let p = project().build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.cpak("new my-app")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Created application `my-app` in [..]/my-app");

    for file in [
        "Cpak.toml",
        "include/my-app/my-app.hpp",
        "src/my-app.cpp",
        "src/main.cpp",
        "tests/my-app_test.cpp",
        ".gitignore",
        ".clang-format",
        ".clang-tidy",
    ] {
        assert!(p.root().join("my-app").join(file).is_file(), "{file} is missing");
    }
    assert!(
        p.read("my-app/Cpak.toml").contains(
            "name = \"my-app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\nlicense = \"MIT\"\n"
        )
    );
    assert!(p.read("my-app/include/my-app/my-app.hpp").contains("namespace my_app {"));

    p.cpak("-C my-app run").toolchain(&gcc).assert().success().stdout_has("fake program my-app");
    p.cpak("-C my-app test")
        .toolchain(&gcc)
        .assert()
        .success()
        .stdout_has("fake program my-app-tests");
}

#[test]
fn new_refuses_an_occupied_directory_and_an_invalid_name() {
    let p = project().file("taken/notes.txt", "").build();
    p.cpak("new taken")
        .assert()
        .failure()
        .stderr_has("error: [..]/taken already exists and is not empty");
    p.cpak("new My.App")
        .assert()
        .failure()
        .stderr_has("error: invalid package name `My.App`: it must start with a lowercase letter")
        .stderr_has("use `--name`");
    assert!(!p.root().join("My.App").exists());
    p.cpak("new My.App --name my-app --lib")
        .assert()
        .success()
        .stderr_has("Created library `my-app`");
    assert!(!p.root().join("My.App/src/main.cpp").exists());
}

#[test]
fn init_adds_what_is_missing_and_keeps_what_exists() {
    let p = project().file("src/main.cpp", "// mine\n").build();
    p.cpak("init --name tool --cxx-std 20")
        .arg("--license=MIT OR Apache-2.0")
        .assert()
        .success()
        .stderr_has("Created application `tool`; added [..]Cpak.toml[..]");
    assert_eq!(p.read("src/main.cpp"), "// mine\n");
    assert!(p.read("Cpak.toml").contains("cxx-std = \"20\"\nlicense = \"MIT OR Apache-2.0\"\n"));
    p.cpak("new other")
        .arg("--license=MIT\"")
        .assert()
        .failure()
        .stderr_has("[..]invalid licence `MIT\"`: expected an SPDX expression such as `MIT`[..]");
    assert!(p.root().join("tests/tool_test.cpp").is_file());

    p.cpak("init --name tool")
        .assert()
        .success()
        .stderr_has("note: `tool` already has every file of the template");
}

#[test]
fn standard_of_a_new_package_follows_an_old_compiler() {
    let p = project().build();
    let gcc = p.install(fakecc::gcc("4.4.7"));
    p.cpak("new legacy").toolchain(&gcc).assert().success().stderr_has(
        "note: [..]g++ supports C++98 at most, so the package is set to that instead of C++17",
    );
    assert!(p.read("legacy/Cpak.toml").contains("cxx-std = \"98\""));

    p.cpak("-C legacy test")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling googletest googletest/src/gtest-all.cc")
        .stdout_has("fake program legacy-tests");
    assert!(p.read("legacy/Cpak.lock").contains("version = \"1.8.1\""));

    p.cpak("new modern --cxx-std 14").toolchain(&gcc).assert().success().stderr_lacks("note:");
    assert!(p.read("modern/Cpak.toml").contains("cxx-std = \"14\""));
}

#[test]
fn own_template_replaces_the_built_in_one() {
    let p = project().build();
    p.cpak("new --eject-template").arg(p.home().join(".cpak/templates/default")).assert().success();
    let template = p.home().join(".cpak/templates/default");
    assert!(
        template.join("base/Cpak.toml").is_file() && template.join("bin/src/main.cpp").is_file()
    );

    std::fs::write(
        template.join("base/README.md"),
        "# {{name}}\nNamespace `{{ident}}`, C++{{cxx_std}}.\n",
    )
    .unwrap();
    std::fs::create_dir_all(p.home().join(".cpak/templates/minimal/base")).unwrap();
    std::fs::write(p.home().join(".cpak/templates/minimal/base/Cpak.toml"), "# {{name}}\n")
        .unwrap();

    p.cpak("new my-app --cxx-std 17").assert().success();
    assert_eq!(p.read("my-app/README.md"), "# my-app\nNamespace `my_app`, C++17.\n");
    assert!(p.root().join("my-app/src/main.cpp").is_file());

    p.cpak("new tiny --template minimal").assert().success();
    assert_eq!(p.read("tiny/Cpak.toml"), "# tiny\n");
    assert!(p.root().join("tiny/include").is_dir() && p.root().join("tiny/tests").is_dir());

    p.cpak("new other --template nope")
        .assert()
        .failure()
        .stderr_has("error: there is no template `nope` in [..]templates");
}
