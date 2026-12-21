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
