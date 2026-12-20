use std::fs;
use std::path::{Path, PathBuf};

use fracht_core::archive::{self, Entry};
use fracht_core::checksum::Sha256;
use fracht_testkit::{Project, fakecc, package, registry};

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

fn git_repository(p: &Project) -> Option<PathBuf> {
    if !Path::new("/usr/bin/git").is_file() {
        eprintln!("SKIPPED: no git in /usr/bin");
        return None;
    }
    let git = |args: &str| {
        p.command("/usr/bin/git")
            .args("-c user.name=t -c user.email=t@example.invalid -C ../gitlib")
            .args(args)
    };
    let manifest = "[package]\nname = \"gitlib\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n";
    p.write("../gitlib/Fracht.toml", manifest);
    p.write("../gitlib/include/gitlib/gitlib.hpp", "#pragma once\n");
    p.write("../gitlib/src/gitlib.cpp", "#include \"gitlib/gitlib.hpp\"\n");
    for command in ["init --quiet", "add .", "commit --quiet -m first", "tag v1.0.0"] {
        git(command).assert().success();
    }
    Some(p.root().with_file_name("gitlib"))
}

#[test]
fn parallel_first_fetches_of_a_git_dependency_share_one_clone() {
    let origin = package("origin").build();
    let Some(repository) = git_repository(&origin) else { return };
    let dependency = format!(
        "[dependencies]\ngitlib = {{ git = \"{}\", tag = \"v1.0.0\" }}\n",
        repository.display()
    );
    let shared_home = origin.home().join(".fracht");
    let projects: Vec<Project> = (0..4)
        .map(|_| {
            let p = package("app").build();
            p.write("Fracht.toml", &format!("{}{dependency}", p.read("Fracht.toml")));
            p
        })
        .collect();
    for _ in 0..3 {
        let _ = fs::remove_dir_all(&shared_home);
        std::thread::scope(|scope| {
            for p in &projects {
                let home = &shared_home;
                scope.spawn(move || {
                    p.fracht("fetch").env("FRACHT_HOME", home).assert().success();
                });
            }
        });
        let clones: Vec<String> = fs::read_dir(shared_home.join("git"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with('.') && !name.ends_with(".lock"))
            .collect();
        assert_eq!(clones.len(), 1, "{clones:?}");
    }
}

#[test]
fn half_made_clone_is_replaced() {
    let p = package("app").build();
    let Some(repository) = git_repository(&p) else { return };
    let url = repository.display().to_string();
    let dependency = format!("[dependencies]\ngitlib = {{ git = \"{url}\", tag = \"v1.0.0\" }}\n");
    p.write("Fracht.toml", &format!("{}{dependency}", p.read("Fracht.toml")));
    let clone = p.home().join(".fracht/git").join(fracht_ops::store::key(&url));
    fs::create_dir_all(&clone).unwrap();
    fs::create_dir_all(clone.with_extension("partial-999999999")).unwrap();
    p.fracht("fetch").assert().success();
    assert!(clone.join("HEAD").is_file());
    assert!(!clone.with_extension("partial-999999999").exists());
}
