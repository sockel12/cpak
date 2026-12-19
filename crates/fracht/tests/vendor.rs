use std::fs;

use fracht_testkit::{Project, fakecc, package, registry};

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
        "  b 1.1.0: vendor/b-1.1.0 has no .fracht-vendored file, which fracht 0.1 did not write",
    );
}
