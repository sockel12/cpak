//! `fracht add` and `fracht remove` edit `Fracht.toml` and keep what they were not asked to change.

use fracht_testkit::{ProjectBuilder, package};

const HEAD: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n";

fn library(name: &str, tables: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\ncxx-std = \"14\"\n{tables}")
}

fn app(tables: &str) -> ProjectBuilder {
    package("app")
        .file("Fracht.toml", &format!("{HEAD}{tables}"))
        .file("../ssl/Fracht.toml", &library("ssl", ""))
        .file("../zip/Fracht.toml", &library("zip", "\n[features]\nfast = []\n"))
}

#[test]
fn remove_takes_the_dependency_out_of_the_features_too() {
    let tables = "\n[features]\ntls = [\"dep:ssl\", \"zip/fast\"]\nssl = [\"dep:ssl\"]\nkeep = [\"tls\"]\n\n\
                  [dependencies]\nssl = { path = \"../ssl\", optional = true }\nzip = { path = \"../zip\" }\n";
    let p = app(tables).build();
    p.fracht("remove ssl")
        .assert()
        .success()
        .stderr_has("Removed ssl from the dependencies")
        .stderr_has("note: removed the entries for `ssl` from the features `ssl` and `tls` under [features]");
    let manifest = p.read("Fracht.toml");
    assert!(manifest.contains("tls = [\"zip/fast\"]"), "{manifest}");
    assert!(manifest.contains("ssl = []"), "{manifest}");
    assert!(manifest.contains("keep = [\"tls\"]"), "{manifest}");

    p.fracht("remove zip")
        .assert()
        .success()
        .stderr_has("note: removed the entries for `zip` from the feature `tls` under [features]");
    let manifest = p.read("Fracht.toml");
    assert!(manifest.contains("tls = []"), "{manifest}");
    assert!(!manifest.contains("zip"), "{manifest}");
}

#[test]
fn add_changes_only_what_it_names_of_a_dependency_that_is_there() {
    let tables = "\n[features]\nzipped = [\"dep:zip\"]\n\n[dependencies]\n# fast\nzip = { path = \"../zip\", optional = true, features = [\"fast\"] } # ours\n";
    let p = app(tables).build();
    p.fracht("add zip --path ../zip")
        .assert()
        .success()
        .stderr_has("Updated zip in [dependencies]")
        .stderr_lacks("Added");
    assert_eq!(
        p.read("Fracht.toml"),
        format!("{HEAD}{tables}"),
        "naming the same path changes nothing"
    );

    let sub = "\n[features]\nzipped = [\"dep:zip\"]\n\n[dependencies.zip]\n# fast\npath = \"../zip\"\noptional = true\n";
    let p = app(sub).build();
    p.fracht("add zip --path ../zip --features fast")
        .assert()
        .success()
        .stderr_has("Updated zip in [dependencies]");
    assert_eq!(
        p.read("Fracht.toml"),
        format!("{HEAD}{sub}features = [\"fast\"]\n"),
        "the sub-table stays a sub-table"
    );
}

#[test]
fn add_optional_refuses_to_change_a_feature_of_the_same_name() {
    let tables = "\n[features]\nssl = [\"zip\"]\nzip = []\n";
    let p = app(tables).build();
    p.fracht("add ssl --path ../ssl --optional")
        .assert()
        .failure()
        .stderr_has("error: the feature `ssl` already exists under [features]")
        .stderr_has("  adding `dep:ssl` would change what it does; to switch the dependency on, add `dep:ssl` by hand to a feature of your choice");
    assert_eq!(p.read("Fracht.toml"), format!("{HEAD}{tables}"));
}

#[test]
fn editing_keeps_the_line_endings_of_the_file() {
    let tables = "\n[dependencies]\nzip = { path = \"../zip\" }\n";
    let crlf = format!("{HEAD}{tables}").replace('\n', "\r\n");
    let p = app("").file("Fracht.toml", &crlf).build();
    p.fracht("add ssl --path ../ssl").assert().success();
    let manifest = p.read("Fracht.toml");
    assert!(manifest.ends_with("ssl = { path = \"../ssl\" }\r\n"), "{manifest:?}");
    assert_eq!(manifest.matches('\n').count(), manifest.matches("\r\n").count(), "{manifest:?}");
    p.fracht("remove ssl").assert().success();
    assert_eq!(p.read("Fracht.toml"), crlf);

    let p = app(tables).build();
    p.fracht("add ssl --path ../ssl").assert().success();
    assert!(!p.read("Fracht.toml").contains('\r'));
}

#[test]
fn an_inline_dependencies_table_can_be_edited() {
    let tables = "\n[features]\nzipped = [\"dep:zip\"]\n\n";
    let manifest = format!(
        "dependencies = {{ zip = {{ path = \"../zip\", optional = true }} }}\n{HEAD}{tables}"
    );
    let p = app("").file("Fracht.toml", &manifest).build();
    p.fracht("add ssl --path ../ssl").assert().success().stderr_has("Added ssl to [dependencies]");
    assert!(p.read("Fracht.toml").starts_with(
        "dependencies = { zip = { path = \"../zip\", optional = true }, ssl = { path = \"../ssl\" } }\n"
    ), "{}", p.read("Fracht.toml"));
    p.fracht("remove zip")
        .assert()
        .success()
        .stderr_has("note: removed the entries for `zip` from the feature `zipped`");
    assert!(p.read("Fracht.toml").contains("dependencies = { ssl = { path = \"../ssl\" } }"));
}
