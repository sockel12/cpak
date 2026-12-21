use std::fs;

use fracht_testkit::{Project, fakecc, machine, package, registry};

fn vendored_app() -> Project {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dependencies]\na = \"=1.2.0\"\nb = \"1\"\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    registry().package("a", "1.2.0").package("a", "1.3.0").package("b", "1.1.0").publish(&p);
    p.fracht("vendor")
        .assert()
        .success()
        .stderr_has("Vendored a 1.2.0")
        .stderr_has("Vendored b 1.1.0");
    p
}

#[test]
fn vendor_dir_that_lacks_a_locked_version_is_reported() {
    let p = vendored_app();
    p.write("Fracht.toml", &p.read("Fracht.toml").replace("=1.2.0", "1"));
    p.fracht("update a").assert().success().stderr_has("Updating a 1.2.0 -> 1.3.0");
    p.fracht("tree")
        .assert()
        .success()
        .stdout_has("├── a 1.3.0 (default)")
        .stdout_has("└── b 1.1.0 (vendor)")
        .stderr_has("warning: vendor/ is out of date, so these packages were taken from their sources:")
        .stderr_has("  a 1.3.0: vendor/ has no copy of it")
        .stderr_has("  run `fracht vendor` to bring vendor/ up to date, and commit it together with Fracht.lock")
        .stderr_lacks("b 1.1.0:");

    let settings = fs::read_to_string(p.home().join(".fracht/config.toml")).unwrap();
    p.wipe_home();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build --offline")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: [..]a[..]")
        .stderr_has("  vendor/ cannot stand in for these packages, which Fracht.lock records:")
        .stderr_has("  a 1.3.0: vendor/ has no copy of it")
        .stderr_has("  run `fracht vendor` where the network is available, and commit vendor/ together with Fracht.lock");

    p.write_home("config.toml", &settings);
    p.fracht("vendor").assert().success().stderr_has("Vendored a 1.3.0").stderr_lacks("warning");
    p.wipe_home();
    p.fracht("build --offline").toolchain(&gcc).assert().success().stderr_lacks("warning");
}

#[test]
fn vendor_again_says_it_is_up_to_date_and_removes_copies_the_lockfile_no_longer_names() {
    let p = vendored_app();
    p.fracht("vendor")
        .assert()
        .success()
        .stderr_has(
            "note: every dependency from a registry, a URL or git is already vendored in vendor/",
        )
        .stderr_lacks("Vendored")
        .stderr_lacks("nothing to vendor");

    p.write("vendor/mine/notes.txt", "");
    p.write("Fracht.toml", &p.read("Fracht.toml").replace("=1.2.0", "1"));
    p.fracht("update a").assert().success();
    p.fracht("vendor")
        .assert()
        .success()
        .stderr_has("Vendored a 1.3.0")
        .stderr_has("Removed vendor/a-1.2.0, which Fracht.lock no longer names")
        .stderr_has("warning: vendor/mine is not named by Fracht.lock, but `fracht vendor` did not copy it there, so it stays; remove it if nothing needs it");
    assert!(!p.root().join("vendor/a-1.2.0").exists());
    assert!(p.root().join("vendor/mine/notes.txt").exists());
    assert!(p.root().join("vendor/b-1.1.0").exists());
}

#[test]
fn vendored_copy_is_checked_against_what_was_vendored() {
    let p = vendored_app();
    p.write("vendor/a-1.2.0/src/a.cpp", "int a_version() { return 2; }\n");
    p.fracht("tree").assert().success().stdout_has("├── a 1.2.0 (default)").stderr_has(
        "  a 1.2.0: the files in vendor/a-1.2.0 differ from the ones `fracht vendor` copied there",
    );

    p.fracht("vendor").assert().success().stderr_has("Vendored a 1.2.0");
    assert!(!p.read("vendor/a-1.2.0/src/a.cpp").contains("return 2"));
    p.fracht("tree").assert().success().stdout_has("├── a 1.2.0 (vendor)").stderr_lacks("warning");

    let lock = p.read("Fracht.lock");
    let other = "0".repeat(64);
    let start = lock.find("checksum = \"").unwrap() + "checksum = \"".len();
    p.write("Fracht.lock", &format!("{}{other}{}", &lock[..start], &lock[start + 64..]));
    p.fracht("tree --offline")
        .assert()
        .failure()
        .stderr_has("  a 1.2.0: vendor/a-1.2.0 was copied from another archive or commit than the one Fracht.lock records");

    p.write("Fracht.lock", &lock);
    fs::remove_file(p.root().join("vendor/b-1.1.0/.fracht-vendored")).unwrap();
    p.fracht("tree").assert().success().stdout_has("└── b 1.1.0 (default)").stderr_has(
        "  b 1.1.0: vendor/b-1.1.0 has no .fracht-vendored file, which says what it was copied from",
    );
}

#[test]
fn vendored_git_copy_is_used_only_for_the_reference_it_was_vendored_for() {
    if machine::git().is_none() {
        return;
    }
    let p = package("app").build();
    let git = |args: &str| {
        p.command("/usr/bin/git")
            .args("-c user.name=t -c user.email=t@example.invalid -C ../gitlib")
            .args(args)
    };
    p.write(
        "../gitlib/Fracht.toml",
        "[package]\nname = \"gitlib\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n",
    );
    p.write("../gitlib/include/gitlib/gitlib.hpp", "#pragma once\n");
    p.write("../gitlib/src/gitlib.cpp", "int first;\n");
    for command in ["init --quiet", "add .", "commit --quiet -m first", "tag v1"] {
        git(command).assert().success();
    }
    p.write("../gitlib/src/gitlib.cpp", "int second;\n");
    for command in ["commit --quiet -am second", "tag v2"] {
        git(command).assert().success();
    }
    let repository = p.root().with_file_name("gitlib");
    let manifest = p.read("Fracht.toml");
    let depend_on = |tag: &str| {
        let line = format!("gitlib = {{ git = \"{}\", tag = \"{tag}\" }}", repository.display());
        p.write("Fracht.toml", &format!("{manifest}[dependencies]\n{line}\n"));
    };

    depend_on("v1");
    p.fracht("vendor").assert().success().stderr_has("Vendored gitlib 1.0.0");
    p.fracht("tree").assert().success().stdout_has("gitlib 1.0.0 (vendor)").stderr_lacks("warning");

    depend_on("v2");
    p.fracht("tree").assert().success().stdout_has("gitlib 1.0.0 ([..]#[..])").stderr_has(
        "  gitlib 1.0.0: vendor/gitlib-1.0.0 was copied from another archive or commit[..]",
    );

    depend_on("v1");
    p.fracht("tree").assert().success().stdout_has("gitlib 1.0.0 ([..]#[..])");
    p.fracht("tree").assert().success().stdout_has("gitlib 1.0.0 (vendor)").stderr_lacks("warning");
}
