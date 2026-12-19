//! Where dependencies come from, and how `Fracht.lock` follows them.

use fracht_testkit::{Project, ProjectBuilder, RegistryBuilder, package, registry};

fn app(dependencies: &str) -> ProjectBuilder {
    let manifest = format!(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n[dependencies]\n{dependencies}"
    );
    package("app").file("Fracht.toml", &manifest)
}

/// A public `default` registry with a foreign `secretlib` and two packages
/// that use it, next to a `company` registry with the real one.
fn public_and_company(p: &Project) {
    registry()
        .package("secretlib", "1.9.0")
        .package("aaa-pub", "1.0.0")
        .dep("secretlib", "1")
        .package("zzz-pub", "1.0.0")
        .dep("secretlib", "1")
        .package("named-pub", "1.0.0")
        .dep_from("secretlib", "1", "company")
        .publish(p);
    company().publish_as(p, "company");
}

fn company() -> RegistryBuilder {
    registry()
        .package("secretlib", "1.0.0")
        .package("internal", "1.0.0")
        .dep("secretlib", "1")
        .package("internal", "1.1.0")
        .dep_from("secretlib", "1", "company")
}

#[test]
fn one_name_from_two_registries_is_refused_whatever_the_order() {
    for public in ["aaa-pub", "zzz-pub"] {
        let p = app(&format!(
            "internal = {{ version = \"=1.0.0\", registry = \"company\" }}\n{public} = \"1\"\n"
        ))
        .build();
        public_and_company(&p);
        p.fracht("tree")
            .assert()
            .failure()
            .stderr_has(&format!(
                "error: `secretlib` is wanted from two registries: from `company` by internal 1.0.0, and from `default` by {public} 1.0.0"
            ))
            .stderr_has("  to choose, give `secretlib` a registry in Fracht.toml: secretlib = { version = \"...\", registry = \"company\" }");
        assert!(!p.root().join("Fracht.lock").exists());
    }
}

#[test]
fn registry_named_in_an_index_line_is_never_replaced() {
    let p =
        app("internal = { version = \"1.1\", registry = \"company\" }\naaa-pub = \"1\"\n").build();
    public_and_company(&p);
    p.fracht("tree")
        .assert()
        .failure()
        .stderr_has("error: `secretlib` is wanted from two registries: from `company` by internal 1.1.0, and from `default` by aaa-pub 1.0.0");

    let p = app("named-pub = \"1\"\nzzz-pub = \"1\"\n").build();
    public_and_company(&p);
    p.fracht("tree").assert().failure().stderr_has(
        "error: `secretlib` is wanted from two registries: from `company` by named-pub 1.0.0, and from `default` by zzz-pub 1.0.0",
    );

    let p = app("named-pub = \"1\"\n").build();
    public_and_company(&p);
    p.fracht("tree").assert().success().stdout_has("└── secretlib 1.0.0 (company)");
}

#[test]
fn root_manifest_settles_which_registry_a_name_comes_from() {
    let p = app("internal = { version = \"=1.0.0\", registry = \"company\" }\naaa-pub = \"1\"\n\
         secretlib = { version = \"1\", registry = \"company\" }\n")
    .build();
    public_and_company(&p);
    let tree = p.fracht("tree").assert().success();
    assert!(
        tree.stdout().contains("── aaa-pub 1.0.0 (default)\n│   └── secretlib 1.0.0 (company)")
    );
    assert!(
        tree.stdout().contains("── internal 1.0.0 (company)\n│   └── secretlib 1.0.0 (company)")
    );
    assert!(
        p.read("Fracht.lock")
            .contains("name = \"secretlib\"\nversion = \"1.0.0\"\nsource = \"company\"")
    );

    // An index line that names its registry is not overridden, not even by the root.
    let p =
        app("named-pub = \"1\"\nsecretlib = { version = \"1\", registry = \"default\" }\n").build();
    public_and_company(&p);
    p.fracht("tree")
        .assert()
        .failure()
        .stderr_has("error: `secretlib` is wanted from two registries: from `default` by app, and from `company` by named-pub 1.0.0")
        .stderr_has("  both name their registry, so neither gives way; [..]");
}

#[test]
fn one_name_from_one_registry_reached_twice_is_fine() {
    let p = app("aaa-pub = \"1\"\nzzz-pub = \"1\"\n").build();
    public_and_company(&p);
    let tree = p.fracht("tree").assert().success();
    assert!(
        tree.stdout().contains("── aaa-pub 1.0.0 (default)\n│   └── secretlib 1.9.0 (default)")
    );
    assert!(
        tree.stdout().contains("└── zzz-pub 1.0.0 (default)\n    └── secretlib 1.9.0 (default)")
    );

    let p = app("internal = { version = \"=1.0.0\", registry = \"company\" }\n").build();
    public_and_company(&p);
    p.fracht("tree").assert().success().stdout_has("└── secretlib 1.0.0 (company)");
}
