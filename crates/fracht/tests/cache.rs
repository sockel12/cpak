use std::collections::BTreeMap;
use std::fs;

use fracht_testkit::{fakecc, package, project, registry};

const MANIFEST: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                        [dependencies]\nfmt = \"10\"\n";

#[test]
fn cache_clean_removes_what_can_be_fetched_again_and_nothing_else() {
    let p = package("app").file("Fracht.toml", MANIFEST).build();
    registry().package("fmt", "10.2.1").publish(&p);
    p.write_home("credentials.toml", "[registries.default]\ntoken = \"s3cret\"\n");
    p.write_home("templates/company/base/Fracht.toml", "# {{name}}\n");
    p.write_home("notes/unknown.txt", "not a file of fracht\n");
    p.write_home("built/fmt-10.2.1-0123456789abcdef/lib/libfmt.a", "from an older fracht\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    let local = p.read("../home/.fracht/config.toml");
    p.write_home("config.toml", "[registries.default]\nindex = \"http://127.0.0.1:9/index\"\n");
    p.fracht("build --offline").toolchain(&gcc).assert().success();

    let filled = p.home_files();
    let kinds = |files: &BTreeMap<String, _>| -> Vec<String> {
        let mut kinds: Vec<String> =
            files.keys().filter_map(|file| file.split('/').next()).map(str::to_owned).collect();
        kinds.dedup();
        kinds
    };
    let users = ["config.toml", "credentials.toml", "notes", "templates"];
    assert_eq!(
        kinds(&filled),
        ["built", "config.toml", "credentials.toml", "notes", "registry", "src", "templates"]
    );

    p.fracht("cache clean --dry-run")
        .assert()
        .success()
        .stderr_has("Would remove [..] B from [..]/home/.fracht: registry, src, built");
    assert_eq!(p.home_files(), filled, "a dry run removes nothing");

    p.fracht("cache clean")
        .dir(p.home())
        .assert()
        .success()
        .stderr_has("     Removed [..] B from [..]/home/.fracht: registry, src, built");
    let cleaned = p.home_files();
    assert_eq!(kinds(&cleaned), users);
    assert!(cleaned.iter().all(|(file, checksum)| filled.get(file) == Some(checksum)));
    for cache in ["built", "registry", "src"] {
        assert!(!p.home().join(".fracht").join(cache).exists(), "{cache} is still there");
    }

    p.fracht("cache clean")
        .assert()
        .success()
        .stderr_has("note: there is nothing to remove in [..]/home/.fracht");

    p.fracht("build --offline").toolchain(&gcc).assert().failure().stderr_has(
        "error: cannot look up the versions of `fmt`: registry `default`: \
         http://127.0.0.1:9/index/[..] is needed but `--offline` forbids the network",
    );

    p.write_home("config.toml", &local);
    p.fracht("build").toolchain(&gcc).assert().success();
    let fetched_again = p.home_files();
    let unpacked = |file: &String| {
        file.starts_with("src/default/fmt-10.2.1-") && file.ends_with("/src/fmt.cpp")
    };
    assert!(fetched_again.keys().any(unpacked), "{fetched_again:?}");
    assert!(fetched_again.contains_key("registry/default/archives/fmt-10.2.1.fracht"));
    assert_eq!(
        kinds(&fetched_again),
        ["config.toml", "credentials.toml", "notes", "registry", "src", "templates"]
    );
}

#[test]
fn cache_clean_works_without_a_home_directory() {
    let p = project().build();
    p.fracht("cache clean")
        .assert()
        .success()
        .stderr_has("note: there is nothing to remove in [..]/home/.fracht");
    assert!(!p.home().join(".fracht").exists());

    p.fracht("cache clean")
        .env("FRACHT_HOME", "")
        .env("HOME", "")
        .assert()
        .failure()
        .stderr_has("error: cannot find a home directory: neither FRACHT_HOME nor HOME is set");
}

#[test]
fn cache_clean_refuses_a_home_directory_that_is_the_users() {
    let p = project().build();
    let users = p.home();
    fs::create_dir_all(users.join("src/my-project")).unwrap();
    fs::write(users.join("src/my-project/main.cpp"), "int main() {}\n").unwrap();
    for command in ["cache clean", "cache clean --dry-run"] {
        p.fracht(command)
            .env("FRACHT_HOME", &users)
            .assert()
            .failure()
            .stderr_has(
                "error: refusing to clean [..]/home: it is your home directory, not fracht's",
            )
            .stderr_has("  FRACHT_HOME should name a directory of its own such as ~/.fracht[..]");
    }
    assert!(users.join("src/my-project/main.cpp").is_file());

    p.fracht("cache clean")
        .env("FRACHT_HOME", "/")
        .assert()
        .failure()
        .stderr_has("error: refusing to clean /: it is the root of the file system, not fracht's");
}

#[cfg(unix)]
#[test]
fn cache_that_is_a_link_is_unlinked_and_its_target_kept() {
    let p = project().build();
    let elsewhere = p.home().join("elsewhere");
    fs::create_dir_all(elsewhere.join("repository")).unwrap();
    fs::write(elsewhere.join("repository/HEAD"), "ref: refs/heads/main\n").unwrap();
    p.write_home("config.toml", "");
    std::os::unix::fs::symlink(&elsewhere, p.home().join(".fracht/git")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, p.home().join(".fracht/templates")).unwrap();
    p.write_home("src/.fracht-cache", "");
    p.write_home("src/default/fmt-10.2.1/Fracht.toml", "");
    std::os::unix::fs::symlink(&elsewhere, p.home().join(".fracht/src/link")).unwrap();

    p.fracht("cache clean")
        .assert()
        .success()
        .stderr_has("     Removed [..] B from [..]/home/.fracht: src, git");
    assert!(fs::symlink_metadata(p.home().join(".fracht/git")).is_err());
    assert!(!p.home().join(".fracht/src").exists());
    assert!(elsewhere.join("repository/HEAD").is_file(), "what a link points to is not removed");
    assert!(p.home().join(".fracht/templates/repository/HEAD").is_file());
}

#[test]
fn cache_clean_refuses_a_package_and_a_git_work_tree() {
    let p = package("victim").build();
    let refusals = [
        (p.root(), "it holds Fracht.toml"),
        (p.root().join("third_party/cache"), "it lies inside the package [..]/project"),
    ];
    for (home, why) in refusals {
        fs::create_dir_all(&home).unwrap();
        for command in ["cache clean", "cache clean --dry-run"] {
            p.fracht(command)
                .env("FRACHT_HOME", &home)
                .assert()
                .failure()
                .stderr_has(&format!("error: refusing to clean [..]: {why}, not fracht's"));
        }
    }
    assert!(p.root().join("src/main.cpp").is_file());

    let work_tree = p.home().join("work");
    fs::create_dir_all(work_tree.join(".git")).unwrap();
    fs::create_dir_all(work_tree.join("src")).unwrap();
    p.fracht("cache clean")
        .env("FRACHT_HOME", &work_tree)
        .assert()
        .failure()
        .stderr_has("error: refusing to clean [..]/work: it holds .git, not fracht's");
}

#[test]
fn cache_clean_leaves_directories_alone_that_fracht_did_not_make() {
    let p = project().build();
    let home = p.home().join("cmake-project");
    fs::create_dir_all(home.join("src")).unwrap();
    fs::write(home.join("src/main.cpp"), "int main() {}\n").unwrap();
    fs::create_dir_all(home.join("git/notes")).unwrap();
    for command in ["cache clean --dry-run", "cache clean"] {
        p.fracht(command)
            .env("FRACHT_HOME", &home)
            .assert()
            .success()
            .stderr_has(&format!(
                "warning: left {} alone: it has no .fracht-cache file and does not hold what \
                 fracht keeps there",
                home.join("git").display()
            ))
            .stderr_has(&format!(
                "  if it is fracht's, delete it yourself: rm -r {}",
                home.join("src").display()
            ))
            .stderr_has("note: there is nothing to remove in [..]/cmake-project");
    }
    assert!(home.join("src/main.cpp").is_file());
    assert!(home.join("git/notes").is_dir());
}

#[test]
fn home_of_fracht_0_1_is_recognized_marked_when_used_and_cleaned() {
    let p = package("app").file("Fracht.toml", MANIFEST).build();
    registry().package("fmt", "10.2.1").publish(&p);
    let fmt = "[package]\nname = \"fmt\"\nversion = \"9.1.0\"\ncxx-std = \"11\"\n";
    p.write_home("src/default/fmt-9.1.0/Fracht.toml", fmt);
    p.write_home("src/default/fmt-9.1.0/src/fmt.cpp", "");
    p.write_home("registry/default/archives/fmt-9.1.0.fracht", "");
    p.write_home("git/0123456789abcdef/HEAD", "ref: refs/heads/main\n");
    p.write_home("git/0123456789abcdef/objects/info/packs", "");

    p.fracht("cache clean --dry-run")
        .assert()
        .success()
        .stderr_has("Would remove [..] from [..]/home/.fracht: registry, src, git")
        .stderr_lacks("warning");
    assert!(!p.home().join(".fracht/src/.fracht-cache").exists(), "a dry run changes nothing");

    p.fracht("fetch").assert().success();
    for (cache, marked) in [("src", true), ("registry", true), ("git", false)] {
        let marker = p.home().join(".fracht").join(cache).join(".fracht-cache");
        assert_eq!(marker.is_file(), marked, "{cache}");
    }

    p.fracht("cache clean")
        .assert()
        .success()
        .stderr_has("Removed [..] from [..]/home/.fracht: registry, src, git");
    assert_eq!(p.home_files().keys().collect::<Vec<_>>(), ["config.toml"]);
}
