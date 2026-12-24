//! `[patch]` says where a package comes from for the whole graph, and
//! `[override]` replaces every requirement on a package; only the top
//! manifest's count.

use fracht_testkit::{Project, ProjectBuilder, fakecc, machine, project, registry};

const APP: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n";

/// A program in `dir` with the manifest `manifest`.
fn program(builder: ProjectBuilder, dir: &str, manifest: &str) -> ProjectBuilder {
    builder
        .file(&format!("{dir}Fracht.toml"), manifest)
        .file(&format!("{dir}include/app/app.hpp"), "#pragma once\n")
        .file(&format!("{dir}src/main.cpp"), "int main() {}\n")
        .file(&format!("{dir}tests/.keep"), "")
}

/// An application that depends on `dependencies`, with a registry in which
/// spdlog 1.12.0 asks for fmt >=9, <11.
fn app(dependencies: &str, rest: &str) -> Project {
    let manifest = format!("{APP}[dependencies]\n{dependencies}\n{rest}");
    let p = program(project(), "", &manifest).build();
    registry()
        .package("fmt", "10.2.1")
        .package("fmt", "11.0.2")
        .package("spdlog", "1.12.0")
        .dep("fmt", ">=9, <11")
        .publish(&p);
    p
}

/// A copy of fmt with `version`, next to the project.
fn my_fmt(p: &Project, version: &str) {
    p.write(
        "../my-fmt/Fracht.toml",
        &format!("[package]\nname = \"fmt\"\nversion = \"{version}\"\ncxx-std = \"11\"\n"),
    );
    p.write("../my-fmt/include/fmt/fmt.hpp", "#pragma once\n");
    p.write("../my-fmt/src/fmt.cpp", "int fixed;\n");
}

#[test]
fn an_override_settles_a_conflict_that_fails_without_it() {
    let p = app("spdlog = \"1\"\nfmt = \"11\"\n", "");
    p.fracht("tree")
        .assert()
        .failure()
        .stderr_has("error: no combination of versions satisfies every requirement")
        .stderr_has("spdlog 1.12.0 depends on fmt >=9, <11");

    p.write("Fracht.toml", &format!("{}[override]\nfmt = \"11.0.2\"\n", p.read("Fracht.toml")));
    p.fracht("tree")
        .assert()
        .success()
        .stdout_has("├── fmt 11.0.2 (default) [overridden]")
        .stdout_has("    └── fmt 11.0.2 (default) [overridden]")
        .stderr_lacks("warning");
    assert!(p.read("Fracht.lock").contains("name = \"fmt\"\nversion = \"11.0.2\""));
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build --locked").toolchain(&gcc).assert().success();
    p.fracht("update").assert().success();

    p.write("Fracht.toml", &p.read("Fracht.toml").replace("fmt = \"11.0.2\"", "fmt = \"^12\""));
    p.fracht("tree").assert().failure().stderr_has(
        "Because app depends on fmt ^12 (overridden by [override]) and fmt has no matching version",
    );

    p.write("Fracht.toml", &p.read("Fracht.toml").replace("fmt = \"^12\"", "fmt = \"=10.2.1\""));
    p.fracht("build --locked")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("Fracht.lock is out of date and `--locked` forbids changing it");
    p.fracht("tree").assert().success().stdout_has("fmt 10.2.1 (default) [overridden]");
}

#[test]
fn a_path_patch_replaces_a_registry_package_that_a_dependency_asks_for() {
    let p = app("spdlog = \"1\"\n", "");
    p.fracht("tree").assert().success().stdout_has("    └── fmt 10.2.1 (default)");
    let locked = p.read("Fracht.lock");
    let gcc = p.install(fakecc::gcc("13.2.0"));

    my_fmt(&p, "10.9.0");
    p.write(
        "Fracht.toml",
        &format!("{}[patch]\nfmt = {{ path = \"../my-fmt\" }}\n", p.read("Fracht.toml")),
    );
    p.fracht("build --locked")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("Fracht.lock is out of date and `--locked` forbids changing it");
    assert_eq!(p.read("Fracht.lock"), locked);
    p.fracht("tree")
        .assert()
        .success()
        .stdout_has("    └── fmt 10.9.0 ([..]my-fmt) [patched]")
        .stderr_lacks("warning");
    let lock = p.read("Fracht.lock");
    assert!(lock.contains("[[package]]\nname = \"fmt\"\nversion = \"10.9.0\"\n\n"), "{lock}");
    p.fracht("update").assert().success();
    p.fracht("build --locked").toolchain(&gcc).assert().success();
    let compiled = gcc
        .invocations()
        .into_iter()
        .any(|call| call.args.iter().any(|arg| arg.ends_with("my-fmt/src/fmt.cpp")));
    assert!(compiled, "the patched copy was not compiled");
}

#[test]
fn a_patch_whose_version_does_not_fit_names_who_asks_for_what() {
    let p = app("spdlog = \"1\"\n", "[patch]\nfmt = { path = \"../my-fmt\" }\n");
    my_fmt(&p, "11.0.2");
    p.fracht("build").assert().failure().stderr_has(
        "error: the patch for `fmt` is 11.0.2, but\n  \
         `spdlog 1.12.0` asks for fmt >=9, <11\n  \
         add fmt = \"11.0.2\" under [override] to force it",
    );
    assert!(!p.root().join("Fracht.lock").exists());

    p.write("Fracht.toml", &format!("{}[override]\nfmt = \"11.0.2\"\n", p.read("Fracht.toml")));
    p.fracht("tree")
        .assert()
        .success()
        .stdout_has("    └── fmt 11.0.2 ([..]my-fmt) [patched] [overridden]");

    p.write("Fracht.toml", &p.read("Fracht.toml").replace("fmt = \"11.0.2\"", "fmt = \"^12\""));
    p.fracht("tree").assert().failure().stderr_has(
        "error: the patch for `fmt` is 11.0.2, but\n  [override] asks for fmt ^12\n  \
         change fmt under [override] to \"11.0.2\" to use the patch",
    );
}

#[test]
fn a_bare_version_under_patch_points_to_override() {
    let p = app("spdlog = \"1\"\n", "[patch]\nfmt = \"11.0.2\"\n");
    p.fracht("tree")
        .assert()
        .failure()
        .stderr_has("[patch] names where a package comes from, but this entry is only the version requirement \"11.0.2\"")
        .stderr_has("to replace every requirement on the package, put it under [override]");

    p.write(
        "Fracht.toml",
        &p.read("Fracht.toml")
            .replace("fmt = \"11.0.2\"", "fmt = { path = \"../my-fmt\", features = [\"x\"] }"),
    );
    p.fracht("tree").assert().failure().stderr_has(
        "`features` has no meaning under [patch]: the packages that depend on it choose its features",
    );
}

#[test]
fn an_entry_that_names_no_package_of_the_graph_is_reported() {
    let p = app(
        "spdlog = \"1\"\n",
        "[patch]\nzlib = { path = \"../zlib\" }\n[override]\nnope = \"1\"\n",
    );
    p.write(
        "../zlib/Fracht.toml",
        "[package]\nname = \"zlib\"\nversion = \"1.3.1\"\ncxx-std = \"11\"\n",
    );
    p.fracht("tree")
        .assert()
        .success()
        .stderr_has(
            "warning: `zlib` under [patch] was not used: no package of the graph depends on `zlib`\n  \
             correct the name, or remove it from [patch]",
        )
        .stderr_has("warning: `nope` under [override] was not used")
        .stdout_lacks("zlib");
}

#[test]
fn a_dependency_s_own_patch_and_override_are_ignored() {
    let manifest = format!("{APP}[dependencies]\nspdlog = \"1\"\n");
    let p = program(project(), "", &manifest).build();
    registry()
        .package("fmt", "10.2.1")
        .package("spdlog", "1.12.0")
        .dep("fmt", "10")
        .manifest_tables(
            "[patch]\nfmt = { path = \"/nowhere/fmt\" }\n[override]\nfmt = \"=9.0.0\"\n",
        )
        .publish(&p);
    p.fracht("tree")
        .assert()
        .success()
        .stdout_has("    └── fmt 10.2.1 (default)")
        .stdout_lacks("[patched]")
        .stderr_lacks("warning");
}

#[test]
fn a_member_s_tables_are_refused_and_the_top_s_apply() {
    let member = format!("{APP}[dependencies]\nspdlog = \"1\"\n");
    let with_patch = format!("{member}[patch]\nfmt = {{ path = \"../../my-fmt\" }}\n");
    let top = project().file("Fracht.toml", "[workspace]\nmembers = [\"app\"]\n");
    let p = program(top, "app/", &with_patch).build();
    registry().package("fmt", "10.2.1").package("spdlog", "1.12.0").dep("fmt", "10").publish(&p);
    my_fmt(&p, "10.9.0");
    p.fracht("tree").assert().failure().stderr_has(
        "error: [patch] of member `app` is not read: in a workspace only the Fracht.toml at its top has [patch]\n  \
         move it to [..]Fracht.toml, where it applies to every member",
    );

    p.write("app/Fracht.toml", &member);
    p.write(
        "Fracht.toml",
        "[workspace]\nmembers = [\"app\"]\n\n[patch]\nfmt = { path = \"../my-fmt\" }\n",
    );
    p.fracht("tree").assert().success().stdout_has("    └── fmt 10.9.0 ([..]my-fmt) [patched]");
}

#[test]
fn a_git_patch_is_locked_vendored_and_used_offline() {
    if machine::git().is_none() {
        return;
    }
    let p = app("spdlog = \"1\"\nzlib = \"1.3\"\n", "");
    registry()
        .package("fmt", "10.2.1")
        .package("spdlog", "1.12.0")
        .dep("fmt", ">=9, <11")
        .package("zlib", "1.3.0")
        .publish(&p);
    let git = |args: &str| {
        p.command("/usr/bin/git")
            .args("-c user.name=t -c user.email=t@example.invalid -C ../zlib-fix")
            .args(args)
    };
    p.write(
        "../zlib-fix/Fracht.toml",
        "[package]\nname = \"zlib\"\nversion = \"1.3.1\"\ncxx-std = \"11\"\n",
    );
    p.write("../zlib-fix/include/zlib/zlib.hpp", "#pragma once\n");
    p.write("../zlib-fix/src/zlib.cpp", "int fixed;\n");
    for command in ["init --quiet", "add .", "commit --quiet -m fix", "tag v1.3.1-fix"] {
        git(command).assert().success();
    }
    let repository = p.root().with_file_name("zlib-fix");
    let line = format!("zlib = {{ git = \"{}\", tag = \"v1.3.1-fix\" }}", repository.display());
    p.write("Fracht.toml", &format!("{}[patch]\n{line}\n", p.read("Fracht.toml")));

    p.fracht("tree").assert().success().stdout_has("└── zlib 1.3.1 ([..]zlib-fix#[..]) [patched]");
    let lock = p.read("Fracht.lock");
    let source = format!("source = \"git+{}?tag=v1.3.1-fix#", repository.display());
    assert!(lock.contains(&source), "{lock}");

    p.fracht("vendor").assert().success().stderr_has("Vendored zlib 1.3.1");
    p.wipe_home();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build --offline --locked").toolchain(&gcc).assert().success();
    p.fracht("tree --offline").assert().success().stdout_has("└── zlib 1.3.1 (vendor) [patched]");
}

#[test]
fn a_patch_can_take_a_package_from_another_registry() {
    let p =
        app("spdlog = \"1\"\n", "[patch]\nfmt = { version = \"10.5\", registry = \"company\" }\n");
    registry().package("fmt", "10.5.0").package("fmt", "10.6.0").publish_as(&p, "company");
    p.fracht("tree").assert().success().stdout_has("    └── fmt 10.6.0 (company) [patched]");
    assert!(p.read("Fracht.lock").contains("version = \"10.6.0\"\nsource = \"company\""));

    p.write("Fracht.toml", &p.read("Fracht.toml").replace("\"10.5\"", "\"=10.5.0\""));
    p.fracht("tree").assert().success().stdout_has("    └── fmt 10.5.0 (company) [patched]");
}
