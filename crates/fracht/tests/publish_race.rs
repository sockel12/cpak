//! `fracht publish` and `fracht yank` on plain storage while another writer
//! changes the same index file. The file host plays that writer at a chosen
//! moment, counted in the requests for the index file of `mylib`: the first
//! `GET` is the lookup, the second the read before the claim, the third the
//! check after it.

use std::path::PathBuf;

use fracht_testkit::{FileHost, Flavor, HostRules, Interference, Moment, Project, package};

const TOKEN: &str = "FRACHT_REGISTRY_DEFAULT_TOKEN";
const INDEX_FILE: &str = "/index/my/li/mylib";

/// What another publisher of `mylib` wrote, `version` with an archive of all `digit`s.
fn line(version: &str, digit: char, yanked: bool) -> String {
    format!(
        "{{\"name\":\"mylib\",\"vers\":\"{version}\",\"cxx-std\":\"17\",\"deps\":[],\"sha256\":\"{}\",\"yanked\":{yanked}}}\n",
        digit.to_string().repeat(64)
    )
}

fn host_for(
    lib: &Project,
    conditional: bool,
    interference: Option<Interference>,
) -> (FileHost, PathBuf) {
    let hosted = lib.root().with_file_name("host");
    let rules = HostRules {
        flavor: Flavor::Artifactory,
        conditional,
        interference,
        ..HostRules::default()
    };
    let host = FileHost::start(&hosted, rules);
    host.write(
        "index/config.json",
        r#"{"dl": "../archives/{name}/{version}/{name}-{version}.fracht"}"#,
    );
    lib.write_home(
        "config.toml",
        &format!("[registries.default]\nindex = \"{}/index/\"\nauth = \"bearer\"\n", host.url()),
    );
    (host, hosted)
}

fn interference(moment: Moment, contents: String) -> Option<Interference> {
    Some(Interference { path: INDEX_FILE.to_owned(), moment, contents })
}

#[test]
fn a_line_that_a_slower_writer_overwrote_is_written_again() {
    let lib = package("mylib").build();
    let theirs = line("0.0.9", 'a', false);
    let (host, _) = host_for(&lib, false, interference(Moment::AfterPut(1), theirs.clone()));
    lib.fracht("publish")
        .env(TOKEN, "t")
        .assert()
        .success()
        .stderr_has("note: another publish or yank of mylib wrote the registry at the same moment; fracht read it again and wrote it 1 more time")
        .stderr_has("Published mylib 0.1.0[..]");
    let index = host.read("index/my/li/mylib").unwrap();
    assert!(index.starts_with(&theirs), "{index}");
    assert!(
        index.contains("\"vers\":\"0.1.0\"") && index.ends_with("\"yanked\":false}\n"),
        "{index}"
    );
}

#[test]
fn the_second_check_after_a_pause_catches_a_late_overwrite() {
    let lib = package("mylib").build();
    let theirs = line("0.0.9", 'a', false);
    let (host, _) = host_for(&lib, false, interference(Moment::AfterGet(3), theirs.clone()));
    lib.fracht("publish").env(TOKEN, "t").assert().success().stderr_has("[..]wrote it 1 more time");
    let index = host.read("index/my/li/mylib").unwrap();
    assert!(index.starts_with(&theirs) && index.contains("\"vers\":\"0.1.0\""), "{index}");
}

#[test]
fn a_host_with_conditional_writes_refuses_the_stale_write_and_fracht_merges() {
    let lib = package("mylib").build();
    let theirs = line("0.0.9", 'a', false);
    let (host, _) = host_for(&lib, true, interference(Moment::BeforePut(1), theirs.clone()));
    lib.fracht("publish").env(TOKEN, "t").assert().success().stderr_has("[..]wrote it 1 more time");
    let index = host.read("index/my/li/mylib").unwrap();
    assert!(index.starts_with(&theirs) && index.contains("\"vers\":\"0.1.0\""), "{index}");
}

#[test]
fn hosts_that_honor_conditions_take_a_publish_without_interference() {
    let lib = package("mylib").build();
    let (host, _) = host_for(&lib, true, None);
    lib.fracht("publish").env(TOKEN, "t").assert().success().stderr_lacks("more time");
    lib.fracht("yank 0.1.0").env(TOKEN, "t").assert().success().stderr_lacks("more time");
    assert!(host.read("index/my/li/mylib").unwrap().contains("\"yanked\":true"));
}

#[test]
fn the_loser_of_a_race_for_one_version_uploads_nothing() {
    let lib = package("mylib").build();
    let theirs = line("0.1.0", 'a', true);
    let (host, hosted) = host_for(&lib, false, interference(Moment::AfterGet(1), theirs.clone()));
    lib.fracht("publish")
        .env(TOKEN, "t")
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: registry `default` refused mylib 0.1.0 (409): someone else published this version at the same moment, with the archive {}",
            "a".repeat(64)
        ));
    assert_eq!(host.read("index/my/li/mylib"), Some(theirs));
    assert!(!hosted.join("archives").exists());
}

#[test]
fn a_yank_that_a_slower_writer_undid_is_written_again() {
    let lib = package("mylib").build();
    let (host, _) = host_for(&lib, false, None);
    lib.fracht("publish").env(TOKEN, "t").assert().success();
    let published = host.read("index/my/li/mylib").unwrap();
    let racing = package("mylib").build();
    let (host, _) = host_for(&racing, false, interference(Moment::AfterPut(1), published.clone()));
    host.write("index/my/li/mylib", &published);
    racing
        .fracht("yank 0.1.0")
        .env(TOKEN, "t")
        .assert()
        .success()
        .stderr_has("[..]wrote it 1 more time")
        .stderr_has("Yanked mylib 0.1.0[..]");
    assert!(host.read("index/my/li/mylib").unwrap().contains("\"yanked\":true"));
}

#[test]
fn a_publish_that_stopped_after_its_claim_is_finished_by_the_next() {
    let lib = package("mylib").build();
    let (host, hosted) = host_for(&lib, false, None);
    let mine = lib.fracht("package --index-line").assert().success().stdout().to_owned();
    host.write("index/my/li/mylib", &mine.replace("\"yanked\":false", "\"yanked\":true"));
    lib.fracht("publish")
        .env(TOKEN, "t")
        .assert()
        .success()
        .stderr_has("note: an earlier publish of mylib 0.1.0 had stopped before its archive was uploaded; this one finished it");
    assert_eq!(host.read("index/my/li/mylib"), Some(mine));
    assert!(hosted.join("archives/mylib/0.1.0/mylib-0.1.0.fracht").is_file());
    lib.fracht("yank 0.1.0").env(TOKEN, "t").assert().success();
    lib.fracht("publish").env(TOKEN, "t").assert().failure().stderr_has(
        "[..](409): this version is published and yanked; `fracht yank --undo` puts it back",
    );
}

#[test]
fn a_claim_whose_archive_is_refused_is_withdrawn() {
    let lib = package("mylib").build();
    let hosted = lib.root().with_file_name("host");
    let rules = HostRules { writable: Some("/index/".to_owned()), ..HostRules::default() };
    let host = FileHost::start(&hosted, rules);
    host.write(
        "index/config.json",
        r#"{"dl": "../archives/{name}/{version}/{name}-{version}.fracht"}"#,
    );
    lib.write_home(
        "config.toml",
        &format!("[registries.default]\nindex = \"{}/index/\"\nauth = \"bearer\"\n", host.url()),
    );
    lib.fracht("publish")
        .env(TOKEN, "t")
        .assert()
        .failure()
        .stderr_has("[..](405): [..]archives[..]");
    assert_eq!(host.read("index/my/li/mylib"), Some(String::new()));
}
