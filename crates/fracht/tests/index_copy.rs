//! When the index copy kept from an earlier lookup answers instead of the
//! registry: only while the lockfile still answers the manifests.

use fracht_testkit::{FileHost, HostRules, Project, ProjectBuilder, fakecc, package, registry};

fn app(dependencies: &str) -> ProjectBuilder {
    let manifest = format!(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n[dependencies]\n{dependencies}"
    );
    package("app").file("Fracht.toml", &manifest)
}

fn require(p: &Project, from: &str, to: &str) {
    p.write("Fracht.toml", &p.read("Fracht.toml").replace(from, to));
}

#[test]
fn a_raised_requirement_reads_the_registry_again() {
    let p = app("kit = \"1\"\n").build();
    registry().package("kit", "1.0.0").publish(&p);
    p.fracht("tree").assert().success().stdout_has("└── kit 1.0.0 (default)");

    registry().package("kit", "1.1.0").publish(&p);
    p.fracht("tree").assert().success().stdout_has("└── kit 1.0.0 (default)");
    require(&p, "kit = \"1\"", "kit = \"1.1\"");
    p.fracht("tree").assert().success().stdout_has("└── kit 1.1.0 (default)");
    assert!(p.read("Fracht.lock").contains("name = \"kit\"\nversion = \"1.1.0\""));

    registry().package("kit", "1.2.0").publish(&p);
    require(&p, "kit = \"1.1\"", "kit = \"=1.2.0\"");
    p.fracht("tree").assert().success().stdout_has("└── kit 1.2.0 (default)");
}

#[test]
fn a_kept_copy_that_offers_a_match_is_not_taken_for_the_newest() {
    let p = app("kit = \"=1.0.0\"\n").build();
    registry().package("kit", "1.0.0").package("kit", "1.1.0").publish(&p);
    p.fracht("tree").assert().success().stdout_has("└── kit 1.0.0 (default)");

    registry().package("kit", "1.1.5").publish(&p);
    require(&p, "kit = \"=1.0.0\"", "kit = \"1.1\"");
    p.fracht("tree").assert().success().stdout_has("└── kit 1.1.5 (default)");
}

#[test]
fn a_new_version_of_a_dependency_brings_a_newer_one_of_its_own_dependency() {
    let p = app("kit = \"1\"\n").build();
    registry().package("zed", "1.0.0").package("kit", "1.0.0").dep("zed", "^1").publish(&p);
    p.fracht("tree").assert().success().stdout_has("    └── zed 1.0.0 (default)");

    registry().package("zed", "1.2.0").package("kit", "1.1.0").dep("zed", "^1.2").publish(&p);
    require(&p, "kit = \"1\"", "kit = \"1.1\"");
    p.fracht("tree")
        .assert()
        .success()
        .stdout_has("└── kit 1.1.0 (default)")
        .stdout_has("    └── zed 1.2.0 (default)");
}

#[test]
fn a_new_dependency_may_need_a_newer_version_of_a_locked_one() {
    let p = app("zed = \"1\"\n").build();
    registry().package("zed", "1.0.0").publish(&p);
    p.fracht("tree").assert().success().stdout_has("└── zed 1.0.0 (default)");

    registry().package("zed", "1.2.0").package("kit", "1.0.0").dep("zed", "^1.2").publish(&p);
    require(&p, "zed = \"1\"", "zed = \"1\"\nkit = \"1\"");
    p.fracht("tree")
        .assert()
        .success()
        .stdout_has("├── kit 1.0.0 (default)")
        .stdout_has("└── zed 1.2.0 (default)");
}

#[test]
fn a_lockfile_that_still_answers_asks_the_registry_nothing() {
    let p = app("kit = \"1\"\n").build();
    let reg =
        registry().package("zed", "1.0.0").package("kit", "1.0.0").dep("zed", "^1").publish(&p);
    let host = FileHost::start(reg.dir(), HostRules::default());
    let settings = format!("[registries.default]\nindex = \"{}/\"\n", host.url());
    p.write_home("config.toml", &settings);
    p.fracht("fetch").assert().success();

    registry().package("kit", "1.1.0").dep("zed", "^1").publish(&p);
    p.write_home("config.toml", &settings);
    let before = host.requests().len();
    p.fracht("fetch").assert().success();
    p.fracht("tree").assert().success().stdout_has("└── kit 1.0.0 (default)");
    assert_eq!(host.requests().len(), before, "{:?}", host.requests());

    require(&p, "kit = \"1\"", "kit = \"1.1\"");
    p.fracht("tree").assert().success().stdout_has("└── kit 1.1.0 (default)");
    let asked: Vec<String> =
        host.requests().into_iter().skip(before).map(|request| request.path).collect();
    assert!(asked.iter().any(|path| path.ends_with("/3/k/kit")), "{asked:?}");
}

#[test]
fn a_failure_that_no_index_copy_causes_asks_the_registry_nothing() {
    let p = app("kit = \"1\"\nzed = \"1\"\n").build();
    let reg = registry().package("zed", "1.0.0").package("kit", "1.0.0").publish(&p);
    let host = FileHost::start(reg.dir(), HostRules::default());
    p.write_home("config.toml", &format!("[registries.default]\nindex = \"{}/\"\n", host.url()));
    p.fracht("fetch").assert().success();

    p.write(
        "../my-kit/Fracht.toml",
        "[package]\nname = \"kit\"\nversion = \"2.0.0\"\ncxx-std = \"11\"\n",
    );
    p.write("../my-kit/include/kit/kit.hpp", "#pragma once\n");
    p.write("../my-kit/src/kit.cpp", "int fixed;\n");
    let patched = format!("{}\n[patch]\nkit = {{ path = \"../my-kit\" }}\n", p.read("Fracht.toml"));
    p.write("Fracht.toml", &patched);
    let before = host.requests().len();
    p.fracht("tree").assert().failure().stderr_has("error: the patch for `kit` is 2.0.0, but");
    assert_eq!(host.requests().len(), before, "{:?}", host.requests());
}

#[test]
fn offline_a_raised_requirement_names_the_kept_copy() {
    let p = app("kit = \"1\"\n").build();
    registry().package("kit", "1.0.0").publish(&p);
    p.fracht("fetch").assert().success();

    registry().package("kit", "1.1.0").publish(&p);
    require(&p, "kit = \"1\"", "kit = \"1.1\"");
    p.fracht("tree --offline")
        .assert()
        .failure()
        .stderr_has("kit has no matching version (available: 1.0.0)")
        .stderr_has(
            "  `--offline` forbids asking the registry, so only the versions of the index copies \
             kept from earlier lookups were considered",
        )
        .stderr_has("  run without `--offline` to see the versions published since");
    p.fracht("tree").assert().success().stdout_has("└── kit 1.1.0 (default)");
}

#[test]
fn locked_with_a_raised_requirement_says_the_lockfile_is_out_of_date() {
    let p = app("kit = \"1\"\n").build();
    registry().package("kit", "1.0.0").publish(&p);
    p.fracht("fetch").assert().success();

    registry().package("kit", "1.1.0").publish(&p);
    require(&p, "kit = \"1\"", "kit = \"1.1\"");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build --locked")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: Fracht.lock is out of date and `--locked` forbids changing it")
        .stderr_lacks("no matching version");
}
