//! Where dependencies come from, and how `Fracht.lock` follows them.

use fracht_testkit::{
    Project, ProjectBuilder, RegistryBuilder, fakecc, machine, package, registry,
};

fn app(dependencies: &str) -> ProjectBuilder {
    let manifest = format!(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n[dependencies]\n{dependencies}"
    );
    package("app").file("Fracht.toml", &manifest)
}

/// A public `default` registry with a foreign `secretlib` and two packages
/// that use it, next to a `company` registry with the real one.
fn public_and_company(p: &Project) {
    registry()
        .package("secretlib", "1.9.0")
        .package("aaa-pub", "1.0.0")
        .dep("secretlib", "1")
        .package("zzz-pub", "1.0.0")
        .dep("secretlib", "1")
        .package("named-pub", "1.0.0")
        .dep_from("secretlib", "1", "company")
        .publish(p);
    company().publish_as(p, "company");
}

fn company() -> RegistryBuilder {
    registry()
        .package("secretlib", "1.0.0")
        .package("internal", "1.0.0")
        .dep("secretlib", "1")
        .package("internal", "1.1.0")
        .dep_from("secretlib", "1", "company")
}

#[test]
fn one_name_from_two_registries_is_refused_whatever_the_order() {
    for public in ["aaa-pub", "zzz-pub"] {
        let p = app(&format!(
            "internal = {{ version = \"=1.0.0\", registry = \"company\" }}\n{public} = \"1\"\n"
        ))
        .build();
        public_and_company(&p);
        p.fracht("tree")
            .assert()
            .failure()
            .stderr_has(&format!(
                "error: `secretlib` is wanted from two registries: from `company` by internal 1.0.0, and from `default` by {public} 1.0.0"
            ))
            .stderr_has("  to choose, give `secretlib` a registry in Fracht.toml: secretlib = { version = \"...\", registry = \"company\" }");
        assert!(!p.root().join("Fracht.lock").exists());
    }
}

#[test]
fn registry_named_in_an_index_line_is_never_replaced() {
    let p =
        app("internal = { version = \"1.1\", registry = \"company\" }\naaa-pub = \"1\"\n").build();
    public_and_company(&p);
    p.fracht("tree")
        .assert()
        .failure()
        .stderr_has("error: `secretlib` is wanted from two registries: from `company` by internal 1.1.0, and from `default` by aaa-pub 1.0.0");

    let p = app("named-pub = \"1\"\nzzz-pub = \"1\"\n").build();
    public_and_company(&p);
    p.fracht("tree").assert().failure().stderr_has(
        "error: `secretlib` is wanted from two registries: from `company` by named-pub 1.0.0, and from `default` by zzz-pub 1.0.0",
    );

    let p = app("named-pub = \"1\"\n").build();
    public_and_company(&p);
    p.fracht("tree").assert().success().stdout_has("└── secretlib 1.0.0 (company)");
}

#[test]
fn root_manifest_settles_which_registry_a_name_comes_from() {
    let p = app("internal = { version = \"=1.0.0\", registry = \"company\" }\naaa-pub = \"1\"\n\
         secretlib = { version = \"1\", registry = \"company\" }\n")
    .build();
    public_and_company(&p);
    let tree = p.fracht("tree").assert().success();
    assert!(
        tree.stdout().contains("── aaa-pub 1.0.0 (default)\n│   └── secretlib 1.0.0 (company)")
    );
    assert!(
        tree.stdout().contains("── internal 1.0.0 (company)\n│   └── secretlib 1.0.0 (company)")
    );
    assert!(
        p.read("Fracht.lock")
            .contains("name = \"secretlib\"\nversion = \"1.0.0\"\nsource = \"company\"")
    );

    // An index line that names its registry is not overridden, not even by the root.
    let p =
        app("named-pub = \"1\"\nsecretlib = { version = \"1\", registry = \"default\" }\n").build();
    public_and_company(&p);
    p.fracht("tree")
        .assert()
        .failure()
        .stderr_has("error: `secretlib` is wanted from two registries: from `default` by app, and from `company` by named-pub 1.0.0")
        .stderr_has("  both name their registry, so neither gives way; [..]");
}

#[test]
fn one_name_from_one_registry_reached_twice_is_fine() {
    let p = app("aaa-pub = \"1\"\nzzz-pub = \"1\"\n").build();
    public_and_company(&p);
    let tree = p.fracht("tree").assert().success();
    assert!(
        tree.stdout().contains("── aaa-pub 1.0.0 (default)\n│   └── secretlib 1.9.0 (default)")
    );
    assert!(
        tree.stdout().contains("└── zzz-pub 1.0.0 (default)\n    └── secretlib 1.9.0 (default)")
    );

    let p = app("internal = { version = \"=1.0.0\", registry = \"company\" }\n").build();
    public_and_company(&p);
    p.fracht("tree").assert().success().stdout_has("└── secretlib 1.0.0 (company)");
}
#[test]
fn publishing_to_a_second_registry_names_where_dependencies_come_from() {
    let lib = package("mylib").build();
    let public = registry().package("zlib", "1.3.1").publish(&lib);
    let company = company().publish_as(&lib, "company");
    let manifest = lib.read("Fracht.toml")
        + "\n[dependencies]\nzlib = \"1.3\"\nsecretlib = { version = \"1\", registry = \"company\" }\n";
    lib.write("Fracht.toml", &manifest);
    lib.fracht("publish --registry company")
        .assert()
        .success()
        .stderr_has("note: the index line names registry `default` for zlib; [..]")
        .stderr_has("Published mylib 0.1.0 to registry `company`");
    let line = std::fs::read_to_string(company.dir().join("my/li/mylib")).unwrap();
    assert!(
        line.contains(r#""deps":[{"name":"secretlib","req":"^1"},{"name":"zlib","req":"^1.3","registry":"default"}]"#),
        "{line}"
    );

    let user = app("mylib = { version = \"0.1\", registry = \"company\" }\n").build();
    user.write_home(
        "config.toml",
        &format!("[registries.company]\nindex = \"{}\"\n", company.dir().display()),
    );
    user.fracht("tree")
        .assert()
        .failure()
        .stderr_has("[..]`zlib` is to come from registry `default`, which is not configured")
        .stderr_has("  the index line of mylib 0.1.0 names it; registry names there are those of the publisher's config.toml")
        .stderr_has("  add [registries.default] with the index the publisher means to config.toml");

    let both = format!(
        "[registries.default]\nindex = \"{}\"\n\n[registries.company]\nindex = \"{}\"\n",
        public.dir().display(),
        company.dir().display()
    );
    user.write_home("config.toml", &both);
    user.fracht("tree")
        .assert()
        .success()
        .stdout_has("── secretlib 1.0.0 (company)")
        .stdout_has("── zlib 1.3.1 (default)");
}

#[test]
fn dependency_cycles_are_refused_by_name() {
    let library = |name: &str, dependency: &str| {
        format!(
            "[package]\nname = \"{name}\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n[dependencies]\n{dependency} = {{ path = \"../{dependency}\" }}\n"
        )
    };
    let p = app("cy1 = { path = \"../cy1\" }\n")
        .file("../cy1/Fracht.toml", &library("cy1", "cy2"))
        .file("../cy2/Fracht.toml", &library("cy2", "cy1"))
        .build();
    for command in ["tree", "build", "fetch"] {
        p.fracht(command)
            .assert()
            .failure()
            .stderr_has("error: the dependencies form a cycle: cy1 → cy2 → cy1")
            .stderr_has("  a package cannot depend on itself, not even through others; remove one of these dependencies");
    }

    let p = app("app = { path = \".\" }\n").build();
    p.fracht("tree")
        .assert()
        .failure()
        .stderr_has("error: `app` depends on itself")
        .stderr_has("  remove `app` from the dependencies in its Fracht.toml");

    let p = package("app")
        .file(
            "Fracht.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n[dev-dependencies]\nhelper = { path = \"../helper\" }\n",
        )
        .file("../helper/Fracht.toml", &library("helper", "app").replace("../app", "../project"))
        .build();
    p.fracht("tree")
        .assert()
        .failure()
        .stderr_has("error: the dependencies form a cycle: app → helper → app");
    assert!(!p.root().join("Fracht.lock").exists());
}

/// A repository `../g` with tags v1.0.0 and v2.0.0 and a branch `dev` at 3.0.0.
fn git_repository(p: &Project) -> Option<impl Fn(&str) + '_> {
    machine::git()?;
    let git = |args: &str| {
        let command = p
            .command("/usr/bin/git")
            .args("-c user.name=t -c user.email=t@example.invalid -C ../g")
            .args(args);
        command.assert().success();
    };
    let manifest = |version: &str| {
        format!("[package]\nname = \"g\"\nversion = \"{version}\"\ncxx-std = \"11\"\n")
    };
    p.write("../g/include/g/g.hpp", "#pragma once\n");
    p.write("../g/Fracht.toml", &manifest("1.0.0"));
    for command in ["init --quiet", "add .", "commit --quiet -m one", "tag v1.0.0"] {
        git(command);
    }
    p.write("../g/Fracht.toml", &manifest("2.0.0"));
    for command in ["commit --quiet -am two", "tag v2.0.0", "checkout --quiet -b dev"] {
        git(command);
    }
    p.write("../g/Fracht.toml", &manifest("3.0.0"));
    git("commit --quiet -am three");
    Some(git)
}

fn locked_source(p: &Project) -> String {
    let lock = p.read("Fracht.lock");
    let line = lock.lines().find(|line| line.starts_with("source = \"git+"));
    line.unwrap_or_default().to_owned()
}

#[test]
fn changed_git_reference_takes_effect_and_locked_names_both() {
    let p = app("").build();
    let Some(_git) = git_repository(&p) else { return };
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let url = p.root().with_file_name("g");
    let set = |reference: &str| {
        p.write(
            "Fracht.toml",
            &format!(
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n[dependencies]\ng = {{ git = \"{}\", {reference} }}\n",
                url.display()
            ),
        );
    };

    set("tag = \"v1.0.0\"");
    p.fracht("tree").assert().success().stdout_has("── g 1.0.0 (");
    let v1 = locked_source(&p);
    assert!(v1.contains("?tag=v1.0.0#"), "{v1}");

    set("tag = \"v2.0.0\"");
    p.fracht("build --locked").assert().failure().stderr_has(
        "error: the git dependency `g` asks for tag `v2.0.0`, but Fracht.lock records tag `v1.0.0`, and `--locked` forbids changing it",
    );
    p.fracht("tree").assert().success().stdout_has("── g 2.0.0 (");
    assert!(locked_source(&p).contains("?tag=v2.0.0#"));

    set("branch = \"dev\"");
    p.fracht("tree").assert().success().stdout_has("── g 3.0.0 (");
    assert!(locked_source(&p).contains("?branch=dev#"));

    // A git source without its reference does not lock the dependency.
    set("tag = \"v1.0.0\"");
    let unreferenced = v1.replace("?tag=v1.0.0", "");
    p.write(
        "Fracht.lock",
        &format!("version = 1\n\n[[package]]\nname = \"g\"\nversion = \"1.0.0\"\n{unreferenced}\n"),
    );
    p.fracht("build --locked --dry-run")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: Fracht.lock is out of date and `--locked` forbids changing it")
        .stderr_has("  run without `--locked` to update it");
    p.fracht("tree").assert().success().stdout_has("── g 1.0.0 (");
    assert_eq!(locked_source(&p), v1);
}

#[test]
fn update_works_and_reports_when_the_lockfile_no_longer_fits() {
    let p = app("").build();
    let Some(git) = git_repository(&p) else { return };
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let url = p.root().with_file_name("g");
    let set = |reference: &str| {
        p.write(
            "Fracht.toml",
            &format!(
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n[dependencies]\ng = {{ git = \"{}\", {reference} }}\n",
                url.display()
            ),
        );
    };
    set("tag = \"v1.0.0\"");
    p.fracht("fetch").assert().success();
    set("tag = \"v2.0.0\", version = \"2\"");
    p.fracht("update g").assert().success().stderr_has("Updating g 1.0.0 -> 2.0.0 ([..] -> [..])");

    set("branch = \"dev\"");
    p.fracht("update").assert().success().stderr_has("Updating g 2.0.0 -> 3.0.0 ([..])");
    let before = locked_source(&p);
    git("commit --quiet --allow-empty -m moved");
    p.fracht("build --dry-run").toolchain(&gcc).assert().success();
    assert_eq!(locked_source(&p), before, "a branch moves only on update");
    let short = |source: &str| source.rsplit('#').next().unwrap_or_default()[..7].to_owned();
    p.fracht("update")
        .assert()
        .success()
        .stderr_has(&format!("Updating g: {} -> {}", short(&before), short(&locked_source(&p))))
        .stderr_lacks("already at the newest version");
    p.fracht("update")
        .assert()
        .success()
        .stderr_has("note: every dependency is already at the newest version");
}

#[test]
fn edited_or_conflicted_lockfile_is_called_what_it_may_be() {
    let p = app("aaa-pub = \"1\"\n").build();
    registry()
        .package("secretlib", "1.9.0")
        .package("secretlib", "1.8.0")
        .package("aaa-pub", "1.0.0")
        .dep("secretlib", "1")
        .publish(&p);
    p.fracht("fetch").assert().success();
    let lock = p.read("Fracht.lock");
    p.write("Fracht.lock", &lock.replace("version = \"1.9.0\"", "version = \"1.8.0\""));
    p.fracht("build --locked")
        .assert()
        .failure()
        .stderr_has("error: secretlib 1.8.0 from registry `default` has the checksum [..], but Fracht.lock records [..]")
        .stderr_has("  either Fracht.lock was edited or merged by hand: `fracht update secretlib` takes the registry's archive")
        .stderr_has("  or the registry now serves different contents under the same version: [..]");

    // The registry's archive is taken also when the edited lockfile names the newest version.
    let checksum = lock.lines().filter(|line| line.starts_with("checksum")).nth(1).unwrap();
    p.write("Fracht.lock", &lock.replace(checksum, &format!("checksum = \"{}\"", "0".repeat(64))));
    p.fracht("fetch").assert().failure().stderr_has("[..]but Fracht.lock records 0000[..]");
    p.fracht("update secretlib").assert().success();
    assert_eq!(p.read("Fracht.lock"), lock);

    let conflicted = lock.replacen("[[package]]", "<<<<<<< HEAD\n[[package]]", 1);
    p.write("Fracht.lock", &conflicted);
    p.fracht("build")
        .assert()
        .failure()
        .stderr_has("error: [..]Fracht.lock: line 4 is a merge conflict marker[..]");
}

/// The commit in the lockfile names a revision and a directory: `HEAD` would
/// not pin anything, and `:/../..` would unpack a tree outside the home.
#[test]
fn a_locked_git_commit_must_be_a_commit_id() {
    let p = app("").build();
    let Some(_git) = git_repository(&p) else { return };
    let url = p.root().with_file_name("g");
    p.write(
        "Fracht.toml",
        &format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
             [dependencies]\ng = {{ git = \"{}\", branch = \"dev\" }}\n",
            url.display()
        ),
    );
    p.fracht("tree").assert().success().stdout_has("── g 3.0.0 (");
    let locked = p.read("Fracht.lock");
    let commit = locked_source(&p).rsplit('#').next().unwrap().trim_end_matches('"').to_owned();
    for wrong in ["HEAD", ":/../../../../escaped", &commit[..12], &commit.to_uppercase()] {
        p.write("Fracht.lock", &locked.replace(&commit, wrong));
        p.fracht("tree")
            .assert()
            .failure()
            .stderr_has("error: [..]Fracht.lock: TOML parse error at line [..]")
            .stderr_has(&format!(
                "the git source records the commit `{wrong}`, which is not a commit id \
                 of 40 or 64 lowercase hexadecimal digits"
            ))
            .stderr_has("  delete the [[package]] entry that holds it; [..]");
    }
    p.write("Fracht.lock", &locked);
    p.fracht("tree").assert().success();
    assert!(!p.home().join("escaped").exists() && !p.root().with_file_name("escaped").exists());
}

/// A registry's name becomes the name of its directories in the home.
#[test]
fn a_registry_name_follows_the_rules_of_package_names() {
    let p = app("lib = { version = \"1\", registry = \"../../escaped\" }\n").build();
    let reg = registry().package("lib", "1.0.0").publish(&p);
    p.fracht("tree")
        .assert()
        .failure()
        .stderr_has("error: [..]/project/Fracht.toml: TOML parse error at line 7, column 35")
        .stderr_has(
            "invalid registry name `../../escaped`: it must start with a lowercase letter from `a` to `z`",
        );

    p.write("Fracht.toml", &p.read("Fracht.toml").replace("../../escaped", "company"));
    let index = format!("index = \"{}\"\n", reg.dir().display());
    for name in ["\"../../escaped\"", "Company"] {
        p.write(".fracht/config.toml", &format!("[registries.{name}]\n{index}"));
        p.fracht("tree")
            .assert()
            .failure()
            .stderr_has(
                "error: [..]/project/.fracht/config.toml: TOML parse error at line 1, column [..]",
            )
            .stderr_has(&format!(
                "invalid registry name `{}`: it must start with a lowercase letter[..]",
                name.trim_matches('"')
            ));
    }
    p.write(".fracht/config.toml", &format!("[registries.company]\n{index}"));
    p.fracht("tree").assert().success().stdout_has("└── lib 1.0.0 (company)");
    assert!(!p.home().join("escaped").exists());
}

/// A dependency's manifest chooses what fracht hands to git: nothing of it
/// may read as an option or name a remote helper that runs a command.
#[test]
fn git_is_given_nothing_it_reads_as_an_option_or_a_command() {
    let p = app("").build();
    let pwned = p.root().with_file_name("PWNED");
    let options = format!("--upload-pack=touch {}", pwned.display());
    let helper = format!("ext::sh -c touch% {}", pwned.display());
    for (dependency, key, value, why) in [
        (
            format!("git = {options:?}, branch = \"main\""),
            "git",
            options.as_str(),
            "which git would read as an option",
        ),
        (
            format!("git = {helper:?}, branch = \"main\""),
            "git",
            helper.as_str(),
            "which names the remote helper `ext` instead of a repository",
        ),
        (
            "git = \"https://example.com/g.git\", branch = \"--help\"".to_owned(),
            "branch",
            "--help",
            "which git would read as an option",
        ),
        (
            "git = \"https://example.com/g.git\", tag = \"-v\"".to_owned(),
            "tag",
            "-v",
            "which git would read as an option",
        ),
        (
            "git = \"https://example.com/g.git\", rev = \"--all\"".to_owned(),
            "rev",
            "--all",
            "which git would read as an option",
        ),
    ] {
        p.write(
            "Fracht.toml",
            &format!(
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                 [dependencies]\ng = {{ {dependency} }}\n"
            ),
        );
        p.fracht("tree")
            .assert()
            .failure()
            .stderr_has("error: [..]/project/Fracht.toml: TOML parse error at line 7, column [..]")
            .stderr_has(&format!("`{key}` is `{value}`, {why}[..]"));
    }
    assert!(!pwned.exists());
}

#[test]
fn lockfile_of_a_newer_format_asks_for_a_newer_fracht() {
    let p = app("").build();
    p.write("Fracht.lock", "version = 2\nresolver = \"new\"\n");
    p.fracht("build").assert().failure().stderr_has(
        "error: [..]Fracht.lock: it has format version 2, which this version of fracht does not \
         know; upgrade fracht",
    );
}
