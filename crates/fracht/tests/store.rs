use std::fs;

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
