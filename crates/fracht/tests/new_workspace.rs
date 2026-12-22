//! `fracht new --workspace`, `fracht init --workspace`, and what `new` and
//! `init` do to the top manifest of the workspace a package is made in.

use fracht_testkit::{fakecc, machine, project};

const TOP: &str = "[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\n\
                   license = \"MIT\"\ncxx-std = \"17\"\n";

fn sorted_files(p: &fracht_testkit::Project, dir: &str) -> Vec<String> {
    let entries = std::fs::read_dir(p.root().join(dir)).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name != ".git")
        .collect();
    names.sort();
    names
}

#[test]
fn new_workspace_creates_a_top_and_the_files_of_a_repository_and_nothing_of_a_package() {
    let p = project().build();
    p.fracht("new --workspace shop --cxx-std 17")
        .assert()
        .success()
        .stderr_has("Created workspace in [..]/shop")
        .stderr_has("note: `members` is empty; `fracht new <name>` inside [..]/shop creates a package and adds it to `members`");
    assert_eq!(
        sorted_files(&p, "shop"),
        [".clang-format", ".clang-tidy", ".gitignore", "Fracht.toml"]
    );
    assert_eq!(p.read("shop/Fracht.toml"), TOP);
    assert!(p.read("shop/.gitignore").contains("/build"));
    if machine::git().is_some() {
        assert!(p.root().join("shop/.git").is_dir());
    }
}

#[test]
fn new_workspace_takes_the_standard_and_the_license_and_can_leave_out_git() {
    let p = project().build();
    p.fracht("new --workspace shop --cxx-std 20 --license Apache-2.0 --vcs none")
        .assert()
        .success();
    let top = p.read("shop/Fracht.toml");
    assert!(top.contains("cxx-std = \"20\"\n"), "{top}");
    assert!(top.contains("license = \"Apache-2.0\"\n"), "{top}");
    assert!(!p.root().join("shop/.git").exists());

    p.fracht("new --workspace bad --license 'not a license'").assert().failure();
    assert!(!p.root().join("bad").exists());
}

#[test]
fn a_workspace_cannot_be_combined_with_what_makes_a_package() {
    let p = project().build();
    for option in ["--lib", "--name x", "--template t"] {
        p.fracht(&format!("new --workspace shop {option}"))
            .assert()
            .failure()
            .stderr_has("error: the argument '--workspace' cannot be used with");
        p.fracht(&format!("init --workspace {option}")).assert().failure();
    }
    p.fracht("new --workspace --eject-template out").assert().failure();
    assert!(!p.root().join("shop").exists());
}

#[test]
fn a_workspace_inside_a_workspace_is_refused_naming_the_outer_one() {
    let p = project().build();
    p.fracht("new --workspace shop --vcs none").assert().success();
    p.fracht("-C shop new --workspace inner")
        .assert()
        .failure()
        .stderr_has("error: [..]/shop/inner is below the workspace in [..]/shop, and a workspace cannot hold another")
        .stderr_has("add \"inner\" to `exclude` under [workspace] in [..]/shop/Fracht.toml first");
    assert!(!p.root().join("shop/inner").exists());
    p.fracht("-C shop init --workspace inner").assert().failure();

    p.write(
        "shop/Fracht.toml",
        &TOP.replace("members = []", "members = []\nexclude = [\"inner\"]"),
    );
    p.fracht("-C shop new --workspace inner --vcs none").assert().success();
    assert!(p.root().join("shop/inner/Fracht.toml").is_file());
}

#[test]
fn new_workspace_refuses_an_occupied_directory() {
    let p = project().file("taken/notes.txt", "").build();
    p.fracht("new --workspace taken")
        .assert()
        .failure()
        .stderr_has("error: [..]/taken already exists and is not empty");
}

#[test]
fn packages_made_in_a_new_workspace_become_members_that_build_and_test_at_the_top() {
    let p = project().build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("new --workspace shop --vcs none").assert().success();
    p.fracht("-C shop new app --vcs none").toolchain(&gcc).assert().success().stderr_has(
        "note: `app` is a member of the workspace in [..]/shop; it shares its Fracht.lock and build/\n  added \"app\" to `members` of [workspace] in [..]/shop/Fracht.toml",
    );
    p.fracht("-C shop new libs/core --lib --vcs none").toolchain(&gcc).assert().success();

    let top = p.read("shop/Fracht.toml");
    assert!(top.starts_with("[workspace]\nmembers = [\"app\", \"libs/core\"]\n"), "{top}");
    for member in ["shop/app/Fracht.toml", "shop/libs/core/Fracht.toml"] {
        let manifest = p.read(member);
        for line in [
            "version = { workspace = true }\n",
            "cxx-std = { workspace = true }\n",
            "license = { workspace = true }\n",
        ] {
            assert!(manifest.contains(line), "{member}: {manifest}");
        }
        for file in [".clang-format", ".clang-tidy", ".gitignore"] {
            let path = member.replace("Fracht.toml", file);
            assert!(!p.root().join(&path).exists(), "{path} is a copy of the top's");
        }
    }

    p.fracht("-C shop build").toolchain(&gcc).assert().success();
    p.fracht("-C shop test")
        .toolchain(&gcc)
        .assert()
        .success()
        .stdout_has("fake program app-tests")
        .stdout_has("fake program core-tests");
    assert!(p.root().join("shop/Fracht.lock").is_file());
    assert!(!p.root().join("shop/app/build").exists());
}

#[test]
fn a_member_keeps_its_own_copies_where_the_top_has_none_and_outside_a_workspace() {
    let p = project()
        .file("shop/Fracht.toml", "[workspace]\nmembers = []\n")
        .file("shop/.clang-format", "BasedOnStyle: Google\n")
        .build();
    p.fracht("-C shop new app --vcs none").assert().success();
    assert!(!p.root().join("shop/app/.clang-format").exists());
    assert!(p.root().join("shop/app/.clang-tidy").is_file());
    assert!(p.root().join("shop/app/.gitignore").is_file());
    p.fracht("new alone --vcs none").assert().success();
    for file in [".clang-format", ".clang-tidy", ".gitignore"] {
        assert!(p.root().join("alone").join(file).is_file(), "{file}");
    }
}

#[test]
fn a_member_that_members_already_covers_is_not_listed_again() {
    let top = "# the shop\n[workspace]\nmembers = [\"libs/*\"]\n";
    let p = project().file("Fracht.toml", top).build();
    p.fracht("new libs/x --lib --vcs none")
        .assert()
        .success()
        .stderr_has(
            "note: `x` is a member of the workspace in [..]; it shares its Fracht.lock and build/",
        )
        .stderr_lacks("added \"libs/x\"");
    assert_eq!(p.read("Fracht.toml"), top);
}

#[test]
fn an_excluded_package_is_noted_as_a_package_of_its_own_and_the_top_is_not_edited() {
    let top = "[workspace]\nmembers = [\"app\"]\nexclude = [\"tools\"]\n";
    let p = project().file("Fracht.toml", top).build();
    p.fracht("new tools/gen --vcs none").assert().success().stderr_has(
        "note: `gen` is below the workspace in [..] but `exclude` there keeps it a package of its own",
    );
    assert_eq!(p.read("Fracht.toml"), top);
    assert!(p.read("tools/gen/Fracht.toml").contains("version = \"0.1.0\"\n"));
}

#[test]
fn the_entry_goes_where_the_array_is_sorted_and_comments_stay() {
    let p = project()
        .file(
            "Fracht.toml",
            "# the shop\n[workspace]\nmembers = [\n    \"app\", # the program\n    \"libs/core\",\n]\n",
        )
        .build();
    p.fracht("new libs/alpha --lib --vcs none").assert().success();
    assert_eq!(
        p.read("Fracht.toml"),
        "# the shop\n[workspace]\nmembers = [\n    \"app\", # the program\n    \"libs/alpha\",\n    \"libs/core\",\n]\n"
    );
    let p = project().file("Fracht.toml", "[workspace]\nmembers = [\"zed\", \"app\"]\n").build();
    p.fracht("new libs/alpha --lib --vcs none").assert().success();
    assert_eq!(
        p.read("Fracht.toml"),
        "[workspace]\nmembers = [\"zed\", \"app\", \"libs/alpha\"]\n"
    );
}

#[test]
fn a_top_that_cannot_be_edited_keeps_the_note_of_what_to_add() {
    let top = "[workspace]\nmembers = [\"app\"]\n[workspace.package]\nbogus = 1\n";
    let p = project().file("Fracht.toml", top).build();
    p.fracht("new libs/x --lib --vcs none").assert().success();
    assert_eq!(p.read("Fracht.toml"), top);

    let top = "[workspace]\nmembers = \"app\"\n";
    let p = project().file("Fracht.toml", top).build();
    p.fracht("new libs/x --lib --vcs none").assert().success().stderr_has("warning: ");
    assert_eq!(p.read("Fracht.toml"), top);

    let top = "[workspace]\nmembers = [\"app\"\n";
    let p = project().file("Fracht.toml", top).build();
    p.fracht("new libs/x --lib --vcs none").assert().success();
    assert_eq!(p.read("Fracht.toml"), top);
    assert!(p.read("libs/x/Fracht.toml").contains("version = \"0.1.0\""));
}

#[test]
fn init_in_a_directory_below_a_workspace_adds_it_to_members_too() {
    let p = project()
        .file(
            "Fracht.toml",
            "[workspace]\nmembers = []\n[workspace.package]\nversion = \"2.0.0\"\n",
        )
        .file("legacy/src/legacy.cpp", "int legacy() { return 1; }\n")
        .build();
    p.fracht("init legacy --vcs none")
        .assert()
        .success()
        .stderr_has("added \"legacy\" to `members` of [workspace] in [..]/Fracht.toml");
    assert!(p.read("Fracht.toml").contains("members = [\"legacy\"]"));
    assert!(p.read("legacy/Fracht.toml").contains("version = { workspace = true }\n"));

    p.write("inplace/src/inplace.cpp", "int inplace() { return 1; }\n");
    p.fracht("-C inplace init --vcs none")
        .assert()
        .success()
        .stderr_has("added \"inplace\" to `members` of [workspace] in [..]/Fracht.toml")
        .stderr_lacks("/.");
}

#[test]
fn init_workspace_lists_the_packages_below_the_directory() {
    let p = project()
        .file("app/Fracht.toml", "[package]\nname = \"app\"\nversion = \"1.0.0\"\n")
        .file("libs/core/Fracht.toml", "[package]\nname = \"core\"\nversion = \"1.0.0\"\n")
        .file(
            "libs/core/examples/demo/Fracht.toml",
            "[package]\nname = \"demo\"\nversion = \"1.0.0\"\n",
        )
        .file("build/dev/old/Fracht.toml", "[package]\nname = \"old\"\n")
        .file(".hidden/Fracht.toml", "[package]\nname = \"hidden\"\n")
        .file("docs/readme.txt", "")
        .file(".gitignore", "target\n")
        .build();
    p.fracht("init --workspace --cxx-std 17 --vcs none")
        .assert()
        .success()
        .stderr_has("Created workspace in [..]; added Fracht.toml, .clang-format, .clang-tidy, .gitignore entries /build, /.cache")
        .stderr_has("note: `members` lists the packages below it: app, libs/core");
    assert_eq!(
        p.read("Fracht.toml"),
        TOP.replace("members = []", "members = [\"app\", \"libs/core\"]")
    );
    assert_eq!(p.read(".gitignore"), "target\n/build\n/.cache\n");
    assert_eq!(p.read("app/Fracht.toml"), "[package]\nname = \"app\"\nversion = \"1.0.0\"\n");
    p.fracht("metadata").assert().success();
}

#[test]
fn init_workspace_on_a_package_adds_the_table_and_keeps_the_rest() {
    let manifest =
        "# my tool\n[package]\nname = \"tool\"\nversion = \"1.0.0\" # now\n\n[dependencies]\n";
    let p = project()
        .file("Fracht.toml", manifest)
        .file("src/main.cpp", "int main() {}\n")
        .file("plugins/a/Fracht.toml", "[package]\nname = \"a\"\nversion = \"1.0.0\"\n")
        .file("plugins/a/src/a.cpp", "")
        .build();
    p.fracht("init --workspace --vcs none")
        .assert()
        .success()
        .stderr_has("added [workspace] in Fracht.toml");
    assert_eq!(
        p.read("Fracht.toml"),
        format!("{manifest}\n[workspace]\nmembers = [\"plugins/a\"]\n")
    );
    assert!(!p.root().join("src/tool.cpp").exists(), "no package files were added");

    p.fracht("init --workspace --vcs none")
        .assert()
        .success()
        .stderr_has("Fracht.toml already has [workspace]; nothing was changed");
    p.fracht("init --workspace --cxx-std 20 --vcs none").assert().success();
}

#[test]
fn init_workspace_with_a_standard_on_an_existing_manifest_is_refused() {
    let p = project().file("Fracht.toml", "[package]\nname = \"t\"\nversion = \"1.0.0\"\n").build();
    p.fracht("init --workspace --cxx-std 20 --vcs none")
        .assert()
        .failure()
        .stderr_has("`--cxx-std` and `--license` have no [workspace.package] to set");
    assert!(!p.read("Fracht.toml").contains("[workspace]"));
}

#[test]
fn init_workspace_skips_a_package_that_has_a_workspace_of_its_own() {
    let p = project()
        .file("a/Fracht.toml", "[package]\nname = \"a\"\nversion = \"1.0.0\"\n")
        .file("b/Fracht.toml", "[workspace]\nmembers = []\n")
        .build();
    p.fracht("init --workspace --vcs none")
        .assert()
        .success()
        .stderr_has("note: b/Fracht.toml has its own [workspace], which a workspace cannot hold, so `members` leaves it out");
    assert!(p.read("Fracht.toml").contains("members = [\"a\"]"));
}

#[test]
fn init_workspace_in_a_new_directory_and_with_git() {
    let p = project().build();
    p.fracht("init --workspace fresh --cxx-std 17").assert().success();
    assert_eq!(p.read("fresh/Fracht.toml"), TOP);
    if machine::git().is_some() {
        assert!(p.root().join("fresh/.git").is_dir());
    }
    p.fracht("-C fresh init --workspace --vcs none")
        .assert()
        .success()
        .stderr_has("already has [workspace]; nothing was changed");
    let here = project().build();
    here.fracht("init --workspace --cxx-std 17 --vcs none")
        .assert()
        .success()
        .stderr_has("Created workspace in ")
        .stderr_lacks("/.;")
        .stderr_lacks("/. ")
        .stderr_lacks("/.\n");
    here.fracht("init --workspace --vcs none")
        .assert()
        .success()
        .stderr_lacks("/.\n")
        .stderr_lacks("/./");
}
