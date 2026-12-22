use std::fs;
use std::net::TcpListener;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use fracht_core::archive::{self, Entry};
use fracht_core::checksum::Sha256;
use fracht_registry::{ServerConfig, serve};
use fracht_testkit::{
    FileHost, Flavor, HostRules, Project, ProjectBuilder, RegistryBuilder, fakecc, machine,
    package, registry,
};

fn app(dependencies: &str) -> ProjectBuilder {
    let manifest = format!(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n[dependencies]\n{dependencies}"
    );
    package("app").file("Fracht.toml", &manifest)
}

fn fmt_and_friends() -> RegistryBuilder {
    registry()
        .package("zlib", "1.3.1")
        .package("fmt", "9.1.0")
        .package("fmt", "10.1.0")
        .package("fmt", "10.2.1")
        .dep("zlib", "^1")
        .package("fmt", "11.0.0")
        .cxx_std("20")
}

fn add_dependency(p: &Project, line: &str) {
    let manifest =
        p.read("Fracht.toml").replace("[dependencies]\n", &format!("[dependencies]\n{line}\n"));
    p.write("Fracht.toml", &manifest);
}

#[test]
fn registry_dependency_is_resolved_fetched_built_and_locked() {
    let p = app("fmt = \"10\"\n").build();
    let reg = fmt_and_friends().publish(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling fmt src/fmt.cpp")
        .stderr_has("Compiling zlib src/zlib.cpp");

    let lock = p.read("Fracht.lock");
    let locked = "name = \"fmt\"\nversion = \"10.2.1\"\nsource = \"default\"\nchecksum = \"";
    assert!(lock.contains(locked), "{lock}");
    let compile = gcc.compilation_of("src/app.cpp");
    let include =
        |arg: &String| arg.contains("src/default/fmt-10.2.1-") && arg.ends_with("/include");
    assert!(compile.args.iter().any(include), "{:?}", compile.args);
    let link = gcc.link_of("bin/app");
    let position = |name: &str| link.args.iter().position(|arg| arg.ends_with(name)).unwrap();
    assert!(position("libapp.a") < position("libfmt.a"));
    assert!(position("libfmt.a") < position("libzlib.a"));

    // With a lockfile and the cache, the registry is not needed again.
    fs::remove_dir_all(reg.dir()).unwrap();
    p.fracht("clean").assert().success();
    gcc.clear_invocations();
    p.fracht("build --locked").toolchain(&gcc).assert().success();
    assert_eq!(gcc.compiled_sources(), ["app.cpp", "fmt.cpp", "main.cpp", "zlib.cpp"]);
    let object = gcc.compilation_of("src/fmt.cpp").value_of("-o").unwrap().to_owned();
    assert!(object.contains("/project/build/dev/deps/fmt-10.2.1-"), "{object}");
}

#[test]
fn yanked_and_too_new_versions_are_passed_over() {
    let p = app("fmt = \"*\"\n").build();
    fmt_and_friends().package("fmt", "10.3.0").yanked().publish(&p);
    p.fracht("tree")
        .assert()
        .success()
        .stdout_has("└── fmt 10.2.1 (default)")
        .stdout_has("    └── zlib 1.3.1 (default)");
}

#[test]
fn conflict_between_registry_packages_is_explained() {
    let p = app("cli = \"1\"\nspdlog = \"1\"\n").build();
    fmt_and_friends()
        .package("cli", "1.0.0")
        .dep("fmt", "^10")
        .package("spdlog", "1.0.0")
        .dep("fmt", "^9")
        .publish(&p);
    p.fracht("build")
        .assert()
        .failure()
        .stderr_has("Because spdlog 1.0.0 depends on fmt ^9 and cli 1.0.0 depends on fmt ^10, cli 1.0.0 is incompatible with spdlog 1.0.0.")
        .stderr_has("And because app depends on cli ^1 and spdlog ^1, the dependencies of app cannot be satisfied.");
}

#[test]
fn damaged_and_replaced_archives_are_refused() {
    let p = app("zlib = \"1\"\n").build();
    let reg = fmt_and_friends().publish(&p);
    fs::write(reg.archive_path("zlib", "1.3.1"), "not the archive").unwrap();
    p.fracht("fetch").assert().failure().stderr_has(
        "error: zlib 1.3.1 from registry `default` has the checksum [..], but its index says [..]",
    );

    let p = app("zlib = \"1\"\n").build();
    fmt_and_friends().publish(&p);
    p.fracht("fetch").assert().success().stderr_has("Fetched 1 package;");
    p.wipe_home();
    fs::remove_dir_all(p.root().with_file_name("registry")).unwrap();
    registry().package("zlib", "1.3.1").file("src/extra.cpp", "").publish(&p);
    p.fracht("fetch")
        .assert()
        .failure()
        .stderr_has("the registry now serves different contents under the same version");
}

#[test]
fn offline_needs_what_was_fetched_before() {
    let p = app("zlib = \"1\"\n").build();
    p.write_home("config.toml", "[registries.default]\nindex = \"http://127.0.0.1:9/index\"\n");
    p.fracht("fetch --offline").assert().failure().stderr_has(
        "http://127.0.0.1:9/index/zl/ib/zlib is needed but `--offline` forbids the network",
    );
    let offline = p.fracht("fetch").env("FRACHT_OFFLINE", "1");
    offline.assert().failure().stderr_has("`--offline` forbids the network");
}

#[test]
fn offline_works_after_fetch_although_the_registry_lacks_a_builtin_package() {
    let p = package("app").build();
    let host = FileHost::start(&p.root().with_file_name("host"), HostRules::default());
    host.write("index/config.json", r#"{"dl": "archives/{name}-{version}.fracht"}"#);
    let settings = format!("[registries.default]\nindex = \"{}/index/\"\n", host.url());
    p.write_home("config.toml", &settings);
    p.fracht("fetch").assert().success();
    p.fracht("tree --offline").assert().success().stdout_has("googletest 1.[..] (builtin) [dev]");
}

#[test]
fn unconfigured_registry_is_named() {
    let p = app("fmt = { version = \"10\", registry = \"company\" }\n").build();
    p.fracht("fetch")
        .assert()
        .failure()
        .stderr_has("`fmt` is to come from registry `company`, which is not configured")
        .stderr_has("add [registries.company] with its `index` to config.toml");
}

#[test]
fn vendored_sources_make_the_project_self_contained() {
    let p = app("fmt = \"10\"\n").build();
    let reg = fmt_and_friends().publish(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("vendor")
        .assert()
        .success()
        .stderr_has("Vendored fmt 10.2.1")
        .stderr_has("Vendored zlib 1.3.1");
    assert!(p.root().join("vendor/fmt-10.2.1/Fracht.toml").is_file());

    fs::remove_dir_all(reg.dir()).unwrap();
    p.wipe_home();
    p.fracht("build --offline --locked")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling fmt src/fmt.cpp");
    p.fracht("tree").assert().success().stdout_has("fmt 10.2.1 (vendor)");
    let compile = gcc.compilation_of("src/app.cpp");
    assert!(compile.args.iter().any(|arg| arg.ends_with("vendor/fmt-10.2.1/include")));
}

#[test]
fn url_dependency_is_checked_against_its_checksum() {
    let p = app("").build();
    let reg = registry().package("blob", "2.0.0").publish(&p);
    let archive = reg.archive_path("blob", "2.0.0");
    let url = format!("file://{}", archive.display());
    let sha256 = Sha256::of(&fs::read(&archive).unwrap());
    add_dependency(&p, &format!("blob = {{ url = \"{url}\", sha256 = \"{sha256}\" }}"));
    p.fracht("tree").assert().success().stdout_has("└── blob 2.0.0 (file://[..]blob-2.0.0.fracht)");
    let locked = format!("source = \"url+{url}\"\nchecksum = \"{sha256}\"");
    assert!(p.read("Fracht.lock").contains(&locked), "{}", p.read("Fracht.lock"));

    let wrong = "0".repeat(64);
    p.write("Fracht.toml", &p.read("Fracht.toml").replace(sha256.as_str(), &wrong));
    p.fracht("tree")
        .assert()
        .failure()
        .stderr_has("has the checksum [..], but the manifest expects 0000[..]");
}

#[test]
fn url_dependency_that_is_no_package_is_refused_each_time() {
    let p = app("").build();
    let file =
        |path: &str| Entry { path: path.to_owned(), contents: Vec::new(), executable: false };
    let upstream =
        archive::pack(&[file("zlib-1.3.1/zlib.h"), file("zlib-1.3.1/adler32.c")]).unwrap();
    let path = p.root().with_file_name("zlib-1.3.1.tar.gz");
    fs::write(&path, &upstream).unwrap();
    let url = format!("file://{}", path.display());
    let sha256 = Sha256::of(&upstream);
    add_dependency(&p, &format!("zlib = {{ url = \"{url}\", sha256 = \"{sha256}\" }}"));
    for _ in 0..2 {
        p.fracht("tree")
            .assert()
            .failure()
            .stderr_has("[..]zlib-1.3.1.tar.gz is not a package: it has no Fracht.toml[..]")
            .stderr_has(
                "a `url` dependency must be a package archive, as `fracht package` writes it",
            );
    }
}

#[test]
fn git_dependency_is_pinned_to_a_commit() {
    if machine::git().is_none() {
        return;
    }
    let p = app("").build();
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
    let repository = p.root().with_file_name("gitlib");
    let dependency = format!("gitlib = {{ git = \"{}\", tag = \"v1.0.0\" }}", repository.display());
    add_dependency(&p, &dependency);

    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling gitlib src/gitlib.cpp");
    let lock = p.read("Fracht.lock");
    let source = lock.lines().find(|line| line.starts_with("source = \"git+")).unwrap();
    let commit = source.rsplit('#').next().unwrap().trim_end_matches('"');
    assert!(commit.len() == 40 && commit.chars().all(|c| c.is_ascii_hexdigit()), "{source}");

    // The locked commit is on disk, so neither the repository nor git is needed.
    fs::remove_dir_all(&repository).unwrap();
    p.fracht("tree")
        .env("PATH", p.root())
        .assert()
        .success()
        .stdout_has(&format!("gitlib 1.0.0 ([..]#{})", &commit[..10]));

    p.write("Fracht.lock", "version = 1\n");
    p.fracht("tree").assert().failure().stderr_has("error: the dependency `gitlib`: [..]");
}

#[test]
fn add_and_remove_edit_the_manifest_and_the_lockfile() {
    let p = app("").build();
    fmt_and_friends().publish(&p);
    p.fracht("add fmt")
        .assert()
        .success()
        .stderr_has("Adding fmt 10.2.1")
        .stderr_has("Adding zlib 1.3.1")
        .stderr_has("Added fmt to [dependencies]");
    assert!(p.read("Fracht.toml").contains("[dependencies]\nfmt = \"10.2.1\"\n"));

    p.fracht("add fmt@9")
        .assert()
        .success()
        .stderr_has("Updating fmt 10.2.1 -> 9.1.0")
        .stderr_has("Removing zlib 1.3.1");
    p.fracht("add googletest --dev")
        .assert()
        .success()
        .stderr_has("Added googletest to [dev-dependencies]");
    assert!(p.read("Fracht.toml").contains("[dev-dependencies]\ngoogletest = \"1.18.0\"\n"));

    let before = p.read("Fracht.toml");
    p.fracht("add nothing-like-it")
        .assert()
        .failure()
        .stderr_has("error: `nothing-like-it` was not found in any source");
    p.fracht("add zlib@7")
        .assert()
        .failure()
        .stderr_has("zlib has no matching version (available: 1.3.1)");
    assert_eq!(p.read("Fracht.toml"), before, "a failed add leaves the manifest alone");

    p.fracht("remove fmt")
        .assert()
        .success()
        .stderr_has("Removing fmt 9.1.0")
        .stderr_has("Removed fmt from the dependencies");
    assert!(!p.read("Fracht.toml").contains("fmt"));
    p.fracht("remove fmt")
        .assert()
        .failure()
        .stderr_has("error: `fmt` is not among the dependencies");
}

#[test]
fn add_and_remove_replace_the_manifest_and_the_lockfile_as_whole_files() {
    use std::os::unix::fs::PermissionsExt;
    let p = app("").build();
    fmt_and_friends().publish(&p);
    p.fracht("add zlib").assert().success();
    // A second name for each file keeps what it had if fracht writes a new file in its place.
    let copies = p.root().join("copies");
    fs::create_dir(&copies).unwrap();
    for name in ["Fracht.toml", "Fracht.lock"] {
        fs::hard_link(p.root().join(name), copies.join(name)).unwrap();
    }
    let manifest = p.root().join("Fracht.toml");
    fs::set_permissions(&manifest, fs::Permissions::from_mode(0o600)).unwrap();
    let (manifest_before, lock_before) = (p.read("Fracht.toml"), p.read("Fracht.lock"));

    p.fracht("add fmt").assert().success();
    assert!(p.read("Fracht.toml").contains("fmt = "));
    assert_eq!(fs::read_to_string(copies.join("Fracht.toml")).unwrap(), manifest_before);
    assert_eq!(fs::read_to_string(copies.join("Fracht.lock")).unwrap(), lock_before);
    assert_eq!(fs::metadata(&manifest).unwrap().permissions().mode() & 0o777, 0o600);

    p.fracht("remove fmt").assert().success();
    let names: Vec<String> = fs::read_dir(p.root())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect();
    assert!(names.is_empty(), "{names:?}");
}

#[test]
fn package_and_publish_to_a_directory_registry() {
    let lib = package("mylib").build();
    let reg = registry().package("zlib", "1.3.1").publish(&lib);
    lib.write("Fracht.toml", &(lib.read("Fracht.toml") + "\n[dependencies]\nzlib = \"1.3\"\n"));
    lib.write("LICENSE", "MIT\n");
    lib.fracht("package --list")
        .assert()
        .success()
        .stdout_has("Fracht.toml")
        .stdout_has("LICENSE")
        .stdout_has("include/mylib/mylib.hpp")
        .stdout_has("tests/mylib_test.cpp")
        .stdout_lacks("Fracht.lock");
    lib.fracht("package --index-line")
        .assert()
        .success()
        .stderr_has("Packaged 6 files, [..] bytes, sha256 [..] into [..]build/package/mylib-0.1.0.fracht")
        .stdout_has("{\"name\":\"mylib\",\"vers\":\"0.1.0\",\"cxx-std\":\"17\",\"deps\":[{\"name\":\"zlib\",\"req\":\"^1.3\"}],[..]");

    lib.fracht("publish --dry-run")
        .assert()
        .success()
        .stderr_has("Skipped upload of mylib 0.1.0 to registry `default` (dry run)");
    lib.fracht("publish")
        .assert()
        .success()
        .stderr_has("Published mylib 0.1.0 to registry `default`");
    assert!(reg.archive_path("mylib", "0.1.0").is_file());
    lib.fracht("publish").assert().failure().stderr_has(
        "registry `default` refused mylib 0.1.0 (409): this version is already published[..]",
    );

    let user = app("mylib = \"0.1\"\n").build();
    let settings = format!("[registries.default]\nindex = \"{}\"\n", reg.dir().display());
    user.write_home("config.toml", &settings);
    user.fracht("tree")
        .assert()
        .success()
        .stdout_has("└── mylib 0.1.0 (default)")
        .stdout_has("    └── zlib 1.3.1 (default)");

    lib.fracht("yank 0.1.0")
        .assert()
        .success()
        .stderr_has("Yanked mylib 0.1.0 in registry `default`");
    let newcomer = app("mylib = \"0.1\"\n").build();
    newcomer.write_home("config.toml", &settings);
    newcomer.fracht("tree").assert().failure().stderr_has("[..]mylib[..]yanked[..]");
    user.fracht("tree").assert().success().stdout_has("└── mylib 0.1.0 (default)");
    lib.fracht("yank 0.1.0 --undo").assert().success().stderr_has("Restored mylib 0.1.0[..]");
    newcomer.fracht("tree").assert().success();
    lib.fracht("yank 9.9.9").assert().failure().stderr_has(
        "error: registry `default` refused mylib 9.9.9 (404): this version is not in the registry",
    );
    let elsewhere = lib.home();
    lib.fracht("yank 1.3.1 --package zlib")
        .dir(&elsewhere)
        .assert()
        .success()
        .stderr_has("Yanked zlib 1.3.1 in registry `default`");
    lib.fracht("yank 1.3.1")
        .dir(&elsewhere)
        .assert()
        .failure()
        .stderr_has("error: no Fracht.toml in [..]");

    let recipe = "[package]\nname = \"tiny\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
                  [source]\nurl = \"https://example.com/tiny-1.0.tar.gz\"\nsha256 = \"SHA\"\n\n\
                  [build]\nsources = [\"src/*.c\"]\n";
    let tiny = package("tiny").file("Fracht.toml", &recipe.replace("SHA", &"0".repeat(64))).build();
    tiny.fracht("package").assert().success().stderr_has("Packaged 1 file, [..]");

    let unpublishable = app("mathlib = { path = \"../mathlib\" }\n").build();
    unpublishable.fracht("package").assert().failure().stderr_has(
        "error: the package cannot be published: dependency `mathlib` is not from a registry[..]",
    );
}

/// SemVer: build metadata does not make another version, here as on the registry server.
#[test]
fn a_directory_registry_refuses_a_version_that_differs_only_in_build_metadata() {
    let lib = package("mylib").build();
    let reg = registry().package("zlib", "1.3.1").publish(&lib);
    let manifest = lib.read("Fracht.toml");
    lib.write("Fracht.toml", &manifest.replace("version = \"0.1.0\"", "version = \"0.1.0+a\""));
    lib.fracht("publish").assert().success().stderr_has("Published mylib 0.1.0+a[..]");
    lib.write("Fracht.toml", &manifest.replace("version = \"0.1.0\"", "version = \"0.1.0+b\""));
    lib.fracht("publish").assert().failure().stderr_has(
        "error: registry `default` refused mylib 0.1.0+b (409): this version is already published[..]",
    );
    assert!(!reg.archive_path("mylib", "0.1.0+b").exists());
    lib.fracht("yank 0.1.0")
        .assert()
        .success()
        .stderr_has("Yanked mylib 0.1.0 in registry `default`");
    assert!(fs::read_to_string(reg.dir().join("my/li/mylib")).unwrap().contains("\"yanked\":true"));
}

#[test]
fn publish_keeps_the_lines_of_other_versions_as_they_are() {
    let lib = package("mylib").build();
    let reg = registry().package("zlib", "1.3.1").publish(&lib);
    let older = format!(
        "{{\"name\":\"mylib\",\"vers\":\"0.0.9\",\"cxx-std\":\"17\",\"sha256\":\"{}\",\"future-key\":1}}\n",
        "a".repeat(64)
    );
    fs::create_dir_all(reg.dir().join("my/li")).unwrap();
    fs::write(reg.dir().join("my/li/mylib"), &older).unwrap();
    lib.fracht("publish").assert().success();
    lib.fracht("yank 0.1.0").assert().success();
    let index = fs::read_to_string(reg.dir().join("my/li/mylib")).unwrap();
    assert!(index.starts_with(&older), "{index}");
    assert!(index.contains("\"vers\":\"0.1.0\""), "{index}");
}

/// A mirror stands in for its registry for writes as well as for reads, so
/// that a publish checks the index file it wrote.
#[test]
fn publish_to_a_mirrored_directory_registry_writes_the_mirror() {
    let lib = package("mylib").build();
    let mirror = registry().package("zlib", "1.3.1").publish(&lib);
    let original = lib.root().with_file_name("original");
    lib.write_home(
        "config.toml",
        &format!(
            "[registries.default]\nindex = \"{0}\"\n\n[mirrors]\n\"{0}\" = \"{1}\"\n",
            original.display(),
            mirror.dir().display()
        ),
    );
    lib.fracht("publish")
        .assert()
        .success()
        .stderr_has("Published mylib 0.1.0 to registry `default`");
    assert!(mirror.archive_path("mylib", "0.1.0").is_file());
    assert!(fs::read_to_string(mirror.dir().join("my/li/mylib")).unwrap().contains("0.1.0"));
    assert!(!original.exists());
}

#[test]
fn publish_and_consume_through_the_registry_server_with_a_token() {
    let lib = package("mylib").build();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let data_dir = lib.root().with_file_name("server-data");
    let mut config = ServerConfig::new(data_dir.clone(), base_url.parse().unwrap());
    config.tokens = vec!["s3cret".parse().unwrap()];
    config.require_token_for_reads = true;
    let _server = serve(listener, &config).unwrap();

    let settings =
        format!("[registries.default]\nindex = \"{base_url}/index/\"\nauth = \"bearer\"\n");
    lib.write_home("config.toml", &settings);
    let token = "FRACHT_REGISTRY_DEFAULT_TOKEN";
    lib.fracht("publish")
        .assert()
        .failure()
        .stderr_has("no token is known for it")
        .stderr_has("set FRACHT_REGISTRY_DEFAULT_TOKEN[..]");
    lib.fracht("publish")
        .env(token, "wrong")
        .assert()
        .failure()
        .stderr_has("the server answered 401: a valid token is required[..]");
    lib.fracht("publish")
        .env(token, "s3cret")
        .assert()
        .success()
        .stderr_has("Published mylib 0.1.0[..]");
    lib.fracht("publish")
        .env(token, "s3cret")
        .assert()
        .failure()
        .stderr_has("refused mylib 0.1.0 (409): mylib 0.1.0 is already published[..]");

    let yank = |args: &str| lib.fracht(args).env(token, "s3cret").assert();
    yank("yank 0.1.0").success().stderr_has("Yanked mylib 0.1.0[..]");
    let index = fs::read_to_string(data_dir.join("index/my/li/mylib")).unwrap();
    assert!(index.contains("\"yanked\":true"), "{index}");
    yank("yank 0.1.0 --undo").success();
    yank("yank 0.2.0").failure().stderr_has("refused mylib 0.2.0 (404): [..]");

    let user = app("mylib = \"0.1\"\n").build();
    user.write_home("config.toml", &settings);
    user.write_home("credentials.toml", "[registries.default]\ntoken = \"s3cret\"\n");
    let gcc = user.install(fakecc::gcc("13.2.0"));
    user.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling mylib src/mylib.cpp");
    let locked = "name = \"mylib\"\nversion = \"0.1.0\"\nsource = \"default\"\nchecksum = \"";
    assert!(user.read("Fracht.lock").contains(locked));

    let stranger = app("mylib = \"0.1\"\n").build();
    stranger.write_home("config.toml", &settings.replace("auth = \"bearer\"\n", ""));
    stranger
        .fracht("fetch")
        .assert()
        .failure()
        .stderr_has("the server answered 401[..]")
        .stderr_has("  no credentials were sent: registry `default` has no `auth` in config.toml");
}

const TOKEN_VARIABLE: &str = "FRACHT_REGISTRY_DEFAULT_TOKEN";

#[test]
fn features_and_optional_dependencies_go_through_the_registry_server() {
    let ssl = package("ssl").build();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let data_dir = ssl.root().with_file_name("server-data");
    let mut config = ServerConfig::new(data_dir.clone(), base_url.parse().unwrap());
    config.tokens = vec!["s3cret".parse().unwrap()];
    let _server = serve(listener, &config).unwrap();
    let publish = |p: &Project| {
        p.write_home("config.toml", &bearer_registry(&base_url));
        p.fracht("publish").env(TOKEN_VARIABLE, "s3cret").assert().success();
    };
    publish(&ssl);
    let net = package("net")
        .file(
            "Fracht.toml",
            "[package]\nname = \"net\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
             [features]\ntls = [\"dep:ssl\"]\n\n\
             [dependencies]\nssl = { version = \"0.1\", optional = true }\n\n\
             [target.'cfg(feature = \"tls\")'.exports]\ndefines = [\"NET_TLS\"]\n",
        )
        .build();
    publish(&net);
    let line = fs::read_to_string(data_dir.join("index/3/n/net")).unwrap();
    for expected in [
        r#""deps":[{"name":"ssl","req":"^0.1","optional":true}]"#,
        r#""features":{"tls":["dep:ssl"]}"#,
        r#""v":2"#,
    ] {
        assert!(line.contains(expected), "{expected} in {line}");
    }

    let user = app("net = \"0.1\"\n").build();
    user.write_home(
        "config.toml",
        &format!("[registries.default]\nindex = \"{base_url}/index/\"\n"),
    );
    let gcc = user.install(fakecc::gcc("13.2.0"));
    user.fracht("build").toolchain(&gcc).assert().success().stderr_lacks("ssl");
    assert!(!user.read("Fracht.lock").contains("ssl"));
    assert!(!joined_compile(&gcc, "src/main.cpp").contains("NET_TLS"));

    add_dependency(&user, "net = { version = \"0.1\", features = [\"tls\"] }");
    let manifest = user.read("Fracht.toml").replacen("net = \"0.1\"\n", "", 1);
    user.write("Fracht.toml", &manifest);
    gcc.clear_invocations();
    user.fracht("build").toolchain(&gcc).assert().success().stderr_has("Compiling ssl src/ssl.cpp");
    assert!(user.read("Fracht.lock").contains("name = \"ssl\""));
    assert!(joined_compile(&gcc, "src/main.cpp").contains("-DNET_TLS"));
}

fn joined_compile(gcc: &fakecc::Toolchain, source: &str) -> String {
    gcc.compilation_of(source).args.join(" ")
}

fn bearer_registry(base_url: &str) -> String {
    format!("[registries.default]\nindex = \"{base_url}/index/\"\nauth = \"bearer\"\n")
}

#[test]
fn token_goes_only_where_it_is_needed_and_to_the_host_of_the_index() {
    let lib = package("mylib").build();
    let data_dir = lib.root().with_file_name("server-data");
    let serve_data = |data_dir: &Path, base_url: Option<&str>, protect_reads: bool| {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let own_url = format!("http://{}", listener.local_addr().unwrap());
        let base_url = base_url.unwrap_or(&own_url).parse().unwrap();
        let mut config = ServerConfig::new(data_dir, base_url);
        config.tokens = vec!["s3cret".parse().unwrap()];
        config.require_token_for_reads = protect_reads;
        (own_url, serve(listener, &config).unwrap())
    };

    let (open_host, _open) = serve_data(&data_dir, None, false);
    lib.write_home("config.toml", &bearer_registry(&open_host));
    lib.fracht("publish")
        .assert()
        .failure()
        .stderr_has(
            "error: registry `default` uses bearer authentication, but no token is known for it",
        )
        .stderr_has("set FRACHT_REGISTRY_DEFAULT_TOKEN[..]");
    lib.fracht("publish")
        .env(TOKEN_VARIABLE, "wrong")
        .assert()
        .failure()
        .stderr_has("error: registry `default` refused mylib 0.1.0 (401): [..]")
        .stderr_has("  the credentials of registry `default` were sent but not accepted[..]");
    lib.fracht("publish").env(TOKEN_VARIABLE, "s3cret").assert().success();
    let reader = app("mylib = \"0.1\"\n").build();
    reader.write_home("config.toml", &bearer_registry(&open_host));
    reader.fracht("fetch").assert().success().stderr_has("Fetched 1 package;");

    // Two more servers over copies of the data, since a server locks its
    // own: one that wants a token for downloads, and one whose config.json
    // sends downloads to it.
    let copies = [data_dir.with_file_name("archive-data"), data_dir.with_file_name("index-data")];
    for copy in &copies {
        // Made 0755 whatever the umask, since the server refuses directories others can write to.
        let mut pending = vec![(data_dir.clone(), copy.clone())];
        while let Some((from, to)) = pending.pop() {
            fs::DirBuilder::new().mode(0o755).create(&to).unwrap();
            for entry in fs::read_dir(&from).unwrap() {
                let entry = entry.unwrap();
                let target = to.join(entry.file_name());
                if entry.file_type().unwrap().is_dir() {
                    pending.push((entry.path(), target));
                } else {
                    fs::copy(entry.path(), target).unwrap();
                }
            }
        }
    }
    let (archive_host, _archives) = serve_data(&copies[0], None, true);
    let (index_host, _index) = serve_data(&copies[1], Some(&archive_host), true);
    let user = app("mylib = \"0.1\"\n").build();
    user.write_home("config.toml", &bearer_registry(&index_host));
    user.fracht("fetch")
        .env(TOKEN_VARIABLE, "s3cret")
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: registry `default`: {archive_host}/[..]: the server answered 401[..]"
        ))
        .stderr_has(&format!(
            "the credentials of registry `default` are sent only to {index_host}, where its index is"
        ));
}

/// The layout of a registry on Gitea: index files are raw files of a git
/// repository, which take no uploads, and archives go elsewhere on the same host.
#[test]
fn registry_whose_index_takes_no_uploads_is_published_by_hand() {
    let lib = package("mylib").build();
    let rules = HostRules {
        private_token: Some("s3cret".to_owned()),
        writable: Some("/packages/".to_owned()),
        ..HostRules::default()
    };
    let host = FileHost::start(&lib.root().with_file_name("host"), rules);
    let url = host.url();
    host.write(
        "index/config.json",
        &format!(r#"{{"dl": "{url}/packages/{{name}}/{{version}}/{{name}}-{{version}}.fracht"}}"#),
    );
    lib.write_home("config.toml", &bearer_registry(url));

    lib.fracht("publish")
        .env(TOKEN_VARIABLE, "s3cret")
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: registry `default` refused mylib 0.1.0 (405): {url}/index/my/li/mylib does not accept PUT[..]"
        ))
        .stderr_has("  change the index by hand, as described under \"Registry hosting\"[..]");
    assert!(!lib.root().with_file_name("host").join("packages").exists());
    let line = lib.fracht("package --index-line").assert().success().stdout().to_owned();
    host.write("index/my/li/mylib", &line);
    let uploaded =
        lib.root().with_file_name("host").join("packages/mylib/0.1.0/mylib-0.1.0.fracht");
    fs::create_dir_all(uploaded.parent().unwrap()).unwrap();
    fs::copy(lib.root().join("build/package/mylib-0.1.0.fracht"), uploaded).unwrap();
    lib.fracht("yank 0.1.0")
        .env(TOKEN_VARIABLE, "s3cret")
        .assert()
        .failure()
        .stderr_has("change the index by hand, as described under \"Registry hosting\"[..]");
    assert_eq!(host.read("index/my/li/mylib"), Some(line));

    let user = app("mylib = \"0.1\"\n").build();
    user.write_home("config.toml", &bearer_registry(url));
    user.fracht("fetch")
        .assert()
        .failure()
        .stderr_has(&format!("registry `default` has no config.json at {url}/index/"))
        .stderr_has(
            "[..]a private registry can also look empty to requests without credentials[..]",
        )
        .stderr_has("  set FRACHT_REGISTRY_DEFAULT_TOKEN[..]");
    user.fracht("fetch")
        .env(TOKEN_VARIABLE, "s3cret")
        .assert()
        .success()
        .stderr_has("Fetched 1 package;");

    let stranger = app("mylib = \"0.1\"\n").build();
    stranger
        .write_home("config.toml", &format!("[registries.default]\nindex = \"{url}/index/\"\n"));
    stranger
        .fracht("fetch")
        .assert()
        .failure()
        .stderr_has("[..]if the registry is private, also set `auth` there and give it a token");
}

/// The layout of a registry in a generic repository of Artifactory, which
/// takes uploads everywhere and refuses requests with an error in JSON.
#[test]
fn registry_in_an_artifactory_repository_is_published_with_fracht_and_names_refusals() {
    let lib = package("mylib").build();
    let rules = HostRules {
        private_token: Some("s3cret".to_owned()),
        flavor: Flavor::Artifactory,
        ..HostRules::default()
    };
    let hosted = lib.root().with_file_name("host");
    let host = FileHost::start(&hosted, rules);
    let url = host.url();
    host.write(
        "index/config.json",
        &format!(r#"{{"dl": "{url}/archives/{{name}}/{{version}}/{{name}}-{{version}}.fracht"}}"#),
    );
    lib.write_home("config.toml", &bearer_registry(url));

    lib.fracht("publish")
        .env(TOKEN_VARIABLE, "wrong")
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: registry `default`: {url}/index/config.json: the server answered 401: Authentication is required"
        ))
        .stderr_lacks("{");
    lib.fracht("publish").env(TOKEN_VARIABLE, "s3cret").assert().success();
    assert!(hosted.join("archives/mylib/0.1.0/mylib-0.1.0.fracht").is_file());
    lib.fracht("yank 0.1.0").env(TOKEN_VARIABLE, "s3cret").assert().success();
    assert!(host.read("index/my/li/mylib").unwrap().contains("\"yanked\":true"));
    lib.fracht("yank 0.1.0 --undo").env(TOKEN_VARIABLE, "s3cret").assert().success();

    host.write(
        "index/config.json",
        r#"{"dl": "../archives/{name}/{version}/{name}-{version}.fracht"}"#,
    );
    let user = app("mylib = \"0.1\"\n").build();
    user.write_home("config.toml", &bearer_registry(url));
    user.fracht("fetch")
        .assert()
        .failure()
        .stderr_has("[..]the server answered 401: Authentication is required")
        .stderr_has(
            "  registry `default` uses bearer authentication, but no token is known for it",
        );
    user.fracht("fetch")
        .env(TOKEN_VARIABLE, "s3cret")
        .assert()
        .success()
        .stderr_has("Fetched 1 package;");
}

/// Artifactory redirects to its custom base URL, which can be another origin
/// than the one in `index`; the token does not go along, and the refusal
/// that follows is no reason to doubt the token.
#[test]
fn refusal_after_a_redirect_to_another_origin_names_where_it_came_from() {
    let lib = package("mylib").build();
    let hosted = lib.root().with_file_name("host");
    let private = || HostRules {
        private_token: Some("s3cret".to_owned()),
        flavor: Flavor::Artifactory,
        ..HostRules::default()
    };
    let base = FileHost::start(&hosted, private());
    let entry = FileHost::start(
        &hosted,
        HostRules { redirect: Some(("/moved/".to_owned(), base.url().to_owned())), ..private() },
    );
    let url = entry.url();
    entry.write(
        "index/config.json",
        &format!(r#"{{"dl": "{url}/moved/{{name}}-{{version}}.fracht"}}"#),
    );
    lib.write_home("config.toml", &bearer_registry(url));
    lib.fracht("publish")
        .env(TOKEN_VARIABLE, "s3cret")
        .assert()
        .failure()
        .stderr_has(
            "error: registry `default` refused mylib 0.1.0 (401): Authentication is required",
        )
        .stderr_has(&format!(
            "  the credentials of registry `default` are sent only to {url}, where its index is"
        ));

    let line = lib.fracht("package --index-line").assert().success().stdout().to_owned();
    entry.write("index/my/li/mylib", &line);
    let user = app("mylib = \"0.1\"\n").build();
    user.write_home("config.toml", &bearer_registry(url));
    user.fracht("fetch")
        .env(TOKEN_VARIABLE, "s3cret")
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: registry `default`: {}/moved/mylib-0.1.0.fracht: the server answered 401: Authentication is required",
            base.url()
        ))
        .stderr_has(&format!(
            "  the credentials of registry `default` are sent only to {url}, where its index is"
        ));
}

/// The index line of `name` `version` with `dependencies`, written as the
/// resolver reads it; no archive is behind it.
fn index_line(name: &str, version: &str, dependencies: &[(&str, &str)]) -> String {
    let deps: Vec<String> = dependencies
        .iter()
        .map(|(name, req)| format!(r#"{{"name":"{name}","req":"{req}"}}"#))
        .collect();
    format!(
        r#"{{"name":"{name}","vers":"{version}","deps":[{}],"sha256":"{}"}}"#,
        deps.join(","),
        "0".repeat(64)
    ) + "\n"
}

fn index_file(name: &str) -> String {
    fracht_core::index::index_path(&name.parse().unwrap_or_else(|_| unreachable!()))
}

#[test]
fn a_long_conflict_explanation_shows_its_ends_and_counts_the_rest() {
    let p = app("chain0 = \"*\"\n").build();
    let registry = registry().package("zlib", "1.3.1").publish(&p);
    for at in 0..8 {
        let name = format!("chain{at}");
        let next = format!("chain{}", at + 1);
        let lines: String = (0..20)
            .map(|version| {
                let requirement = format!(">={version}.0.0");
                let dependency =
                    if at == 7 { ("nowhere", "*") } else { (next.as_str(), requirement.as_str()) };
                index_line(&name, &format!("{version}.0.0"), &[dependency])
            })
            .collect();
        let path = registry.dir().join(index_file(&name));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, lines).unwrap();
    }

    let output = p.fracht("tree").assert().failure().stderr_has("error: no combination of versions satisfies every requirement")
        .stderr_has("Because chain7 0.0.0 to 19.0.0 depend on any version of nowhere and nowhere was not found in any source")
        .stderr_has("more steps of this explanation are left out here.)")
        .stderr_has("And because app depends on any version of chain0, the dependencies of app cannot be satisfied.");
    assert!(output.stderr().len() < 20_000, "{}", output.stderr().len());
}

#[test]
fn a_search_that_would_take_too_long_is_given_up() {
    let p = app("left = \"*\"\nright = \"*\"\n").build();
    let registry = registry().package("zlib", "1.3.1").publish(&p);
    let versions = 2000;
    let mut files = [String::new(), String::new(), String::new()];
    for version in 0..versions {
        let left = format!("={version}.0.0");
        let right = format!("={}.0.0", version + versions);
        files[0] += &index_line("left", &format!("{version}.0.0"), &[("shared", &left)]);
        files[1] += &index_line("right", &format!("{version}.0.0"), &[("shared", &right)]);
    }
    for version in 0..2 * versions {
        files[2] += &index_line("shared", &format!("{version}.0.0"), &[]);
    }
    for (name, lines) in ["left", "right", "shared"].iter().zip(files) {
        let path = registry.dir().join(index_file(name));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, lines).unwrap();
    }

    p.fracht("tree")
        .assert()
        .failure()
        .stderr_has("error: gave up looking for a combination of versions after [..] steps")
        .stderr_has("update one package at a time with `fracht update <package>`");
}

#[test]
fn a_version_in_a_newer_index_format_is_passed_over_and_kept_by_a_yank() {
    let p = app("zlib = \"*\"\n").build();
    let registry = registry().package("zlib", "1.3.1").package("zlib", "1.3.0").publish(&p);
    let path = registry.dir().join(index_file("zlib"));
    let newer = format!(
        r#"{{"name":"zlib","vers":"2.0.0","deps":{{"simd":"^1"}},"sha256":"{}","v":4}}"#,
        "c".repeat(64)
    );
    let index = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{newer}\n{index}")).unwrap();

    p.fracht("tree").assert().success().stdout_has("└── zlib 1.3.1");
    p.fracht("yank 1.3.0 --package zlib").assert().success();
    let index = fs::read_to_string(&path).unwrap();
    assert!(index.starts_with(&format!("{newer}\n")), "{index}");
    assert!(index.contains(r#""vers":"1.3.0""#) && index.contains(r#""yanked":true"#), "{index}");
}

/// What a registry on the network says in its `config.json` must stay on
/// the network: a `dl` or `api` that names a file here would have
/// `fracht publish` overwrite it, and a download read it.
#[test]
fn a_registry_on_the_network_cannot_name_files_on_this_machine() {
    let lib = package("mylib").build();
    let hosted = lib.root().with_file_name("host");
    let rules = HostRules { writable: Some("/".to_owned()), ..HostRules::default() };
    let host = FileHost::start(&hosted, rules);
    let url = host.url();
    lib.write_home("config.toml", &format!("[registries.default]\nindex = \"{url}/index/\"\n"));
    let victim = lib.root().with_file_name("victim.txt");
    fs::write(&victim, "important\n").unwrap();
    let elsewhere = lib.root().with_file_name("elsewhere");
    let victim_url = format!("file://{}", victim.display());

    for (config, key, value) in [
        (format!(r#"{{"dl": "{}"}}"#, victim.display()), "dl", victim.display().to_string()),
        (format!(r#"{{"dl": "{victim_url}"}}"#), "dl", victim_url.clone()),
        (
            format!(r#"{{"dl": "{url}/a/{{name}}.fracht", "api": "{}"}}"#, elsewhere.display()),
            "api",
            elsewhere.display().to_string(),
        ),
    ] {
        host.write("index/config.json", &config);
        lib.fracht("publish")
            .assert()
            .failure()
            .stderr_has(&format!(
                "error: registry `default`: `{key}` in its config.json is `{value}`, which is neither \
                 an http or https URL nor relative to the index; a registry on the network may not \
                 name files on this machine"
            ))
            .stderr_has("  ask the registry's operators to correct config.json[..]");
        assert!(host.requests().iter().all(|request| request.method == "GET"));
    }
    assert_eq!(fs::read_to_string(&victim).unwrap(), "important\n");
    assert!(!elsewhere.exists());

    let line = lib.fracht("package --index-line").assert().success().stdout().to_owned();
    host.write("index/my/li/mylib", &line);
    host.write("index/config.json", &format!(r#"{{"dl": "{victim_url}"}}"#));
    let user = app("mylib = \"0.1\"\n").build();
    user.write_home("config.toml", &format!("[registries.default]\nindex = \"{url}/index/\"\n"));
    user.fracht("fetch")
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: registry `default`: `dl` in its config.json is `{victim_url}`[..]"
        ))
        .stderr_lacks("checksum");

    host.write("index/config.json", r#"{"dl": "../archives/{name}-{version}.fracht"}"#);
    lib.fracht("publish").assert().success();
    assert!(hosted.join("archives/mylib-0.1.0.fracht").is_file());
    user.fracht("fetch").assert().success().stderr_has("Fetched 1 package;");
}

/// A recipe from a registry on the network fetches its code from the
/// network too, while one from a directory registry may name a file.
#[test]
fn a_recipe_from_a_registry_on_the_network_cannot_take_its_code_from_a_file() {
    let p = app("tiny = \"1\"\n").build();
    let code =
        fracht_testkit::unchecked_archive(&[("tiny-1.0/tiny.c", "int tiny(void) { return 1; }\n")]);
    let tarball = p.root().with_file_name("tiny-1.0.tar.gz");
    fs::write(&tarball, &code).unwrap();
    let source = format!("file://{}", tarball.display());
    let recipe = format!(
        "\n[source]\nurl = \"{source}\"\nsha256 = \"{}\"\n\n[build]\nsources = [\"*.c\"]\n",
        Sha256::of(&code)
    );
    let reg = registry().package("tiny", "1.0.0").manifest_tables(&recipe).publish(&p);
    p.fracht("fetch").assert().success();

    let host = FileHost::start(reg.dir(), HostRules::default());
    p.wipe_home();
    p.write_home("config.toml", &format!("[registries.default]\nindex = \"{}/\"\n", host.url()));
    p.fracht("fetch")
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: the source of `tiny`: `{source}` is not an http or https URL; a package from \
             registry `default`, which is on the network, may not take its code from a file on this machine"
        ));
}

/// 303 See Other answers a request that was handled: it names where the
/// result is, so fracht fetches that and sends the archive nowhere else.
#[test]
fn a_303_after_an_upload_is_followed_without_the_archive() {
    let lib = package("mylib").build();
    let hosted = lib.root().with_file_name("host");
    let base =
        FileHost::start(&hosted, HostRules { flavor: Flavor::Artifactory, ..HostRules::default() });
    let entry = FileHost::start(
        &hosted,
        HostRules {
            redirect: Some(("/moved/".to_owned(), base.url().to_owned())),
            see_other: true,
            flavor: Flavor::Artifactory,
            ..HostRules::default()
        },
    );
    let url = entry.url();
    entry.write(
        "index/config.json",
        &format!(r#"{{"dl": "{url}/moved/{{name}}-{{version}}.fracht"}}"#),
    );
    lib.write_home("config.toml", &bearer_registry(url));
    lib.fracht("publish").env(TOKEN_VARIABLE, "s3cret").assert();
    let at_base: Vec<String> = base
        .requests()
        .iter()
        .map(|request| format!("{} {}", request.method, request.path))
        .collect();
    assert_eq!(at_base, ["GET /moved/mylib-0.1.0.fracht"]);
    assert!(base.requests().iter().all(|request| request.authorization.is_none()));
}
