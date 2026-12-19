use std::fs;

use fracht_core::archive::{self, Entry};
use fracht_core::checksum::Sha256;
use fracht_testkit::{fakecc, package, registry};

const APP: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                   [dependencies]\nnum = \"1\"\n";

#[test]
fn replaced_archive_is_unpacked_again_and_built() {
    let p = package("app").file("Fracht.toml", APP).build();
    let publish = |value: &str| {
        registry().package("num", "1.0.0").file("include/num/value.hpp", value).publish(&p)
    };
    let reg = publish("1");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();

    fs::remove_dir_all(reg.dir()).unwrap();
    publish("42");
    fs::remove_file(p.root().join("Fracht.lock")).unwrap();
    p.fracht("clean").assert().success();
    gcc.clear_invocations();
    p.fracht("build").toolchain(&gcc).assert().success();

    let compile = gcc.compilation_of("src/num.cpp");
    let include = compile.args.iter().find(|arg| arg.ends_with("/include")).unwrap();
    let include = include.trim_start_matches("-I").trim_start_matches("-iquote");
    let value = fs::read_to_string(format!("{include}/num/value.hpp")).unwrap();
    assert_eq!(value, "42", "built from {include}");
    let checksum =
        fracht_core::checksum::Sha256::of(&fs::read(reg.archive_path("num", "1.0.0")).unwrap());
    assert!(p.read("Fracht.lock").contains(checksum.as_str()));
    assert!(include.contains(&checksum.as_str()[..32]), "{include}");
}

#[test]
fn failed_unpack_leaves_no_partial_directory_and_stale_ones_are_removed() {
    let p = package("app").build();
    let file =
        |path: &str| Entry { path: path.to_owned(), contents: Vec::new(), executable: false };
    let manifest = "[package]\nname = \"u\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n";
    let archive_of = |entries: &[Entry]| {
        let mut entries = entries.to_vec();
        entries.push(Entry {
            path: "Fracht.toml".to_owned(),
            contents: manifest.as_bytes().to_vec(),
            executable: false,
        });
        archive::pack(&entries).unwrap()
    };
    let depend_on = |archive: &[u8]| {
        let path = p.root().with_file_name("u-1.0.0.fracht");
        fs::write(&path, archive).unwrap();
        let sha256 = Sha256::of(archive);
        let dependency =
            format!("u = {{ url = \"file://{}\", sha256 = \"{sha256}\" }}", path.display());
        p.write("Fracht.toml", &format!("{}[dependencies]\n{dependency}\n", p.read("Fracht.toml")));
        sha256
    };
    let unpacked = p.home().join(".fracht/src/url");
    let partials = || -> Vec<String> {
        fs::read_dir(&unpacked)
            .map(|entries| {
                entries
                    .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                    .filter(|name| name.contains(".partial-"))
                    .collect()
            })
            .unwrap_or_default()
    };

    let manifest_before = p.read("Fracht.toml");
    depend_on(&archive_of(&[file("include/u"), file("include/u/u.hpp")]));
    p.fracht("fetch")
        .assert()
        .failure()
        .stderr_has("error: the dependency `u`: cannot [..].partial-[..]/include/u: [..]");
    assert_eq!(partials(), Vec::<String>::new());

    p.write("Fracht.toml", &manifest_before);
    let sha256 = depend_on(&archive_of(&[file("include/u/u.hpp")]));
    let stale = unpacked.join(format!("{sha256}.partial-999999999"));
    fs::create_dir_all(stale.join("include")).unwrap();
    p.fracht("fetch").assert().success();
    assert_eq!(partials(), Vec::<String>::new());
    assert!(unpacked.join(sha256.as_str()).join("include/u/u.hpp").is_file());
}
