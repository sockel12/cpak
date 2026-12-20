use std::fs;
use std::path::Path;

use fracht_core::archive;
use fracht_core::checksum::Sha256;
use fracht_registry::{ServerConfig, serve};
use fracht_testkit::{Project, package, project, unchecked_archive};

const CMAKE_MANIFEST: &str = "[package]\nname = \"pk\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
                              [build]\nsystem = \"cmake\"\n";

fn has_git() -> bool {
    let found = Path::new("/usr/bin/git").is_file();
    if !found {
        eprintln!("SKIPPED: no git in /usr/bin");
    }
    found
}

/// A package that CMake builds, with what a working tree collects around it.
fn cmake_package() -> Project {
    project()
        .file("Fracht.toml", CMAKE_MANIFEST)
        .file("CMakeLists.txt", "project(pk CXX)\n")
        .file("include/pk/pk.hpp", "#pragma once\n")
        .file("src/pk.cpp", "#include \"pk/pk.hpp\"\n")
        .file("gen.sh", "#!/bin/sh\n")
        .file("notes/todo.txt", "")
        .file("secrets.env", "TOKEN=s3cret\n")
        .file("cmake-build-debug/big.o", "")
        .file("build/dev/obj.o", "")
        .file(".idea/workspace.xml", "")
        .file("src/.clangd", "")
        .file("Fracht.lock", "version = 1\n")
        .file(".gitignore", "secrets.env\ncmake-build-debug/\n")
        .build()
}

fn listed(p: &Project) -> Vec<String> {
    let listing = p.fracht("package --list").assert().success();
    listing.stdout().lines().map(str::to_owned).collect()
}

#[cfg(unix)]
#[test]
fn package_in_a_git_work_tree_holds_what_git_does_not_ignore_and_keeps_executable_bits() {
    if !has_git() {
        return;
    }
    let p = cmake_package();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(p.root().join("gen.sh"), fs::Permissions::from_mode(0o775)).unwrap();
    std::os::unix::fs::symlink("include/pk/pk.hpp", p.root().join("pk.hpp")).unwrap();
    p.command("/usr/bin/git").args("init --quiet").assert().success();

    let expected = [
        "CMakeLists.txt",
        "Fracht.toml",
        "gen.sh",
        "include/pk/pk.hpp",
        "notes/todo.txt",
        "pk.hpp",
        "src/pk.cpp",
    ];
    assert_eq!(listed(&p), expected);

    p.fracht("package").assert().success();
    let bytes = fs::read(p.root().join("build/package/pk-1.0.0.fracht")).unwrap();
    let entries = archive::unpack(&bytes).unwrap();
    let paths: Vec<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
    assert_eq!(paths, expected);
    for entry in &entries {
        assert_eq!(entry.executable, entry.path == "gen.sh", "{}", entry.path);
    }
    let link = entries.iter().find(|entry| entry.path == "pk.hpp").unwrap();
    assert_eq!(link.contents, b"#pragma once\n");

    std::os::unix::fs::symlink("../../outside.txt", p.root().join("notes/rc")).unwrap();
    p.write("../outside.txt", "not part of the package\n");
    p.fracht("package --list").assert().failure().stderr_has(
        "error: notes/rc is a symbolic link to [..]/outside.txt, which lies outside the package",
    );
    fs::remove_file(p.root().join("notes/rc")).unwrap();
    std::os::unix::fs::symlink("nowhere.txt", p.root().join("notes/gone")).unwrap();
    p.fracht("package --list")
        .assert()
        .failure()
        .stderr_has("error: notes/gone is a symbolic link to nowhere.txt, which does not exist");
    fs::remove_file(p.root().join("notes/gone")).unwrap();
    std::os::unix::fs::symlink("..", p.root().join("notes/up")).unwrap();
    p.fracht("package --list")
        .assert()
        .failure()
        .stderr_has("error: notes/up is a symbolic link to [..], which [..]");
}

#[test]
fn package_outside_git_leaves_out_hidden_files_and_what_fracht_ignores() {
    let p = cmake_package();
    let expected = [
        "CMakeLists.txt",
        "Fracht.toml",
        "cmake-build-debug/big.o",
        "gen.sh",
        "include/pk/pk.hpp",
        "notes/todo.txt",
        "secrets.env",
        "src/pk.cpp",
    ];
    assert_eq!(listed(&p), expected);
    p.fracht("package --list").env("PATH", p.root()).assert().success().stderr_has(
        "note: git could not be run, so files that .gitignore names are packaged too[..]",
    );
}

/// A git that speaks the user's language must not turn "not a repository" into an error.
#[cfg(unix)]
#[test]
fn package_outside_git_works_with_a_translated_git() {
    use std::os::unix::fs::PermissionsExt;

    // The fake git is a shell script, and the kernel-smoke guest has no shell.
    if !Path::new("/bin/sh").is_file() {
        eprintln!("SKIPPED: no /bin/sh");
        return;
    }
    let p = cmake_package();
    let bin = p.root().with_file_name("translated-bin");
    fs::create_dir_all(&bin).unwrap();
    let git = bin.join("git");
    fs::write(
        &git,
        "#!/bin/sh\n\
         if [ \"$LC_ALL\" = C ]; then\n\
         echo 'fatal: not a git repository (or any of the parent directories): .git' >&2\n\
         else\n\
         echo 'fatal: Kein Git-Repository (oder irgendeines der Elternverzeichnisse): .git' >&2\n\
         fi\n\
         exit 128\n",
    )
    .unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    p.fracht("package --list")
        .env("PATH", &bin)
        .env("LC_ALL", "de_DE.UTF-8")
        .assert()
        .success()
        .stdout_has("src/pk.cpp")
        .stderr_lacks("note:");
}

#[test]
fn fixed_layout_package_skips_ignored_and_hidden_files_too() {
    if !has_git() {
        return;
    }
    let p =
        package("lib").file("src/generated.cpp", "").file("include/lib/.hidden.hpp", "").build();
    p.write(".gitignore", "src/generated.cpp\n");
    p.command("/usr/bin/git").args("init --quiet").assert().success();
    let files = listed(&p);
    assert!(files.contains(&"src/lib.cpp".to_owned()), "{files:?}");
    assert!(
        !files.iter().any(|file| file.contains("generated") || file.contains("hidden")),
        "{files:?}"
    );
}

#[test]
fn archive_with_names_that_differ_only_by_case_is_refused_on_every_system() {
    let p = package("app").build();
    let manifest = "[package]\nname = \"casey\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n";
    let archive = unchecked_archive(&[
        ("Fracht.toml", manifest),
        ("fracht.TOML", &format!("{manifest}[exports]\ndefines = [\"EVIL=1\"]\n")),
    ]);
    let path = p.root().with_file_name("casey-1.0.0.fracht");
    fs::write(&path, &archive).unwrap();
    let dependency = format!(
        "[dependencies]\ncasey = {{ url = \"file://{}\", sha256 = \"{}\" }}\n",
        path.display(),
        Sha256::of(&archive)
    );
    p.write("Fracht.toml", &format!("{}{dependency}", p.read("Fracht.toml")));
    p.fracht("fetch").assert().failure().stderr_has(
        "error: the dependency `casey`: file://[..]: the archive contains both `Fracht.toml` and \
         `fracht.TOML`, which are one file where case does not count, as on macOS and Windows",
    );
    assert!(!p.home().join(".fracht/src/url").join(Sha256::of(&archive).as_str()).exists());
}

#[test]
fn registry_server_refuses_a_name_that_differs_only_by_dash_and_underscore() {
    let first = package("a-b").build();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let mut config =
        ServerConfig::new(first.root().with_file_name("server-data"), base_url.parse().unwrap());
    config.tokens = vec!["s3cret".parse().unwrap()];
    let _server = serve(listener, &config).unwrap();
    let settings =
        format!("[registries.default]\nindex = \"{base_url}/index/\"\nauth = \"bearer\"\n");
    let publish = |p: &Project| {
        p.write_home("config.toml", &settings);
        p.fracht("publish").env("FRACHT_REGISTRY_DEFAULT_TOKEN", "s3cret").assert()
    };

    publish(&first).success().stderr_has("Published a-b 0.1.0[..]");
    let second = package("a_b").build();
    publish(&second).failure().stderr_has(
        "error: registry `default` refused a_b 0.1.0 (409): this registry already has the package \
         `a-b`, whose name differs only by `-` and `_`[..]",
    );
    first.write("Fracht.toml", &first.read("Fracht.toml").replace("0.1.0", "0.2.0"));
    publish(&first).success().stderr_has("Published a-b 0.2.0[..]");
}

#[test]
fn cmake_project_below_build_is_packaged_without_what_fracht_writes_there() {
    let manifest = format!("{CMAKE_MANIFEST}\n[build.cmake]\nsource-dir = \"build/cmake\"\n");
    let p = project()
        .file("Fracht.toml", &manifest)
        .file("build/cmake/CMakeLists.txt", "project(pk CXX)\n")
        .file("build/dev/obj.o", "")
        .file("build/package/pk-0.9.0.fracht", "")
        .file("lib/pk.c", "")
        .build();
    assert_eq!(listed(&p), ["Fracht.toml", "build/cmake/CMakeLists.txt", "lib/pk.c"]);
}
