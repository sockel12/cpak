//! Recipes whose `[source]` lists patches: unified diffs that fracht applies
//! itself to the downloaded code before it builds it.

use std::fs;

use fracht_core::archive::{self, Entry};
use fracht_core::checksum::Sha256;
use fracht_testkit::{Project, fakecc, package, project, registry};

const APP: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                   [dependencies]\ntiny = { path = \"../tiny\" }\n";
const TINY_C: &str = "#include \"tiny.h\"\nint tiny(void) { return 1; }\n";
const RETURN_2: &str = "diff --git a/src/tiny.c b/src/tiny.c\n\
    index 1111111..2222222 100644\n\
    --- a/src/tiny.c\n\
    +++ b/src/tiny.c\n\
    @@ -1,2 +1,2 @@\n \
    #include \"tiny.h\"\n\
    -int tiny(void) { return 1; }\n\
    +int tiny(void) { return 2; }\n";
const RETURN_3: &str = "--- a/src/tiny.c\n\
    +++ b/src/tiny.c\n\
    @@ -2 +2 @@\n\
    -int tiny(void) { return 2; }\n\
    +int tiny(void) { return 3; }\n";

fn tarball(files: &[(&str, &str)]) -> Vec<u8> {
    let entries: Vec<Entry> = files
        .iter()
        .map(|(path, contents)| Entry {
            path: format!("tiny-1.0/{path}"),
            contents: contents.as_bytes().to_vec(),
            executable: false,
        })
        .collect();
    archive::pack(&entries).unwrap_or_default()
}

/// Writes the upstream archive next to the project and returns its `[source]` table
/// without `patches`.
fn served(p: &Project, files: &[(&str, &str)]) -> String {
    let bytes = tarball(files);
    p.write_bytes("../tiny-1.0.tar.gz", &bytes);
    let path = p.root().with_file_name("tiny-1.0.tar.gz");
    format!("[source]\nurl = \"file://{}\"\nsha256 = \"{}\"\n", path.display(), Sha256::of(&bytes))
}

fn upstream_files() -> Vec<(&'static str, &'static str)> {
    vec![("tiny.h", "int tiny(void);\n"), ("src/tiny.c", TINY_C), ("src/old.c", "int old;\n")]
}

fn native_recipe(source: &str, patches: &[&str]) -> String {
    let listed: Vec<String> = patches.iter().map(|patch| format!("\"{patch}\"")).collect();
    format!(
        "[package]\nname = \"tiny\"\nversion = \"1.0.0\"\nc-std = \"99\"\n\n{source}patches = [{}]\n\n\
         [build]\nsources = [\"src/*.c\"]\ninclude-dirs = [\".\"]\n",
        listed.join(", ")
    )
}

/// An application with the native recipe `tiny` in `../tiny` as a path
/// dependency, its patches written there.
fn app_with_recipe(patches: &[(&str, &str)]) -> Project {
    let p = package("app").file("Fracht.toml", APP).build();
    let source = served(&p, &upstream_files());
    let names: Vec<&str> = patches.iter().map(|(name, _)| *name).collect();
    p.write("../tiny/Fracht.toml", &native_recipe(&source, &names));
    for (name, contents) in patches {
        p.write(format!("../tiny/{name}"), contents);
    }
    p
}

#[test]
fn a_patch_changes_the_code_that_is_compiled() {
    let p = app_with_recipe(&[("patches/0001-return-2.patch", RETURN_2)]);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("Compiling tiny src/tiny.c");
    let compiled = gcc.compilation_of("src/tiny.c").value_of("-c").unwrap().to_owned();
    let tarball = fs::read(p.root().with_file_name("tiny-1.0.tar.gz")).unwrap();
    let unpatched = format!(".fracht/src/upstream/{}/src/tiny.c", Sha256::of(&tarball));
    assert!(compiled.contains(&format!("/.fracht/src/upstream/{}-patched-", Sha256::of(&tarball))));
    assert!(!compiled.ends_with(&unpatched), "{compiled}");
    assert_eq!(fs::read_to_string(&compiled).unwrap(), TINY_C.replace("return 1", "return 2"));
}

#[test]
fn patches_apply_in_order_and_a_later_one_sees_the_earlier() {
    let p = app_with_recipe(&[("patches/1.patch", RETURN_2), ("patches/2.patch", RETURN_3)]);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    let compiled = gcc.compilation_of("src/tiny.c").value_of("-c").unwrap().to_owned();
    assert_eq!(fs::read_to_string(&compiled).unwrap(), TINY_C.replace("return 1", "return 3"));

    let source = served(&p, &upstream_files());
    p.write(
        "../tiny/Fracht.toml",
        &native_recipe(&source, &["patches/2.patch", "patches/1.patch"]),
    );
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has(
            "error: the source of `tiny`: patch `patches/2.patch` does not apply to `src/tiny.c`: \
             hunk 1, `@@ -2 +2 @@`, differs at line 2",
        )
        .stderr_has("  expected: \"int tiny(void) { return 2; }\\n\"")
        .stderr_has("  found:    \"int tiny(void) { return 1; }\\n\"")
        .stderr_has(
            "  fracht applies a hunk only at the line it names, with every context line and every \
             removed line as the patch has them; make the patch against the code that [source] \
             names, with the patches before it applied",
        );
}

#[test]
fn a_patch_creates_and_deletes_files() {
    let patch = "diff --git a/src/extra.c b/src/extra.c\nnew file mode 100644\nindex 0000000..3333333\n\
                 --- /dev/null\n+++ b/src/extra.c\n@@ -0,0 +1 @@\n+int extra;\n\
                 diff --git a/src/old.c b/src/old.c\ndeleted file mode 100644\nindex 4444444..0000000\n\
                 --- a/src/old.c\n+++ /dev/null\n@@ -1 +0,0 @@\n-int old;\n";
    let p = app_with_recipe(&[("files.patch", patch)]);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling tiny src/extra.c")
        .stderr_has("Compiling tiny src/tiny.c")
        .stderr_lacks("src/old.c");
}

#[test]
fn a_missing_patch_file_is_an_error() {
    let p = app_with_recipe(&[]);
    let source = served(&p, &upstream_files());
    p.write("../tiny/Fracht.toml", &native_recipe(&source, &["patches/gone.patch"]));
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has(
            "error: the source of `tiny`: patch `patches/gone.patch`, which `patches` under [source] \
             lists, is not in [..]/tiny",
        )
        .stderr_has("  add the file to the recipe, or remove it from `patches`");
    assert!(gcc.compilations().is_empty());
}

#[test]
fn a_patch_may_not_leave_the_source() {
    let evil = "--- a/../escape.c\n+++ b/../escape.c\n@@ -0,0 +1 @@\n+int escape;\n";
    let p = app_with_recipe(&[("evil.patch", evil)]);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().failure().stderr_has(
        "error: the source of `tiny`: patch `evil.patch`, line 1: the file name `a/../escape.c` holds `.` or `..`",
    );
    assert!(!p.home().join(".fracht/src/escape.c").exists());

    let source = served(&p, &upstream_files());
    p.write("../tiny/Fracht.toml", &native_recipe(&source, &["../outside.patch"]));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("`../outside.patch` leaves the package through `..`");
}

#[cfg(unix)]
#[test]
fn a_patch_file_that_links_out_of_the_recipe_is_refused() {
    let p = app_with_recipe(&[]);
    p.write("../outside.patch", RETURN_2);
    fs::create_dir_all(p.root().with_file_name("tiny").join("patches")).unwrap();
    std::os::unix::fs::symlink(
        p.root().with_file_name("outside.patch"),
        p.root().with_file_name("tiny").join("patches/link.patch"),
    )
    .unwrap();
    let source = served(&p, &upstream_files());
    p.write("../tiny/Fracht.toml", &native_recipe(&source, &["patches/link.patch"]));
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().failure().stderr_has(
        "error: the source of `tiny`: patch `patches/link.patch`, which `patches` under [source] lists, \
         leads to [..]/outside.patch, outside the recipe in [..]/tiny",
    );
}

#[test]
fn changing_a_patch_rebuilds_the_recipe_and_relinks_its_users() {
    let p = app_with_recipe(&[("fix.patch", RETURN_2)]);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success().stderr_has("Linking app");
    let first = gcc.compilation_of("src/tiny.c").value_of("-c").unwrap().to_owned();

    gcc.clear_invocations();
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_lacks("Compiling")
        .stderr_lacks("Linking");
    assert!(gcc.compilations().is_empty());

    p.write("../tiny/fix.patch", &RETURN_2.replace("return 2", "return 4"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling tiny src/tiny.c")
        .stderr_has("Linking app");
    let second = gcc.compilation_of("src/tiny.c").value_of("-c").unwrap().to_owned();
    assert_ne!(first, second);
    assert_eq!(fs::read_to_string(&second).unwrap(), TINY_C.replace("return 1", "return 4"));
    assert_eq!(
        fs::read_to_string(&first).unwrap(),
        TINY_C.replace("return 1", "return 2"),
        "never changed in place"
    );

    gcc.clear_invocations();
    let source = served(&p, &upstream_files());
    p.write("../tiny/Fracht.toml", &native_recipe(&source, &[]));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling tiny src/tiny.c")
        .stderr_has("Linking app");
    let unpatched = gcc.compilation_of("src/tiny.c").value_of("-c").unwrap().to_owned();
    assert_eq!(fs::read_to_string(&unpatched).unwrap(), TINY_C);
}

const GREET_LISTS: &str =
    "project(greet CXX)\n# installs: lib/libgreet.a\n# installs: include/greet/greet.h\n";

fn cmake_recipe(p: &Project, patch: &str) {
    let bytes =
        tarball(&[("CMakeLists.txt", GREET_LISTS), ("greet.cpp", "int greet() { return 1; }\n")]);
    p.write_bytes("../tiny-1.0.tar.gz", &bytes);
    let path = p.root().with_file_name("tiny-1.0.tar.gz");
    let recipe = format!(
        "[package]\nname = \"tiny\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n\
         [source]\nurl = \"file://{}\"\nsha256 = \"{}\"\npatches = [\"cmake.patch\"]\n\n\
         [build]\nsystem = \"cmake\"\n\n[exports]\nlibs = [\"greet\"]\n",
        path.display(),
        Sha256::of(&bytes)
    );
    p.write("../tiny/Fracht.toml", &recipe);
    p.write("../tiny/cmake.patch", patch);
}

fn installs_patch(header: &str) -> String {
    format!(
        "diff --git a/CMakeLists.txt b/CMakeLists.txt\n--- a/CMakeLists.txt\n+++ b/CMakeLists.txt\n\
         @@ -3 +3,2 @@\n # installs: include/greet/greet.h\n+# installs: include/greet/{header}\n"
    )
}

#[test]
fn a_cmake_recipe_is_configured_from_the_patched_tree_and_again_when_the_patch_changes() {
    let p = package("app").file("Fracht.toml", APP).build();
    cmake_recipe(&p, &installs_patch("patched.h"));
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let cmake = p.install_cmake(fakecc::cmake("3.28.1"));
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .success()
        .stderr_has("Configuring tiny")
        .stderr_has("Building tiny");
    let source_dir = cmake.configurations()[0].args[0].clone();
    assert!(
        source_dir.contains("/.fracht/src/upstream/") && source_dir.contains("-patched-"),
        "{source_dir}"
    );
    let prefix = p.root().join("build/dev/cmake/tiny/prefix");
    assert!(prefix.join("include/greet/patched.h").is_file());

    cmake.clear_invocations();
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .success()
        .stderr_lacks("Configuring")
        .stderr_lacks("Building tiny");

    p.write("../tiny/cmake.patch", &installs_patch("other.h"));
    p.fracht("build")
        .toolchain(&gcc)
        .cmake(&cmake)
        .assert()
        .success()
        .stderr_has("Configuring tiny")
        .stderr_has("Building tiny");
    assert_ne!(cmake.configurations()[0].args[0], source_dir);
    assert!(prefix.join("include/greet/other.h").is_file());
    assert!(!prefix.join("include/greet/patched.h").exists(), "a new configuration starts afresh");
}

#[test]
fn package_includes_the_patches_and_a_published_recipe_applies_them() {
    let recipe = project().build();
    let source = served(&recipe, &upstream_files());
    recipe.write("Fracht.toml", &native_recipe(&source, &["patches/0001-return-2.patch"]));
    recipe.write("patches/0001-return-2.patch", RETURN_2);
    recipe.write("notes.txt", "not part of the package\n");
    recipe
        .fracht("package --list")
        .assert()
        .success()
        .stdout_has("Fracht.toml")
        .stdout_has("patches/0001-return-2.patch")
        .stdout_lacks("notes.txt");

    fs::remove_file(recipe.root().join("patches/0001-return-2.patch")).unwrap();
    recipe.fracht("package").assert().failure().stderr_has(
        "error: patch `patches/0001-return-2.patch`, which `patches` under [source] lists, is not in [..]",
    );
    recipe.write("patches/0001-return-2.patch", "not a patch\n");
    recipe.fracht("package").assert().failure().stderr_has(
        "error: patch `patches/0001-return-2.patch` changes no file: it has no `diff --git` line",
    );
    recipe.write("patches/0001-return-2.patch", RETURN_2);

    let reg = registry().package("unrelated", "1.0.0").publish(&recipe);
    recipe
        .fracht("publish")
        .assert()
        .success()
        .stderr_has("Published tiny 1.0.0 to registry `default`");
    let user =
        package("app").file("Fracht.toml", &APP.replace("{ path = \"../tiny\" }", "\"1\"")).build();
    let settings = format!("[registries.default]\nindex = \"{}\"\n", reg.dir().display());
    user.write_home("config.toml", &settings);
    let gcc = user.install(fakecc::gcc("13.2.0"));
    user.fracht("build").toolchain(&gcc).assert().success().stderr_has("Compiling tiny src/tiny.c");
    let compiled = gcc.compilation_of("src/tiny.c").value_of("-c").unwrap().to_owned();
    assert_eq!(fs::read_to_string(&compiled).unwrap(), TINY_C.replace("return 1", "return 2"));
}

#[test]
fn a_vendored_recipe_keeps_its_patched_code_and_builds_offline() {
    let p =
        package("app").file("Fracht.toml", &APP.replace("{ path = \"../tiny\" }", "\"1\"")).build();
    let source = served(&p, &upstream_files());
    registry()
        .package("tiny", "1.0.0")
        .c_std("99")
        .file("patches/fix.patch", RETURN_2)
        .manifest_tables(&format!(
            "\n{source}patches = [\"patches/fix.patch\"]\n\n[build]\nsources = [\"src/*.c\"]\ninclude-dirs = [\".\"]\n"
        ))
        .publish(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    p.fracht("vendor").assert().success().stderr_has("Vendored tiny 1.0.0");
    let vendored = p.root().join("vendor/tiny-1.0.0");
    assert!(vendored.join("patches/fix.patch").is_file());
    let patched = TINY_C.replace("return 1", "return 2");
    assert_eq!(fs::read_to_string(vendored.join("upstream/src/tiny.c")).unwrap(), patched);

    fs::remove_file(p.root().with_file_name("tiny-1.0.tar.gz")).unwrap();
    p.wipe_home();
    gcc.clear_invocations();
    p.fracht("build --offline --locked").toolchain(&gcc).assert().success();
    let compiled = gcc.compilation_of("src/tiny.c").value_of("-c").unwrap().to_owned();
    assert!(compiled.contains("/vendor/tiny-1.0.0/upstream/"), "{compiled}");
    assert_eq!(fs::read_to_string(&compiled).unwrap(), patched, "applied once, not again");
}
