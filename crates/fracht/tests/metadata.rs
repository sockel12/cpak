//! `fracht metadata`: the package as JSON, with the paths a build with the
//! same flags uses, read without a compiler; and `fracht test --no-run`.

use std::path::Path;

use fracht_testkit::fakecc;
use fracht_testkit::{Project, package};
use serde_json::json;

const ARM: &str = "aarch64-fake-linux-gnu";

const MANIFEST: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
[dev-dependencies]\ngoogletest = \"1\"\n\n\
[build]\nexclude = [\"src/bin/old.cpp\", \"tests/flaky_test.cpp\"]\n\n\
[target.'cfg(windows)'.build]\nexclude = [\"src/bin/zip.cpp\"]\n\n\
[[bin]]\nname = \"pe_pack\"\nsources = [\"tools/pack/**\"]\n\n\
[[test]]\nname = \"long\"\nsources = [\"tests/long/**\"]\n";

/// The package `app` with a main program, programs in `src/bin/`, one of
/// `[[bin]]`, a default test program and one of `[[test]]`, and a program
/// and a test source that `exclude` leaves out.
fn app() -> Project {
    package("app")
        .file("Fracht.toml", MANIFEST)
        .file("src/bin/zip.cpp", "int main() {}\n")
        .file("src/bin/old.cpp", "int main() {}\n")
        .file("src/bin/pack/main.cpp", "int main() {}\n")
        .file("tools/pack/main.cpp", "int main() {}\n")
        .file("tests/flaky_test.cpp", "#include <gtest/gtest.h>\n")
        .file("tests/long/long_test.cpp", "#include <gtest/gtest.h>\n")
        .build()
}

#[test]
fn metadata_names_what_build_and_test_build_and_where_they_put_it() {
    let p = app();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let arm = p.install(fakecc::gcc("13.2.0").cross(ARM));
    let no_compiler = p.root().join("no-compiler");
    let root = p.root();
    let root = root.to_str().unwrap();

    for flags in ["", "--release", &format!("--target {ARM}"), &format!("--release --target {ARM}")]
    {
        let run = p.fracht(&format!("metadata {flags}")).env("PATH", &no_compiler).assert();
        let metadata = run.success().stdout_json();
        let profile = if flags.contains("--release") { "release" } else { "dev" };
        let out_dir = if flags.contains("--target") {
            format!("{root}/build/target/{ARM}/{profile}")
        } else {
            format!("{root}/build/{profile}")
        };
        assert_eq!(metadata["format"], 1);
        assert_eq!(
            metadata["package"],
            json!({
                "name": "app",
                "version": "0.1.0",
                "directory": root,
                "manifest": format!("{root}/Fracht.toml"),
                "cxx-std": "17",
                "library": {
                    "kind": "static",
                    "reason": "unset",
                    "path": format!("{out_dir}/lib/libapp.a"),
                },
            })
        );
        let mut build = json!({
            "profile": profile,
            "directory": out_dir,
            "compile-commands": format!("{root}/build/compile_commands.json"),
        });
        if flags.contains("--target") {
            build["target"] = json!(ARM);
        }
        assert_eq!(metadata["build"], build);
        let bin = |file: &str| format!("{out_dir}/bin/{file}");
        assert_eq!(
            metadata["programs"],
            json!([
                { "name": "app", "path": bin("app"), "sources": ["src/main.cpp"] },
                { "name": "pack", "path": bin("pack"), "sources": ["src/bin/pack/main.cpp"] },
                { "name": "zip", "path": bin("zip"), "sources": ["src/bin/zip.cpp"] },
                { "name": "pe_pack", "path": bin("pe_pack"), "sources": ["tools/pack/main.cpp"] },
            ])
        );
        assert_eq!(
            metadata["tests"],
            json!([
                {
                    "name": "app",
                    "path": bin("app-tests"),
                    "sources": ["tests/app_test.cpp"],
                    "googletest": true,
                },
                {
                    "name": "long",
                    "path": bin("app-long-tests"),
                    "sources": ["tests/long/long_test.cpp"],
                    "googletest": true,
                },
            ])
        );
        let lockfile = p.root().join("Fracht.lock");
        if lockfile.exists() {
            assert_eq!(
                metadata["dependencies"],
                json!([{ "name": "googletest", "version": "1.18.0", "source": "builtin" }])
            );
        } else {
            assert_eq!(metadata.get("dependencies"), None, "{metadata}");
        }

        let build = |command: &str| {
            let command = p.fracht(&format!("{command} {flags}"));
            if flags.contains("--target") {
                command.on_path(&[&arm])
            } else {
                command.toolchain(&gcc)
            }
        };
        build("build").assert().success();
        build("test --no-run").assert().success().stdout_lacks("fake program");
        let paths = metadata["programs"]
            .as_array()
            .unwrap()
            .iter()
            .chain(metadata["tests"].as_array().unwrap());
        for path in paths.map(|executable| executable["path"].as_str().unwrap()) {
            assert!(Path::new(path).is_file(), "{flags}: {path}");
        }
        assert!(Path::new(metadata["build"]["directory"].as_str().unwrap()).is_dir());
        assert!(Path::new(metadata["build"]["compile-commands"].as_str().unwrap()).is_file());
        assert!(lockfile.is_file());
    }
}

#[test]
fn metadata_writes_nothing_and_needs_no_compiler() {
    let p = package("app").build();
    let listing = |dir: &Path| {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let (project, home) = (listing(&p.root()), listing(&p.home()));
    p.fracht("metadata --release").env("PATH", p.root().join("none")).assert().success();
    assert_eq!(listing(&p.root()), project);
    assert_eq!(listing(&p.home()), home);
    assert!(!p.root().join("build").exists());
    assert!(!p.root().join("Fracht.lock").exists());
    assert!(p.home_files().is_empty());
}

#[test]
fn dependencies_come_from_a_lockfile_that_covers_the_manifest() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let metadata = || p.fracht("metadata").assert().success().stdout_json();
    assert_eq!(metadata().get("dependencies"), None);

    p.fracht("build").toolchain(&gcc).assert().success();
    let googletest = json!([{ "name": "googletest", "version": "1.18.0", "source": "builtin" }]);
    assert_eq!(metadata()["dependencies"], googletest);

    let manifest = p.read("Fracht.toml");
    p.write("Fracht.toml", &format!("{manifest}lib = {{ path = \"lib\" }}\n"));
    assert_eq!(metadata().get("dependencies"), None, "Fracht.lock lacks `lib`");

    p.write("Fracht.toml", &manifest.replace("googletest = \"1\"", "googletest = \"2\""));
    assert_eq!(metadata().get("dependencies"), None, "1.18.0 is not ^2");

    p.write("Fracht.toml", &manifest);
    let lockfile = p.read("Fracht.lock");
    p.write("Fracht.lock", &format!("<<<<<<< ours\n{lockfile}"));
    let run = p.fracht("metadata").assert().success();
    let run = run.stderr_has("warning: [..]Fracht.lock: line 1 is a merge conflict marker[..]");
    let run = run.stderr_has("  the output leaves out `dependencies`");
    assert_eq!(run.stdout_json().get("dependencies"), None);

    let none = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n";
    p.write("Fracht.toml", none);
    std::fs::remove_file(p.root().join("Fracht.lock")).unwrap();
    assert_eq!(metadata()["dependencies"], json!([]), "nothing to lock");
    assert_eq!(metadata()["tests"][0]["googletest"], false);
}

#[test]
fn manifest_that_does_not_parse_prints_nothing_on_stdout() {
    let p = package("app").file("Fracht.toml", "[package]\nname = \"app\"\n").build();
    let run = p.fracht("metadata").assert().failure().stderr_has("error: [..]Fracht.toml: [..]");
    assert_eq!(run.code(), Some(1));
    assert_eq!(run.stdout(), "");
}

#[test]
fn metadata_refuses_a_target_that_is_not_a_triple() {
    let p = package("app").build();
    let run = p.fracht("metadata --target ../x").assert().failure();
    let run = run.stderr_has("[..]`../x` is not a target triple[..]");
    assert_eq!(run.code(), Some(2));
    assert_eq!(run.stdout(), "");
}

#[test]
fn test_no_run_builds_the_test_programs_and_names_them() {
    let p = app();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test --no-run")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Finished dev profile in [..]")
        .stderr_has("       Built build/dev/bin/app-tests")
        .stderr_has("       Built build/dev/bin/app-long-tests")
        .stderr_lacks("Running")
        .stdout_lacks("fake program");
    assert!(p.root().join("build/dev/bin/app-long-tests").is_file());

    p.fracht("test --no-run --test long")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("       Built build/dev/bin/app-long-tests")
        .stderr_lacks("app-tests");

    for usage in ["test --no-run Greeting", "test --no-run -- --gtest_repeat=2"] {
        let run = p.fracht(usage).toolchain(&gcc).assert().failure();
        let run = run.stderr_has("error: the argument '--no-run' cannot be used with [..]");
        assert_eq!(run.code(), Some(2), "{usage}");
    }
}
