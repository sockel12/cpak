//! `fracht bundle`, `[[bundle.copy]]`, `[bundle.env]` and `[run.env]`: the
//! programs are linked a second time to find their shared libraries beside
//! themselves, and packages declare what else a program needs at run time.

use fracht_testkit::fakecc::{self, Invocation, SHOWN_VARIABLES, Toolchain};
use fracht_testkit::{Cmd, Project, elf, machine, macho, project};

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
        "error: cannot bundle {}: it is no ELF file, and fracht bundles shared libraries of ELF \
         files, for Linux, and of Mach-O files, for macOS, only\n  \
         it is linked with shared libraries from {}/pc/../png/lib, {}/pc/../z/lib; for this target \
         a bundle can hold only programs that load no shared library but the system's",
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

const MAC: &str = "arm64-apple-darwin23.0.0";

fn mac_clang(p: &Project) -> Toolchain {
    let clang = p.install(fakecc::clang("17.0.0").target(MAC));
    clang.link_macho();
    clang
}

/// What a Mach-O file for Apple silicon loads, where it looks, and its install name.
fn mach_o(path: &std::path::Path) -> Option<fracht_core::macho::MachO> {
    std::fs::read(path).ok().and_then(|bytes| fracht_core::macho::read(&bytes).ok())
}

fn loads(file: &fracht_core::macho::MachO) -> Vec<String> {
    let image = file.image(fracht_core::macho::Cpu::ARM64);
    image
        .map(|image| image.loads.iter().map(|load| load.name.clone()).collect())
        .unwrap_or_default()
}

/// As Homebrew installs them: `png` loads `z` by its absolute install name
/// and `deep` beside itself, and `weak` weakly, which is nowhere; `z` is a
/// universal file for Intel and Apple silicon.
fn install_mac_libraries(p: &Project) {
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
    let png = macho::library(
        &format!("{sys}/png/lib/libpng16.16.dylib"),
        &[
            &format!("{sys}/z/lib/libz.1.dylib"),
            "@loader_path/../../deep/libdeep.3.dylib",
            "weak:/opt/nowhere/libweak.dylib",
            "/usr/lib/libSystem.B.dylib",
        ],
        &[&format!("{sys}/png/lib")],
    );
    let z_image = |cpu| fracht_core::macho::Image {
        cpu,
        ..macho::image(
            fracht_core::macho::FileKind::Library,
            Some(&format!("{sys}/z/lib/libz.1.dylib")),
            &["/usr/lib/libSystem.B.dylib"],
            &[],
        )
    };
    let z = macho::universal(&[
        z_image(fracht_core::macho::Cpu::X86_64),
        z_image(fracht_core::macho::Cpu::ARM64),
    ]);
    for (file, bytes) in [
        ("png/lib/libpng.dylib", &png),
        ("png/lib/libpng16.16.dylib", &png),
        ("z/lib/libz.dylib", &z),
        ("z/lib/libz.1.dylib", &z),
        ("deep/libdeep.3.dylib", &macho::library("@rpath/libdeep.3.dylib", &[], &[])),
    ] {
        p.write_bytes(format!("../sys/{file}"), bytes);
    }
}

#[test]
fn a_program_for_macos_gets_its_libraries_beside_it_loaded_relative_to_each_file() {
    let p = app("[system-dependencies]\npng = \"1\"\n");
    install_mac_libraries(&p);
    let clang = mac_clang(&p);
    let sys = sys(&p);

    isolated(&p, "bundle", &clang)
        .assert()
        .success()
        .stderr_has("     Linking app for the bundle")
        .stderr_has("     Bundled build/dev/bundle: 1 program, 3 shared libraries")
        .stderr_has(
            "note: the bundle leaves these libraries to the machine it runs on: \
             libSystem.B.dylib, libc++.1.dylib, libweak.dylib\n  \
             they belong to macOS; the bundle starts on macOS 14.0 and later, which bin/app was \
             built for (-mmacosx-version-min); libweak.dylib is loaded only if it is there, and \
             it is not here either",
        )
        .stderr_lacks("LD_LIBRARY_PATH");

    let out = p.root().join("build/dev");
    let link = joined(&clang.link_of("bundle-bin/app"));
    assert!(
        link.ends_with(&format!(
            "-lpng -lz -Wl,-rpath,@executable_path/../lib -Wl,-headerpad_max_install_names -o {}",
            out.join("bundle-bin/app").display()
        )),
        "{link}"
    );
    let bundle = out.join("bundle");
    assert_eq!(
        files(&bundle),
        ["bin/app", "lib/libdeep.3.dylib", "lib/libpng16.16.dylib", "lib/libz.1.dylib"]
    );
    let program = mach_o(&bundle.join("bin/app")).unwrap();
    assert_eq!(
        loads(&program),
        [
            "@loader_path/../lib/libpng16.16.dylib",
            "@loader_path/../lib/libz.1.dylib",
            "/usr/lib/libc++.1.dylib",
            "/usr/lib/libSystem.B.dylib",
        ]
    );
    assert_eq!(program.images[0].rpaths, ["@executable_path/../lib"]);
    let png = mach_o(&bundle.join("lib/libpng16.16.dylib")).unwrap();
    assert_eq!(png.images[0].id.as_deref(), Some("@rpath/libpng16.16.dylib"));
    assert_eq!(
        loads(&png),
        [
            "@loader_path/libz.1.dylib",
            "@loader_path/libdeep.3.dylib",
            "/opt/nowhere/libweak.dylib",
            "/usr/lib/libSystem.B.dylib",
        ]
    );
    assert!(png.images[0].rpaths.is_empty(), "nothing outside the bundle is searched");
    let z = mach_o(&bundle.join("lib/libz.1.dylib")).unwrap();
    assert!(z.universal, "a universal library stays universal");
    assert!(z.images.iter().all(|image| image.id.as_deref() == Some("@rpath/libz.1.dylib")));

    let build_program = mach_o(&out.join("bin/app")).unwrap();
    assert_eq!(loads(&build_program)[0], format!("{sys}/png/lib/libpng16.16.dylib"));
    let original = mach_o(&p.root().with_file_name("sys").join("png/lib/libpng16.16.dylib"));
    assert_eq!(
        original.unwrap().images[0].rpaths,
        [format!("{sys}/png/lib")],
        "only copies change"
    );

    let changed: Vec<String> =
        clang.name_changes().iter().filter_map(|call| call.args.last().cloned()).collect();
    let place = |name: &str| bundle.join(name).display().to_string();
    assert_eq!(
        changed,
        [place("bin/app"), place("lib/libpng16.16.dylib"), place("lib/libz.1.dylib")]
    );
    let signed = clang.invocations().into_iter().filter(|call| call.program == "codesign");
    let signed: Vec<String> = signed.map(|call| call.args.join(" ")).collect();
    assert_eq!(signed[0], format!("--force --sign - {}", place("bin/app")));
    assert_eq!(signed.len(), 3, "every changed file is signed anew, and only those");
}

#[test]
fn a_shared_package_for_macos_is_bundled_and_the_build_paths_are_dropped() {
    let p = app("[dependencies]\ngeometry = { path = \"../geometry\" }\n\n\
         [libraries]\nshared = [\"geometry\"]\n");
    p.write(
        "../geometry/Fracht.toml",
        "[package]\nname = \"geometry\"\nversion = \"1.4.0\"\ncxx-std = \"17\"\n",
    );
    p.write("../geometry/include/geometry/geometry.hpp", "#pragma once\n");
    p.write("../geometry/src/geometry.cpp", "int area() { return 1; }\n");
    let clang = mac_clang(&p);
    p.fracht("bundle")
        .toolchain(&clang)
        .assert()
        .success()
        .stderr_has("     Linking libgeometry.1.dylib")
        .stderr_has("     Bundled build/dev/bundle: 1 program, 1 shared library")
        .stderr_has(
            "note: the bundle leaves these libraries to the machine it runs on: \
             libSystem.B.dylib, libc++.1.dylib\n  they belong to macOS; the bundle starts on \
             macOS 14.0 and later, which bin/app was built for (-mmacosx-version-min)",
        );
    let bundle = p.root().join("build/dev/bundle");
    assert_eq!(files(&bundle), ["bin/app", "lib/libgeometry.1.dylib"]);
    let program = mach_o(&bundle.join("bin/app")).unwrap();
    assert_eq!(loads(&program)[0], "@loader_path/../lib/libgeometry.1.dylib");
    let built = p.root().join("build/dev").display().to_string();
    for file in ["bin/app", "lib/libgeometry.1.dylib"] {
        let image = &mach_o(&bundle.join(file)).unwrap().images[0];
        let outside = image.rpaths.iter().chain(image.loads.iter().map(|load| &load.name));
        assert!(outside.clone().all(|path| !path.contains(&built)), "{file}: {image:?}");
    }
}

/// The plugin is opened by the program and loads `libQtGui`, which nothing else loads.
#[test]
fn a_library_that_only_a_copied_file_loads_is_found_from_where_the_copy_is() {
    let p = app("[[bundle.copy]]\nfrom = \"plugins\"\nto = \"plugins\"\n");
    let sys = sys(&p);
    let gui = format!("{sys}/qt/lib/libQtGui.6.dylib");
    p.write_bytes("../sys/qt/lib/libQtGui.6.dylib", &macho::library(&gui, &[], &[]));
    let plugin = macho::write(&fracht_core::macho::MachO {
        universal: false,
        images: vec![macho::image(
            fracht_core::macho::FileKind::Bundle,
            None,
            &[&gui, "/usr/lib/libSystem.B.dylib"],
            &[&format!("{sys}/qt/lib")],
        )],
    });
    p.write_bytes("plugins/platforms/libqcocoa.dylib", &plugin);
    p.write("plugins/qt.conf", "[Paths]\n");
    let clang = mac_clang(&p);

    p.fracht("bundle")
        .toolchain(&clang)
        .assert()
        .success()
        .stderr_has("     Bundled build/dev/bundle: 1 program, 1 shared library, 2 copied files")
        .stderr_lacks("only copied files load");
    let bundle = p.root().join("build/dev/bundle");
    assert_eq!(
        files(&bundle),
        ["bin/app", "lib/libQtGui.6.dylib", "plugins/platforms/libqcocoa.dylib", "plugins/qt.conf"]
    );
    let copy = mach_o(&bundle.join("plugins/platforms/libqcocoa.dylib")).unwrap();
    assert_eq!(
        loads(&copy),
        ["@loader_path/../../lib/libQtGui.6.dylib", "/usr/lib/libSystem.B.dylib"]
    );
    assert!(copy.images[0].rpaths.is_empty());
    let original = std::fs::read(p.root().join("plugins/platforms/libqcocoa.dylib")).unwrap();
    assert_eq!(original, plugin, "the package's file stays");
    assert_eq!(p.read("build/dev/bundle/plugins/qt.conf"), "[Paths]\n");
}

#[test]
fn what_cannot_be_bundled_for_macos_is_refused_with_the_reason() {
    let p = app("[system-dependencies]\npng = \"1\"\n");
    install_mac_libraries(&p);
    let clang = mac_clang(&p);
    let sys = sys(&p);
    let png = p.root().with_file_name("sys").join("png/lib/libpng16.16.dylib");
    let intact = std::fs::read(&png).unwrap();

    std::fs::write(&png, &intact[..40]).unwrap();
    isolated(&p, "bundle", &clang).assert().failure().stderr_has(&format!(
        "error: cannot bundle: {} loads {sys}/png/lib/libpng16.16.dylib, but it is a Mach-O \
         file that cannot be read: its load commands run past its end",
        p.root().join("build/dev/bin/app").display()
    ));

    let odd = macho::library(
        &format!("{sys}/png/lib/libpng16.16.dylib"),
        &[&format!("{sys}/Qt/QtCore.framework/Headers/QtCore")],
        &[],
    );
    std::fs::write(&png, odd).unwrap();
    isolated(&p, "bundle", &clang).assert().failure().stderr_has(&format!(
        "error: cannot bundle: {} loads the framework {sys}/Qt/QtCore.framework/Headers/QtCore, \
         which is no framework that fracht can bundle\n  its binary must be \
         `<Name>.framework/Versions/<version>/<Name>` or `<Name>.framework/<Name>`",
        png.display()
    ));

    let gone =
        macho::library(&format!("{sys}/png/lib/libpng16.16.dylib"), &["@rpath/libgone.dylib"], &[]);
    std::fs::write(&png, gone).unwrap();
    isolated(&p, "bundle", &clang).assert().failure().stderr_has(&format!(
        "error: cannot bundle: {} loads @rpath/libgone.dylib, which is found nowhere\n  fracht \
         looked for {sys}/pc/../png/lib/libgone.dylib, {sys}/pc/../z/lib/libgone.dylib; it is no \
         library of macOS",
        png.display()
    ));

    std::fs::write(&png, &intact).unwrap();
    clang.remove_install_name_tool();
    let without_path = isolated(&p, "bundle", &clang).env("PATH", clang.dir());
    without_path.assert().failure().stderr_has(&format!(
        "error: cannot bundle for macOS: install_name_tool is neither next to the compiler {} nor \
         in PATH\n  fracht changes the libraries in the bundle with install_name_tool and signs \
         them with codesign; both come with the Xcode command line tools: xcode-select --install",
        clang.cxx().display()
    ));
    let plain = app("");
    let clang = mac_clang(&plain);
    clang.remove_install_name_tool();
    plain
        .fracht("bundle")
        .toolchain(&clang)
        .assert()
        .success()
        .stderr_has("Bundled build/dev/bundle: 1 program, 0 shared libraries")
        .stderr_lacks("Linking app for the bundle");
}

/// The files and links below `dir`, sorted, a link with its target.
#[cfg(unix)]
fn tree(dir: &std::path::Path) -> std::io::Result<Vec<String>> {
    fn walk(dir: &std::path::Path, prefix: &str, found: &mut Vec<String>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                found.push(format!("{name} -> {}", std::fs::read_link(entry.path())?.display()));
            } else if kind.is_dir() {
                walk(&entry.path(), &format!("{name}/"), found)?;
            } else {
                found.push(name);
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    walk(dir, "", &mut found)?;
    found.sort();
    Ok(found)
}

/// As Homebrew installs Qt: `QtGui` loads `QtCore` by `@rpath` and through
/// `Versions/Current`, and each has `Headers`, a debug variant and the links
/// that make it a framework. `QtCore` has a link in `Resources` that leads out.
#[cfg(unix)]
fn install_qt_frameworks(p: &Project) -> std::io::Result<()> {
    let sys = sys(p);
    p.write(
        "../sys/pc/qt.pc",
        "prefix=${pcfiledir}/../qt\nName: qt\nVersion: 6.7\nLibs: -F${prefix} -framework QtGui\n",
    );
    let qt = p.root().with_file_name("sys").join("qt");
    let id = |name: &str| format!("{sys}/qt/{name}.framework/Versions/A/{name}");
    let binaries = [
        (
            "QtGui",
            macho::library(
                &id("QtGui"),
                &[
                    "@rpath/QtCore.framework/Versions/Current/QtCore",
                    "/System/Library/Frameworks/Cocoa.framework/Versions/A/Cocoa",
                    "/usr/lib/libSystem.B.dylib",
                ],
                &[&format!("{sys}/qt")],
            ),
        ),
        ("QtCore", macho::library(&id("QtCore"), &["/usr/lib/libSystem.B.dylib"], &[])),
    ];
    for (name, bytes) in binaries {
        let version = qt.join(format!("{name}.framework/Versions/A"));
        std::fs::create_dir_all(version.join("Resources"))?;
        std::fs::create_dir_all(version.join("Headers"))?;
        std::fs::write(version.join(name), &bytes)?;
        std::fs::write(version.join(format!("{name}_debug")), &bytes)?;
        std::fs::write(version.join("Resources/Info.plist"), "<plist/>\n")?;
        std::fs::write(version.join(format!("Headers/{name}.h")), "#pragma once\n")?;
        let top = qt.join(format!("{name}.framework"));
        std::os::unix::fs::symlink("A", top.join("Versions/Current"))?;
        for (link, target) in [
            (name, format!("Versions/Current/{name}")),
            ("Resources", "Versions/Current/Resources".to_owned()),
            ("Headers", "Versions/Current/Headers".to_owned()),
        ] {
            std::os::unix::fs::symlink(target, top.join(link))?;
        }
    }
    let resources = qt.join("QtCore.framework/Versions/A/Resources");
    std::fs::write(resources.join("qt.conf"), "[Paths]\n")?;
    std::fs::write(resources.join("QtCore.prl"), "prl\n")?;
    std::os::unix::fs::symlink("qt.conf", resources.join("qt.link"))?;
    std::os::unix::fs::symlink("../../../../../secret", resources.join("outside"))?;
    std::os::unix::fs::symlink("../Headers/QtCore.h", resources.join("headers"))
}

#[cfg(unix)]
#[test]
fn the_frameworks_a_program_for_macos_loads_are_copied_whole_enough_to_be_signed() {
    let p = app("[system-dependencies]\nqt = \"6\"\n");
    install_qt_frameworks(&p).unwrap();
    let clang = mac_clang(&p);
    let sys = sys(&p);

    isolated(&p, "bundle", &clang)
        .assert()
        .success()
        .stderr_has("     Bundled build/dev/bundle: 1 program, 0 shared libraries, 2 frameworks")
        .stderr_has(
            "note: the framework QtCore.framework has a symbolic link that fracht does not copy: \
             Versions/A/Resources/headers -> ../Headers/QtCore.h",
        )
        .stderr_has(
            "note: the framework QtCore.framework has a symbolic link that fracht does not copy: \
             Versions/A/Resources/outside -> ../../../../../secret",
        )
        .stderr_has(
            "note: the bundle leaves these libraries to the machine it runs on: \
             Cocoa.framework, libSystem.B.dylib\n  they belong to macOS; the bundle starts on \
             macOS 14.0 and later, which Frameworks/QtCore.framework/Versions/A/QtCore was \
             built for",
        )
        .stderr_lacks("QtGui.framework, ");
    let link = joined(&clang.link_of("app"));
    assert_eq!(link.matches("-Wl,-rpath,").count(), 1, "one run path for the -F directory: {link}");
    assert!(link.contains(&format!("-F{sys}/pc/../qt ")), "{link}");
    assert!(link.contains(&format!("-Wl,-rpath,{sys}/pc/../qt ")), "{link}");
    let bundle = p.root().join("build/dev/bundle");
    let mut expected = vec!["bin/app".to_owned()];
    for name in ["QtCore", "QtGui"] {
        let top = format!("Frameworks/{name}.framework");
        expected.extend([
            format!("{top}/{name} -> Versions/Current/{name}"),
            format!("{top}/Resources -> Versions/Current/Resources"),
            format!("{top}/Versions/A/{name}"),
            format!("{top}/Versions/A/Resources/Info.plist"),
            format!("{top}/Versions/Current -> A"),
        ]);
    }
    expected.extend([
        "Frameworks/QtCore.framework/Versions/A/Resources/qt.conf".to_owned(),
        "Frameworks/QtCore.framework/Versions/A/Resources/qt.link -> qt.conf".to_owned(),
    ]);
    expected.sort();
    assert_eq!(tree(&bundle).unwrap(), expected);

    assert_eq!(
        loads(&mach_o(&bundle.join("bin/app")).unwrap())[0],
        "@loader_path/../Frameworks/QtGui.framework/Versions/A/QtGui"
    );
    let gui = mach_o(&bundle.join("Frameworks/QtGui.framework/Versions/A/QtGui")).unwrap();
    assert_eq!(gui.images[0].id.as_deref(), Some("@rpath/QtGui.framework/Versions/A/QtGui"));
    assert_eq!(
        loads(&gui),
        [
            "@loader_path/../../../QtCore.framework/Versions/A/QtCore",
            "/System/Library/Frameworks/Cocoa.framework/Versions/A/Cocoa",
            "/usr/lib/libSystem.B.dylib",
        ]
    );
    assert!(gui.images[0].rpaths.is_empty());
    let core = mach_o(&bundle.join("Frameworks/QtCore.framework/Versions/A/QtCore")).unwrap();
    assert_eq!(core.images[0].id.as_deref(), Some("@rpath/QtCore.framework/Versions/A/QtCore"));
    let original = mach_o(&p.root().with_file_name("sys").join("qt/QtGui.framework/QtGui"));
    assert_eq!(original.unwrap().images[0].rpaths, [format!("{sys}/qt")], "only copies change");

    let place = |name: &str| bundle.join(name).display().to_string();
    let changed: Vec<String> =
        clang.name_changes().iter().filter_map(|call| call.args.last().cloned()).collect();
    assert_eq!(
        changed,
        [
            place("Frameworks/QtCore.framework/Versions/A/QtCore"),
            place("Frameworks/QtGui.framework/Versions/A/QtGui"),
            place("bin/app"),
        ]
    );
    let signed = clang.invocations().into_iter().filter(|call| call.program == "codesign");
    let signed: Vec<String> = signed.map(|call| call.args.join(" ")).collect();
    assert_eq!(
        signed,
        [
            format!("--force --sign - {}", place("bin/app")),
            format!("--force --sign - {}", place("Frameworks/QtCore.framework")),
            format!("--force --sign - {}", place("Frameworks/QtGui.framework")),
        ],
        "a framework is signed as a directory, once, and not by file"
    );
}

/// The plugin is opened by the program and loads `QtCore`, which nothing else loads.
#[cfg(unix)]
#[test]
fn a_framework_that_only_a_copied_file_loads_is_bundled_beside_the_others() {
    let p = app("[[bundle.copy]]\nfrom = \"plugins\"\nto = \"plugins\"\n");
    install_qt_frameworks(&p).unwrap();
    let sys = sys(&p);
    let plugin = macho::write(&fracht_core::macho::MachO {
        universal: false,
        images: vec![macho::image(
            fracht_core::macho::FileKind::Bundle,
            None,
            &["@rpath/QtCore.framework/Versions/A/QtCore", "/usr/lib/libSystem.B.dylib"],
            &[&format!("{sys}/qt")],
        )],
    });
    p.write_bytes("plugins/platforms/libqcocoa.dylib", &plugin);
    let clang = mac_clang(&p);

    p.fracht("bundle").toolchain(&clang).assert().success().stderr_has(
        "     Bundled build/dev/bundle: 1 program, 0 shared libraries, 1 framework, 1 copied file",
    );
    let bundle = p.root().join("build/dev/bundle");
    let copy = mach_o(&bundle.join("plugins/platforms/libqcocoa.dylib")).unwrap();
    assert_eq!(
        loads(&copy),
        [
            "@loader_path/../../Frameworks/QtCore.framework/Versions/A/QtCore",
            "/usr/lib/libSystem.B.dylib"
        ]
    );
    assert!(copy.images[0].rpaths.is_empty());
    assert!(bundle.join("Frameworks/QtCore.framework/Versions/A/QtCore").is_file());
    assert!(!bundle.join("Frameworks/QtGui.framework").exists());
}
