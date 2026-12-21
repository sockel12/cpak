use fracht_testkit::{fakecc, machine, project};

#[test]
fn new_creates_an_application_that_builds_runs_and_tests() {
    let p = project().build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("new my-app")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Created application `my-app` in [..]/my-app");

    for file in [
        "Fracht.toml",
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
        p.read("my-app/Fracht.toml").contains(
            "name = \"my-app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\nlicense = \"MIT\"\n"
        )
    );
    assert!(p.read("my-app/include/my-app/my-app.hpp").contains("namespace my_app {"));

    p.fracht("-C my-app run").toolchain(&gcc).assert().success().stdout_has("fake program my-app");
    p.fracht("-C my-app test")
        .toolchain(&gcc)
        .assert()
        .success()
        .stdout_has("fake program my-app-tests");
}

#[test]
fn new_refuses_an_occupied_directory_and_an_invalid_name() {
    let p = project().file("taken/notes.txt", "").build();
    p.fracht("new taken")
        .assert()
        .failure()
        .stderr_has("error: [..]/taken already exists and is not empty");
    p.fracht("new My.App")
        .assert()
        .failure()
        .stderr_has("error: invalid package name `My.App`: it must start with a lowercase letter")
        .stderr_has("use `--name`");
    assert!(!p.root().join("My.App").exists());
    p.fracht("new My.App --name my-app --lib")
        .assert()
        .success()
        .stderr_has("Created library `my-app`");
    assert!(!p.root().join("My.App/src/main.cpp").exists());
}

#[test]
fn init_adds_what_is_missing_and_keeps_what_exists() {
    let p = project().file("src/main.cpp", "// mine\n").build();
    p.fracht("init --name tool --cxx-std 20")
        .arg("--license=MIT OR Apache-2.0")
        .assert()
        .success()
        .stderr_has("Created application `tool`; added [..]Fracht.toml[..]")
        .stderr_has("note: src/ already has sources, so [..] left out: [..]src/tool.cpp")
        .stderr_has("  src/main.cpp makes the package an application");
    assert_eq!(p.read("src/main.cpp"), "// mine\n");
    assert!(p.read("Fracht.toml").contains("cxx-std = \"20\"\nlicense = \"MIT OR Apache-2.0\"\n"));
    p.fracht("new other")
        .arg("--license=MIT\"")
        .assert()
        .failure()
        .stderr_has("[..]invalid license `MIT\"`: expected an SPDX expression such as `MIT`[..]");
    assert!(!p.root().join("tests/tool_test.cpp").exists());

    p.fracht("init --name tool")
        .assert()
        .success()
        .stderr_has("note: `tool` already has every file of the template that fits it");
}

#[test]
fn init_leaves_a_link_that_leads_nowhere_alone() {
    let p = project().file("elsewhere/README", "").build();
    for name in [".clang-format", "Fracht.toml"] {
        std::os::unix::fs::symlink(format!("elsewhere/{name}"), p.root().join(name)).unwrap();
    }
    p.fracht("init --name tool")
        .assert()
        .failure()
        .stderr_has("error: cannot read [..]Fracht.toml: [..]");
    std::fs::remove_file(p.root().join("Fracht.toml")).unwrap();

    p.fracht("init --name tool").assert().success();

    assert!(!p.root().join("elsewhere/.clang-format").exists(), "written through the link");
    assert!(p.root().join("Fracht.toml").is_file());
}

#[test]
fn standard_of_a_new_package_follows_an_old_compiler() {
    let p = project().build();
    let gcc = p.install(fakecc::gcc("4.4.7"));
    p.fracht("new legacy").toolchain(&gcc).assert().success().stderr_has(
        "note: [..]g++ supports C++98 at most, so the package is set to that instead of C++17",
    );
    assert!(p.read("legacy/Fracht.toml").contains("cxx-std = \"98\""));

    p.fracht("-C legacy test")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling googletest googletest/src/gtest-all.cc")
        .stdout_has("fake program legacy-tests");
    assert!(p.read("legacy/Fracht.lock").contains("version = \"1.8.1\""));

    p.fracht("new modern --cxx-std 14").toolchain(&gcc).assert().success().stderr_lacks("note:");
    assert!(p.read("modern/Fracht.toml").contains("cxx-std = \"14\""));
}

#[test]
fn own_template_replaces_the_built_in_one() {
    let p = project().build();
    p.fracht("new --eject-template")
        .arg(p.home().join(".fracht/templates/default"))
        .assert()
        .success();
    let template = p.home().join(".fracht/templates/default");
    assert!(
        template.join("base/Fracht.toml").is_file() && template.join("bin/src/main.cpp").is_file()
    );

    std::fs::write(
        template.join("base/README.md"),
        "# {{name}}\nNamespace `{{ident}}`, C++{{cxx_std}}.\n",
    )
    .unwrap();
    std::fs::create_dir_all(p.home().join(".fracht/templates/minimal/base")).unwrap();
    std::fs::write(p.home().join(".fracht/templates/minimal/base/Fracht.toml"), "# {{name}}\n")
        .unwrap();

    p.fracht("new my-app --cxx-std 17").assert().success();
    assert_eq!(p.read("my-app/README.md"), "# my-app\nNamespace `my_app`, C++17.\n");
    assert!(p.root().join("my-app/src/main.cpp").is_file());

    p.fracht("new tiny --template minimal")
        .assert()
        .failure()
        .stderr_has("has no `bin/src/main.cpp`, which an application needs");
    p.fracht("new tiny --template minimal --lib").assert().success();
    assert_eq!(p.read("tiny/Fracht.toml"), "# tiny\n");
    assert!(p.root().join("tiny/include").is_dir() && p.root().join("tiny/tests").is_dir());

    p.fracht("new other --template nope")
        .assert()
        .failure()
        .stderr_has("error: there is no template `nope` in [..]templates");
}

#[test]
fn new_and_init_create_a_git_repository_unless_the_package_lies_in_one() {
    if machine::git().is_none() {
        return;
    }
    let p = project().file("existing/src/main.cpp", "// mine\n").build();
    p.fracht("new app").assert().success();
    assert!(p.root().join("app/.git").is_dir());
    p.command("/usr/bin/git").args("-C app status --short").assert().success();

    p.fracht("new app/inner").assert().success();
    assert!(!p.root().join("app/inner/.git").exists());

    p.fracht("init existing").assert().success().stderr_has("[..]added [..], a git repository");
    assert!(p.root().join("existing/.git").is_dir());
    p.fracht("init existing")
        .assert()
        .success()
        .stderr_has("note: `existing` already has every file of the template");
}

#[test]
fn no_git_repository_when_declined_or_without_git() {
    let p = project().build();
    p.fracht("new declined --vcs none").assert().success();
    assert!(!p.root().join("declined/.git").exists());

    let nothing = p.root().join("nothing-on-the-path");
    std::fs::create_dir_all(&nothing).unwrap();
    p.fracht("new without-git")
        .env("PATH", &nothing)
        .assert()
        .success()
        .stderr_has("Created application `without-git`")
        .stderr_lacks("warning:");
    assert!(!p.root().join("without-git/.git").exists());

    p.fracht("new other --vcs svn")
        .assert()
        .failure()
        .stderr_has("[..]possible values: git, none[..]");
}
