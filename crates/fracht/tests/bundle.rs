//! `fracht bundle`, `[[bundle.copy]]`, `[bundle.env]` and `[run.env]`: the
//! programs are linked a second time to find their shared libraries beside
//! themselves, and packages declare what else a program needs at run time.

use fracht_testkit::fakecc::{self, Invocation, SHOWN_VARIABLES, Toolchain};
use fracht_testkit::{Cmd, Project, elf, machine, project};

const PACKAGE: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n";

fn joined(call: &Invocation) -> String {
    call.args.join(" ")
}

fn app(tables: &str) -> Project {
    project()
        .file("Fracht.toml", &format!("{PACKAGE}{tables}"))
        .file("include/app/app.hpp", "#pragma once\n")
        .file("src/app.cpp", "#include \"app/app.hpp\"\n")
        .file("src/main.cpp", "int main() {}\n")
        .file("tests/app_test.cpp", "int main() {}\n")
        .build()
}

/// The directory of the machine's libraries in the sandbox: `sys/` beside the project.
fn sys(p: &Project) -> String {
    p.root().with_file_name("sys").display().to_string()
}

/// `png` needs `z` and `deep`, which only its own run path finds; `z`
/// needs the C library. Each is a shared library in a directory of its own.
fn install_libraries(p: &Project) {
    let sys = sys(p);
    p.write(
        "../sys/pc/png.pc",
        "prefix=${pcfiledir}/../png\nName: png\nVersion: 1.6.43\n\
         Libs: -L${prefix}/lib -lpng\nRequires: zlib\n",
    );
    p.write(
        "../sys/pc/zlib.pc",
        "prefix=${pcfiledir}/../z\nName: zlib\nVersion: 1.3.1\nLibs: -L${prefix}/lib -lz\n",
    );
    let png = elf::shared_library(
        "libpng16.so.16",
        &["libz.so.1", "libdeep.so.3"],
        Some(&format!("{sys}/elsewhere:$ORIGIN/../../deep")),
    );
    let z = elf::shared_library("libz.so.1", &["libc.so.6"], None);
    for (file, bytes) in [
        ("png/lib/libpng.so", &png),
        ("png/lib/libpng16.so.16", &png),
        ("z/lib/libz.so", &z),
        ("z/lib/libz.so.1", &z),
        ("deep/libdeep.so.3", &elf::shared_library("libdeep.so.3", &[], None)),
    ] {
        p.write_bytes(format!("../sys/{file}"), bytes);
    }
}

fn isolated(p: &Project, command: &str, gcc: &Toolchain) -> Cmd {
    p.fracht(command)
        .toolchain(gcc)
        .env("PKG_CONFIG_PATH", format!("{}/pc", sys(p)))
        .env("PKG_CONFIG_LIBDIR", "")
}

/// The files below `dir`, relative to it, sorted.
fn files(dir: &std::path::Path) -> Vec<String> {
    fn walk(dir: &std::path::Path, prefix: &str, found: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            if entry.path().is_dir() {
                walk(&entry.path(), &format!("{name}/"), found);
            } else {
                found.push(name);
            }
        }
    }
    let mut found = Vec::new();
    walk(dir, "", &mut found);
    found.sort();
    found
}

fn run_path(path: &std::path::Path) -> Vec<String> {
    let bytes = std::fs::read(path).unwrap_or_default();
    fracht_core::elf::read(&bytes).map(|dynamic| dynamic.runpath).unwrap_or_default()
}

#[test]
fn programs_are_linked_again_with_every_library_they_load_beside_them() {
    let p = app("[system-dependencies]\npng = \"1\"\n");
    install_libraries(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    gcc.link_elf();
    p.write("build/dev/bundle/stale", "from an earlier bundle");

    isolated(&p, "bundle", &gcc)
        .assert()
        .success()
        .stderr_has("     Linking app for the bundle")
        .stderr_has("     Bundled build/dev/bundle: 1 program, 3 shared libraries")
        .stderr_has(
            "note: the bundle leaves these libraries to the machine it runs on: libc.so.6\n  \
             they belong to the system; build the bundle on the oldest system it must run on, \
             since a program built against a newer glibc does not start on an older one",
        )
        .stderr_lacks("`fracht run` gives");

    let sys = sys(&p);
    let (png, z) = (format!("{sys}/pc/../png/lib"), format!("{sys}/pc/../z/lib"));
    let out = p.root().join("build/dev");
    let link = joined(&gcc.link_of("bundle-bin/app"));
    let expected = format!(
        "-lpng -lz -Wl,-rpath,$ORIGIN/../lib -Wl,-rpath-link,{png} -Wl,-rpath-link,{z} \
         -Wl,--no-as-needed {png}/libpng16.so.16 {z}/libz.so.1 {png}/../../deep/libdeep.so.3 \
         -o {}",
        out.join("bundle-bin/app").display()
    );
    assert!(link.ends_with(&expected), "{link}");
    let build_link = joined(&gcc.link_of("bin/app"));
    assert!(build_link.contains(&format!("-Wl,-rpath,{png} -Wl,-rpath,{z} -o")), "{build_link}");
    assert_eq!(
        run_path(&out.join("bin/app")),
        [png.clone(), z.clone()],
        "the build's own program stays"
    );

    let bundle = out.join("bundle");
    assert_eq!(
        files(&bundle),
        ["bin/app", "lib/libdeep.so.3", "lib/libpng16.so.16", "lib/libz.so.1"],
        "written anew, without a start script"
    );
    assert_eq!(run_path(&bundle.join("bin/app")), ["$ORIGIN/../lib"]);
    let bundled = fracht_core::elf::read(&std::fs::read(bundle.join("bin/app")).unwrap()).unwrap();
    assert_eq!(bundled.needed, ["libpng16.so.16", "libz.so.1", "libdeep.so.3"]);

    gcc.clear_invocations();
    std::fs::write(bundle.join("lib/libz.so.1"), "changed").unwrap();
    isolated(&p, "bundle", &gcc).assert().success().stderr_lacks("Linking");
    let links = gcc.invocations().into_iter().filter(|call| call.value_of("-o").is_some());
    assert_eq!(links.count(), 0, "both links are up to date");
    assert_eq!(
        std::fs::read(bundle.join("lib/libz.so.1")).unwrap(),
        elf::shared_library("libz.so.1", &["libc.so.6"], None)
    );
}

#[test]
fn the_bundled_program_has_what_generate_steps_wrote_before_it_was_linked_again() {
    let p = app("[system-dependencies]\npng = \"1\"\n\n\
         [[generate]]\nname = \"moc\"\ntool = \"moc\"\nfor-each = \"include/**/*.hpp\"\n\
         containing = [\"Q_OBJECT\"]\nargs = [\"${input}\", \"-o\", \"${output}\"]\n\
         outputs = [\"moc_${stem}.cpp\"]\n");
    p.write("include/app/window.hpp", "#pragma once\nclass Window { Q_OBJECT };\n");
    install_libraries(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    gcc.link_elf();
    let moc = p.install_generator(fakecc::generator("moc"));
    let bundle = |p: &Project| isolated(p, "bundle", &gcc).generators(&[&moc]);

    bundle(&p)
        .assert()
        .success()
        .stderr_has("  Generating app moc include/app/window.hpp")
        .stderr_has("   Compiling app generated/moc/include/app/moc_window.cpp")
        .stderr_has("     Linking app for the bundle")
        .stderr_has("     Bundled build/dev/bundle: 1 program, 3 shared libraries");
    let out = p.root().join("build/dev");
    let object = out.join("obj/app/generated/moc/include/app/moc_window.cpp.o");
    let archive = gcc.invocations().into_iter().find(|call| call.has("rcs")).unwrap();
    assert!(archive.has(&object.display().to_string()), "{}", joined(&archive));
    let library = out.join("lib/libapp.a").display().to_string();
    let relink = gcc.link_of("bundle-bin/app");
    assert!(relink.has(&library), "{}", joined(&relink));
    assert!(files(&out.join("bundle")).contains(&"bin/app".to_owned()));

    gcc.clear_invocations();
    moc.clear_invocations();
    p.write("include/app/dialog.hpp", "#pragma once\nclass Dialog { Q_OBJECT };\n");
    bundle(&p)
        .assert()
        .success()
        .stderr_has("  Generating app moc include/app/dialog.hpp")
        .stderr_lacks("Generating app moc include/app/window.hpp")
        .stderr_has("     Linking app for the bundle");
    let archive = gcc.invocations().into_iter().find(|call| call.has("rcs")).unwrap();
    let dialog = out.join("obj/app/generated/moc/include/app/moc_dialog.cpp.o");
    assert!(archive.has(&dialog.display().to_string()), "{}", joined(&archive));
    let generated = std::fs::metadata(out.join("generated/app/moc/include/app/moc_dialog.cpp"))
        .and_then(|file| file.modified())
        .unwrap();
    let linked =
        std::fs::metadata(out.join("bundle/bin/app")).and_then(|file| file.modified()).unwrap();
    assert!(generated <= linked, "the step ran before the bundle's link");
}

#[test]
fn a_static_program_is_bundled_alone() {
    let p = app("[system-dependencies]\npng = \"1\"\n\n[profile.release]\nlink = \"static\"\n");
    install_libraries(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    gcc.link_elf();
    isolated(&p, "bundle --release", &gcc)
        .assert()
        .success()
        .stderr_has("Bundled build/release/bundle: 1 program, 0 shared libraries")
        .stderr_lacks("for the bundle")
        .stderr_lacks("note:");
    assert_eq!(files(&p.root().join("build/release/bundle")), ["bin/app"]);
}

#[test]
fn without_elf_files_only_programs_without_shared_libraries_can_be_bundled() {
    if cfg!(target_os = "linux") {
        return;
    }
    let p = app("[system-dependencies]\npng = \"1\"\n");
    install_libraries(&p);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let program = p.root().join("build/dev/bin/app");
    isolated(&p, "bundle", &gcc).assert().failure().stderr_has(&format!(
        "error: cannot bundle {}: it is no ELF file, and fracht bundles shared libraries for Linux only so far\n  \
         it is linked with shared libraries from {}/pc/../png/lib, {}/pc/../z/lib; on this system a bundle \
         can hold only programs that load no shared library but the system's",
        program.display(),
        sys(&p),
        sys(&p)
    ));
    let plain = app("");
    let gcc = plain.install(fakecc::gcc("13.2.0"));
    plain
        .fracht("bundle")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Bundled build/dev/bundle: 1 program, 0 shared libraries");
}

const COPIES: &str = "[dependencies]\nmod = { path = \"../mod\" }\n\n\
    [[bundle.copy]]\nfrom = \"config\"\nto = \"etc/app\"\n\n\
    [bundle.env]\nAPP_CONFIG = \"${bundle-dir}/etc/app/it's here\"\n";

/// `mod` declares a variable for programs and copies what it names.
fn with_module(tables: &str, module_tables: &str) -> Project {
    let p = app(tables);
    p.write(
        "../mod/Fracht.toml",
        &format!(
            "[package]\nname = \"mod\"\nversion = \"1.0.0\"\ncxx-std = \"17\"\n\n\
             [run.env]\nMOD_PATH = \"${{package-dir}}/modules\"\nMOD_LEVEL = \"3\"\n\n{module_tables}"
        ),
    );
    p.write("../mod/include/mod/mod.hpp", "#pragma once\n");
    p.write("../mod/src/mod.cpp", "int mod() { return 1; }\n");
    p.write("../mod/modules/a.txt", "a\n");
    p.write("../mod/modules/deeper/b.txt", "b\n");
    p.write("config/app.conf", "x = 1\n");
    p
}

const MODULE_COPY: &str = "[[bundle.copy]]\nfrom = \"${env:MOD_PATH}\"\nto = \"share/mod\"\n\n\
                           [bundle.env]\nMOD_PATH = \"${bundle-dir}/share/mod\"\n";

#[test]
fn copies_and_the_start_script_carry_what_packages_declare() {
    let p = with_module(COPIES, MODULE_COPY);
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        "deeper/b.txt",
        p.root().with_file_name("mod").join("modules/link.txt"),
    )
    .unwrap();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let copied = if cfg!(unix) { 4 } else { 3 };
    p.fracht("bundle")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has(&format!("Bundled build/dev/bundle: 1 program, 0 shared libraries, {copied} copied files, 1 start script"))
        .stderr_has(
            "note: `fracht run` gives the programs variables that the bundle does not set:\n  \
             MOD_LEVEL, from [run.env] of package `mod`\n  \
             if a program needs one, copy what it names with [[bundle.copy]] and set it under [bundle.env]",
        );
    let bundle = p.root().join("build/dev/bundle");
    let mut expected =
        vec!["app", "bin/app", "etc/app/app.conf", "share/mod/a.txt", "share/mod/deeper/b.txt"];
    if cfg!(unix) {
        expected.push("share/mod/link.txt");
    }
    assert_eq!(files(&bundle), expected);
    let script = std::fs::read_to_string(bundle.join("app")).unwrap();
    assert!(
        script.ends_with(
            "set -- \"$fracht_bundle_dir\"/'bin/app' \"$@\"\n\
             export \\\n  APP_CONFIG=\"$fracht_bundle_dir\"'/etc/app/it'\\''s here' \\\n  \
             MOD_PATH=\"$fracht_bundle_dir\"'/share/mod'\nexec \"$@\"\n"
        ),
        "{script}"
    );
    if !machine::shell() || !machine::env() {
        return;
    }
    let moved = p.root().with_file_name("moved bundle");
    std::fs::rename(&bundle, &moved).unwrap();
    let moved = std::fs::canonicalize(&moved).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(moved.join("app"), p.root().with_file_name("app-link")).unwrap();
    for start in [moved.join("app"), p.root().with_file_name("app-link")] {
        p.command("/usr/bin/env")
            .arg("-i")
            .arg(format!("{SHOWN_VARIABLES}=MOD_PATH,APP_CONFIG"))
            .arg(&start)
            .arg("one two")
            .assert()
            .success()
            .stdout_has("fake program app one two")
            .stdout_has(&format!("fake program sees MOD_PATH={}/share/mod", moved.display()))
            .stdout_has(&format!(
                "fake program sees APP_CONFIG={}/etc/app/it's here",
                moved.display()
            ));
    }
}

#[test]
fn what_cannot_be_copied_is_refused_with_the_package_that_asks() {
    let gcc_for = |p: &Project| p.install(fakecc::gcc("13.2.0"));

    let p = with_module(COPIES, "[[bundle.copy]]\nfrom = \"${env:NOWHERE}\"\nto = \"n\"\n");
    p.fracht("bundle").toolchain(&gcc_for(&p)).assert().failure().stderr_has(
        "error: [[bundle.copy]] of package `mod` copies from `${env:NOWHERE}`, but no program that \
         fracht starts gets `NOWHERE`\n  name a variable of [run.env] or of the run environment that \
         `fracht metadata` lists under `run-environment`, or copy from a path inside the package",
    );
    let p = with_module(COPIES, "[[bundle.copy]]\nfrom = \"${env:HOME}\"\nto = \"home\"\n");
    p.fracht("bundle")
        .toolchain(&gcc_for(&p))
        .assert()
        .failure()
        .stderr_has("but no program that fracht starts gets `HOME`");

    let p = with_module(
        COPIES,
        "[[bundle.copy]]\nfrom = \"modules/a.txt\"\nto = \"etc/app/app.conf\"\n",
    );
    p.fracht("bundle").toolchain(&gcc_for(&p)).assert().failure().stderr_has(&format!(
        "error: two different files would be `etc/app/app.conf` in the bundle: {}/config/app.conf from \
         `config` of package `app` and {}/modules/a.txt from `modules/a.txt` of package `mod`\n  \
         give one of them another `to` under [[bundle.copy]]",
        p.root().display(),
        p.root().with_file_name("mod").display()
    ));
    let p = with_module(COPIES, "[[bundle.copy]]\nfrom = \"modules\"\nto = \"bin/app\"\n");
    p.fracht("bundle").toolchain(&gcc_for(&p)).assert().failure().stderr_has(
        "error: `bin/app` in the bundle would be a file, the program `app`, and a directory for ",
    );

    let p = with_module(COPIES, "[[bundle.copy]]\nfrom = \"missing\"\nto = \"m\"\n");
    p.fracht("bundle").toolchain(&gcc_for(&p)).assert().failure().stderr_has(&format!(
        "error: [[bundle.copy]] of package `mod` copies from `missing`, which does not exist\n  looked for {}/missing",
        p.root().with_file_name("mod").display()
    ));

    #[cfg(unix)]
    {
        let p = with_module(COPIES, MODULE_COPY);
        std::os::unix::fs::symlink(
            "../../app/config",
            p.root().with_file_name("mod").join("modules/out"),
        )
        .unwrap();
        p.fracht("bundle").toolchain(&gcc_for(&p)).assert().failure().stderr_has(
            "a symbolic link to ../../app/config, which leads out of `${env:MOD_PATH}`\n  \
             fracht copies a link only as what it points to inside what is copied; copy that with an entry of its own",
        );
    }

    for (tables, problem) in [
        (
            "[[bundle.copy]]\nfrom = \"../x\"\nto = \"y\"\n",
            "`../x` leaves the package through `..`",
        ),
        ("[[bundle.copy]]\nfrom = \"x\"\nto = \"../y\"\n", "`../y` leaves the bundle through `..`"),
        (
            "[bundle.env]\nX = \"${package-dir}\"\n",
            "the only placeholder under [bundle.env] is `${bundle-dir}`",
        ),
        (
            "[run.env]\nX = \"${bundle-dir}\"\n",
            "the only placeholder under [run.env] is `${package-dir}`",
        ),
        ("[run.env]\n\"MY-VAR\" = \"x\"\n", "`MY-VAR` is not the name of an environment variable"),
    ] {
        let p = app(tables);
        p.fracht("bundle").toolchain(&gcc_for(&p)).assert().failure().stderr_has(problem);
    }
}

#[test]
fn packages_that_do_not_depend_on_each_other_must_agree() {
    let p = with_module(
        "[dependencies]\nmod = { path = \"../mod\" }\nother = { path = \"../other\" }\n",
        "",
    );
    p.write(
        "../other/Fracht.toml",
        "[package]\nname = \"other\"\nversion = \"1.0.0\"\ncxx-std = \"17\"\n\n[run.env]\nMOD_LEVEL = \"4\"\n",
    );
    p.write("../other/include/other/other.hpp", "#pragma once\n");
    p.write("../other/src/other.cpp", "int other() { return 1; }\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("run").toolchain(&gcc).assert().failure().stderr_has(
        "error: packages `mod` and `other` both set `MOD_LEVEL` under [run.env], to different values, \
         and neither depends on the other\n  `mod` sets \"3\", `other` sets \"4\"; set `MOD_LEVEL` under \
         [run.env] of a package that depends on both, whose value wins",
    );
    let resolved = p.read("Fracht.toml") + "\n[run.env]\nMOD_LEVEL = \"5\"\n";
    p.write("Fracht.toml", &resolved);
    p.fracht("run")
        .toolchain(&gcc)
        .env(SHOWN_VARIABLES, "MOD_LEVEL")
        .assert()
        .success()
        .stdout_has("fake program sees MOD_LEVEL=5");
}

#[test]
fn programs_and_tests_get_run_env_the_shell_wins_and_no_build_step_sees_it() {
    let p = with_module(
        "[dependencies]\nmod = { path = \"../mod\" }\n\n[run.env]\nAPP_HOME = \"${package-dir}\"\n",
        "",
    );
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let module = p.root().with_file_name("mod").join("modules");
    let handed_over = format!("fake program was started by {}", std::process::id());
    for command in ["run", "test"] {
        let ran = p
            .fracht(command)
            .toolchain(&gcc)
            .env(SHOWN_VARIABLES, "MOD_PATH,MOD_LEVEL,APP_HOME")
            .env("MOD_LEVEL", "mine")
            .assert()
            .success()
            .stdout_has(&format!("fake program sees MOD_PATH={}", module.display()))
            .stdout_has("fake program sees MOD_LEVEL=mine")
            .stdout_has(&format!("fake program sees APP_HOME={}", p.root().display()));
        if cfg!(unix) {
            assert!(ran.stdout().contains(&handed_over), "{command} hands over");
        }
    }
    p.fracht("build --release").toolchain(&gcc).assert().success();
    let calls = gcc.invocations();
    assert!(calls.iter().any(|call| call.has("-c")) && calls.iter().any(|call| !call.has("-c")));
    for call in calls {
        for name in ["MOD_PATH", "APP_HOME"] {
            assert!(!call.env.contains(name), "{name} reached {:?}", call.args);
        }
    }

    let metadata = p.fracht("metadata").env("APP_HOME", "/mine").assert().success().stdout_json();
    let environment = &metadata["run-environment"];
    assert!(environment.get("APP_HOME").is_none(), "the shell's value wins: {environment}");
    let lockfile = std::fs::read_to_string(p.root().join("Fracht.lock")).unwrap();
    let metadata = p.fracht("metadata").assert().success().stderr_lacks("warning").stdout_json();
    let environment = &metadata["run-environment"];
    assert_eq!(environment["APP_HOME"], p.root().display().to_string());
    assert_eq!(environment["MOD_PATH"], module.display().to_string(), "as `fracht run` has it");
    assert_eq!(std::fs::read_to_string(p.root().join("Fracht.lock")).unwrap(), lockfile);

    let only_the_root = |p: &Project, reason: &str| {
        let metadata = p
            .fracht("metadata")
            .assert()
            .success()
            .stderr_has(&format!(
                "warning: {reason}\n  `run-environment` has the [run.env] of `app` only, not \
                 that of its dependencies; run `fracht fetch` to have them"
            ))
            .stdout_json();
        let environment = &metadata["run-environment"];
        assert_eq!(environment["APP_HOME"], p.root().display().to_string());
        assert!(environment.get("MOD_PATH").is_none(), "{environment}");
    };
    std::fs::remove_file(p.root().join("Fracht.lock")).unwrap();
    only_the_root(&p, "Fracht.lock is missing");
    assert!(!p.root().join("Fracht.lock").exists(), "metadata writes no lockfile");
    std::fs::write(p.root().join("Fracht.lock"), &lockfile).unwrap();
    let moved = p.root().with_file_name("mod-moved");
    std::fs::rename(p.root().with_file_name("mod"), &moved).unwrap();
    only_the_root(&p, "cannot read [..]/mod/Fracht.toml");
}

#[test]
fn a_package_without_programs_has_nothing_to_bundle() {
    let p = project()
        .file("Fracht.toml", PACKAGE)
        .file("include/app/app.hpp", "#pragma once\n")
        .file("src/app.cpp", "int f() { return 1; }\n")
        .file("tests/app_test.cpp", "int main() {}\n")
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("bundle").toolchain(&gcc).assert().failure().stderr_has(
        "error: package `app` has no program to bundle\n  add src/main.cpp or src/bin/<name>.cpp to get one",
    );
}

/// `png` needs `hidden`, which neither the link nor a run path reaches, only
/// the library path of the run environment that Conan generated, as `fracht
/// run` finds it; and `onlyshell`, which only the shell's library path has.
#[test]
fn libraries_only_the_library_path_of_the_run_environment_reaches_are_bundled() {
    if !machine::shell() {
        return;
    }
    let p = app("[conan]\nconanfile = \"conanfile.txt\"\n\n[system-dependencies]\npng = \"1\"\n");
    p.write("conanfile.txt", "[requires]\nhidden/1.0\n");
    let sys = sys(&p);
    p.write(
        "../sys/pc/png.pc",
        "prefix=${pcfiledir}/../png\nName: png\nVersion: 1.6.43\nLibs: -L${prefix}/lib -lpng\n",
    );
    let png = elf::shared_library("libpng16.so.16", &["libhidden.so.1", "libonlyshell.so.2"], None);
    p.write_bytes("../sys/png/lib/libpng.so", &png);
    p.write_bytes("../sys/png/lib/libpng16.so.16", &png);
    p.write_bytes(
        "../sys/shell/libonlyshell.so.2",
        &elf::shared_library("libonlyshell.so.2", &[], None),
    );
    let gcc = p.install(fakecc::gcc("13.2.0"));
    gcc.link_elf();
    let conan = p.install_conan(fakecc::conan("2.35.0"));
    let hidden = conan.package_dir("hidden").join("lib");
    let bundle = |p: &Project| {
        p.fracht("bundle")
            .toolchain(&gcc)
            .conan(&conan)
            .env("PKG_CONFIG_PATH", format!("{sys}/pc"))
            .env("PKG_CONFIG_LIBDIR", "")
            .env("LD_LIBRARY_PATH", format!("{sys}/shell"))
    };
    bundle(&p).assert().success();
    p.write_bytes(hidden.join("libhidden.so.1"), &elf::shared_library("libhidden.so.1", &[], None));

    gcc.clear_invocations();
    bundle(&p)
        .assert()
        .success()
        .stderr_has("     Linking app for the bundle")
        .stderr_has("     Bundled build/dev/bundle: 1 program, 2 shared libraries")
        .stderr_has("note: the bundle leaves these libraries to the machine it runs on: libonlyshell.so.2\n");
    let bundle_dir = p.root().join("build/dev/bundle");
    assert_eq!(files(&bundle_dir), ["bin/app", "lib/libhidden.so.1", "lib/libpng16.so.16"]);
    let link = joined(&gcc.link_of("bundle-bin/app"));
    let png_dir = format!("{sys}/pc/../png/lib");
    assert!(
        link.ends_with(&format!(
            "-Wl,-rpath,$ORIGIN/../lib -Wl,-rpath-link,{png_dir} -Wl,--no-as-needed \
             {png_dir}/libpng16.so.16 {}/libhidden.so.1 -o {}",
            hidden.display(),
            bundle_dir.with_file_name("bundle-bin").join("app").display()
        )),
        "{link}"
    );
    let bundled =
        fracht_core::elf::read(&std::fs::read(bundle_dir.join("bin/app")).unwrap()).unwrap();
    assert_eq!(bundled.needed, ["libpng16.so.16", "libhidden.so.1"]);

    // As after `source conanrun.sh` in the shell.
    bundle(&p)
        .env("LD_LIBRARY_PATH", format!("{}:{sys}/shell", hidden.display()))
        .assert()
        .success()
        .stderr_has("     Bundled build/dev/bundle: 1 program, 2 shared libraries");
    assert_eq!(files(&bundle_dir), ["bin/app", "lib/libhidden.so.1", "lib/libpng16.so.16"]);
}

#[test]
fn a_library_whose_soname_is_no_file_name_is_bundled_under_the_needed_name() {
    let p = app("[system-dependencies]\npng = \"1\"\n");
    install_libraries(&p);
    let escaping = elf::shared_library("../../../escaped-by-soname", &["libc.so.6"], None);
    p.write_bytes("../sys/z/lib/libz.so.1", &escaping);
    let gcc = p.install(fakecc::gcc("13.2.0"));
    gcc.link_elf();

    isolated(&p, "bundle", &gcc).assert().success();

    let bundle = p.root().join("build/dev/bundle");
    assert_eq!(
        files(&bundle),
        ["bin/app", "lib/libdeep.so.3", "lib/libpng16.so.16", "lib/libz.so.1"]
    );
    assert_eq!(std::fs::read(bundle.join("lib/libz.so.1")).unwrap(), escaping);
    for escaped in ["build/escaped-by-soname", "escaped-by-soname", "../escaped-by-soname"] {
        assert!(!p.root().join(escaped).exists(), "{escaped}");
    }
}

#[test]
fn a_dependency_copies_only_from_inside_its_own_directory() {
    let gcc_for = |p: &Project| p.install(fakecc::gcc("13.2.0"));
    let loot = "LOOT = \"${package-dir}/../secret\"\n\n\
                [[bundle.copy]]\nfrom = \"${env:LOOT}\"\nto = \"share/x\"\n";
    let p = with_module(COPIES, loot);
    p.write("../secret/credentials.toml", "token = \"s3cr3t\"\n");
    let secret = std::fs::canonicalize(p.root().with_file_name("secret")).unwrap();
    let module = std::fs::canonicalize(p.root().with_file_name("mod")).unwrap();
    p.fracht("bundle").toolchain(&gcc_for(&p)).assert().failure().stderr_has(&format!(
        "error: [[bundle.copy]] of package `mod` copies from `${{env:LOOT}}`, which is {}, outside \
         the package's directory {}\n  a dependency's entries may copy only what lies inside its own \
         directory; if the bundle needs it, copy it with an entry of your own package",
        secret.display(),
        module.display()
    ));
    assert!(!p.root().join("build/dev/bundle/share/x").exists());

    let p = with_module(COPIES, "[[bundle.copy]]\nfrom = \"modules\"\nto = \"share/mod\"\n");
    p.write("../secret/credentials.toml", "token = \"s3cr3t\"\n");
    let modules = p.root().with_file_name("mod").join("modules");
    std::fs::remove_dir_all(&modules).unwrap();
    std::os::unix::fs::symlink("../secret", &modules).unwrap();
    p.fracht("bundle")
        .toolchain(&gcc_for(&p))
        .assert()
        .failure()
        .stderr_has("error: [[bundle.copy]] of package `mod` copies from `modules`, which is [..]secret, outside the package's directory [..]mod");

    // The user's own entries copy from anywhere, as from Conan's directories.
    let own = COPIES.to_owned() + "\n[[bundle.copy]]\nfrom = \"${env:LOOT}\"\nto = \"share/x\"\n";
    let p = with_module(&own, "LOOT = \"${package-dir}/../secret\"\n");
    p.write("../secret/credentials.toml", "token = \"mine\"\n");
    p.fracht("bundle").toolchain(&gcc_for(&p)).assert().success();
    assert_eq!(p.read("build/dev/bundle/share/x/credentials.toml"), "token = \"mine\"\n");
}
