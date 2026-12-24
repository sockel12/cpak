//! `[target.'cfg(…)']` tables for `[run.env]`, `[bundle]`, `[[generate]]`
//! and the profiles of `[conan]`: each is read for the target of the build.

use fracht_testkit::fakecc::{self, Conan, Generator, SHOWN_VARIABLES, Toolchain};
use fracht_testkit::{Cmd, Project, project};

const MAC: &str = "arm64-apple-darwin25.1.0";
const ARM_LINUX: &str = "aarch64-fake-linux-gnu";

const HEAD: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n";

fn app(tables: &str) -> Project {
    project()
        .file("Fracht.toml", &format!("{HEAD}{tables}"))
        .file("include/app/app.hpp", "#pragma once\n")
        .file("src/main.cpp", "int main() {}\n")
        .file("tests/app_test.cpp", "int main() {}\n")
        .file("assets/common/c.txt", "c\n")
        .file("assets/linux/l.txt", "l\n")
        .file("assets/other/o.txt", "o\n")
        .file("Info.plist.in", "// fakegen output: #define PLIST 1\n")
        .build()
}

const RUN_ENV: &str = "[features]\ngui = []\n\n\
    [run.env]\nBASE = \"base\"\nWHERE = \"everywhere\"\n\n\
    [target.'cfg(os = \"macos\")'.run.env]\nWHERE = \"mac:${package-dir}/data/mac\"\n\n\
    [target.'cfg(os = \"linux\")'.run.env]\nWHERE = \"linux\"\nLINUX_ONLY = \"yes\"\n\n\
    [target.'cfg(feature = \"gui\")'.run.env]\nQT_QPA_PLATFORM = \"offscreen\"\n";

const SHOWN: &str = "BASE,WHERE,LINUX_ONLY,QT_QPA_PLATFORM";

#[test]
fn run_env_tables_apply_where_their_condition_holds() {
    let p = app(RUN_ENV);
    let linux = p.install(fakecc::gcc("13.2.0"));
    let mac = p.install(fakecc::clang("17.0.0").target(MAC));
    let root = p.root().display().to_string();

    p.fracht("run")
        .toolchain(&linux)
        .env(SHOWN_VARIABLES, SHOWN)
        .assert()
        .success()
        .stdout_has("fake program sees BASE=base")
        .stdout_has("fake program sees WHERE=linux")
        .stdout_has("fake program sees LINUX_ONLY=yes")
        .stdout_has("fake program sees QT_QPA_PLATFORM=<unset>");

    p.fracht("run")
        .toolchain(&mac)
        .env(SHOWN_VARIABLES, SHOWN)
        .assert()
        .success()
        .stdout_has("fake program sees BASE=base")
        .stdout_has(&format!("fake program sees WHERE=mac:{root}/data/mac"))
        .stdout_has("fake program sees LINUX_ONLY=<unset>");

    p.fracht("run --features gui")
        .toolchain(&mac)
        .env(SHOWN_VARIABLES, SHOWN)
        .assert()
        .success()
        .stdout_has("fake program sees QT_QPA_PLATFORM=offscreen");
}

#[test]
fn run_env_follows_the_target_of_a_cross_build_and_reaches_tests() {
    let p = app(RUN_ENV);
    let arm = p.install(fakecc::gcc("13.2.0").cross(ARM_LINUX).target("aarch64-unknown-linux-gnu"));
    p.fracht(&format!("run --target {ARM_LINUX}"))
        .on_path(&[&arm])
        .env(SHOWN_VARIABLES, SHOWN)
        .assert()
        .success()
        .stdout_has("fake program sees WHERE=linux");
    p.fracht(&format!("test --target {ARM_LINUX}"))
        .on_path(&[&arm])
        .env(SHOWN_VARIABLES, SHOWN)
        .assert()
        .success()
        .stdout_has("fake program sees LINUX_ONLY=yes");
}

#[test]
fn metadata_lists_the_run_environment_of_the_target_it_is_asked_for() {
    let p = app(RUN_ENV);
    let linux = p.fracht(&format!("metadata --target {ARM_LINUX}")).assert().success();
    let text = linux.stdout();
    assert!(text.contains("\"WHERE\"") && text.contains("\"linux\""), "{text}");
    assert!(!text.contains("QT_QPA_PLATFORM"), "{text}");
    let json = p.fracht("metadata --target x86_64-w64-mingw32 --features gui").assert().success();
    let text = json.stdout();
    assert!(text.contains("\"everywhere\"") && text.contains("offscreen"), "{text}");
    assert!(!text.contains("LINUX_ONLY"), "{text}");
}

#[test]
fn a_clash_of_two_holding_run_env_tables_is_won_by_the_later() {
    let p = app("[run.env]\nX = \"base\"\n\n\
         [target.'cfg(unix)'.run.env]\nX = \"unix\"\n\n\
         [target.'cfg(os = \"linux\")'.run.env]\nX = \"linux\"\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("run")
        .toolchain(&gcc)
        .env(SHOWN_VARIABLES, "X")
        .assert()
        .success()
        .stdout_has("fake program sees X=linux");
}

#[test]
fn run_env_tables_are_checked_on_every_target() {
    let p = app("[target.'cfg(windows)'.run.env]\nX = \"${HOME}\"\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().failure().stderr_has(
        "the only placeholder under [run.env] is `${package-dir}`, the directory of the package \
         that declares it",
    );
    p.write("Fracht.toml", &format!("{HEAD}[target.'cfg(feature = \"x\")'.run.env]\nX = \"1\"\n"));
    p.fracht("build").toolchain(&gcc).assert().failure().stderr_has("feature");
}

const BUNDLE: &str = "[[bundle.copy]]\nfrom = \"assets/common\"\nto = \"share/common\"\n\n\
    [bundle.env]\nDATA = \"${bundle-dir}/share/common\"\n\n\
    [[target.'cfg(os = \"linux\")'.bundle.copy]]\nfrom = \"assets/linux\"\nto = \"share/assets\"\n\n\
    [target.'cfg(os = \"linux\")'.bundle.env]\nDATA = \"${bundle-dir}/share/assets\"\n\n\
    [[target.'cfg(not(os = \"linux\"))'.bundle.copy]]\nfrom = \"assets/other\"\nto = \"share/assets\"\n";

fn files_of(dir: &std::path::Path) -> Vec<String> {
    fn walk(dir: &std::path::Path, base: &std::path::Path, found: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, base, found);
            } else if let Ok(relative) = path.strip_prefix(base) {
                found.push(relative.display().to_string());
            }
        }
    }
    let mut found = Vec::new();
    walk(dir, dir, &mut found);
    found.sort();
    found
}

#[test]
fn bundle_tables_apply_where_their_condition_holds() {
    let p = app(BUNDLE);
    let linux = p.install(fakecc::gcc("13.2.0"));
    linux.link_elf();
    p.fracht("bundle").toolchain(&linux).assert().success().stderr_has("2 copied files");
    let bundle = p.root().join("build/dev/bundle");
    assert_eq!(files_of(&bundle), ["app", "bin/app", "share/assets/l.txt", "share/common/c.txt"]);
    let script = std::fs::read_to_string(bundle.join("app")).unwrap();
    assert!(script.contains("DATA=\"$fracht_bundle_dir\"'/share/assets'"), "{script}");

    let other = project()
        .file("Fracht.toml", &format!("{HEAD}{BUNDLE}"))
        .file("include/app/app.hpp", "#pragma once\n")
        .file("src/main.cpp", "int main() {}\n")
        .file("tests/.keep", "")
        .file("assets/common/c.txt", "c\n")
        .file("assets/other/o.txt", "o\n")
        .build();
    let freebsd = other.install(fakecc::gcc("13.2.0").target("x86_64-unknown-freebsd14.0"));
    freebsd.link_elf();
    other.fracht("bundle").toolchain(&freebsd).assert().success().stderr_has("2 copied files");
    let bundle = other.root().join("build/dev/bundle");
    assert_eq!(files_of(&bundle), ["app", "bin/app", "share/assets/o.txt", "share/common/c.txt"]);
    let script = std::fs::read_to_string(bundle.join("app")).unwrap();
    assert!(script.contains("DATA=\"$fracht_bundle_dir\"'/share/common'"), "{script}");
}

#[test]
fn bundle_tables_are_checked_on_every_target() {
    let p = app("[[target.'cfg(windows)'.bundle.copy]]\nfrom = \"../x\"\nto = \"y\"\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("leaves the package through `..`");
    p.write("Fracht.toml", &format!("{HEAD}[target.'cfg(windows)'.bundle]\nmode = 1\n"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("unknown key `mode` under [target.'cfg(…)'.bundle]; it takes `copy` and `env`");
}

const PLIST: &str = "[features]\ngui = []\n\n\
    [[target.'cfg(os = \"macos\")'.generate]]\nname = \"plist\"\ntool = \"mkplist\"\n\
    inputs = [\"Info.plist.in\"]\nargs = [\"Info.plist.in\", \"-o\", \"${output}\"]\n\
    outputs = [\"Info.plist.h\"]\npublic = true\n\n\
    [[target.'cfg(feature = \"gui\")'.generate]]\nname = \"gui\"\ntool = \"mkplist\"\n\
    inputs = [\"Info.plist.in\"]\nargs = [\"Info.plist.in\", \"-o\", \"${output}\"]\n\
    outputs = [\"gui.h\"]\n";

fn mkplist(p: &Project) -> Generator {
    p.install_generator(fakecc::generator("mkplist"))
}

#[test]
fn a_conditional_step_exists_only_where_its_condition_holds() {
    let p = app(PLIST);
    let tool = mkplist(&p);
    let linux = p.install(fakecc::gcc("13.2.0"));
    let mac = p.install(fakecc::clang("17.0.0").target(MAC));

    p.fracht("build")
        .toolchain(&linux)
        .generators(&[&tool])
        .assert()
        .success()
        .stderr_lacks("Generating");
    assert!(tool.calls().is_empty());
    assert!(!p.root().join("build/dev/generated/app/plist").exists());

    p.fracht("build")
        .toolchain(&mac)
        .generators(&[&tool])
        .assert()
        .success()
        .stderr_has("Generating app plist");
    assert_eq!(tool.calls().len(), 1);
    assert!(p.root().join("build/dev/generated/app/plist/Info.plist.h").is_file());

    tool.clear_invocations();
    p.fracht("build --features gui")
        .toolchain(&linux)
        .generators(&[&tool])
        .assert()
        .success()
        .stderr_has("Generating app gui")
        .stderr_lacks("Generating app plist");
    assert_eq!(tool.calls().len(), 1);
    assert!(p.root().join("build/dev/generated/app/gui/gui.h").is_file());
}

#[test]
fn a_public_conditional_step_is_on_the_include_path_of_dependents() {
    let p = project()
        .file("Fracht.toml", &format!("{HEAD}[dependencies]\nlib = {{ path = \"lib\" }}\n"))
        .file("src/main.cpp", "#include <Info.plist.h>\nint main() {}\n")
        .file("include/app/app.hpp", "#pragma once\n")
        .file("tests/.keep", "")
        .file("lib/tests/.keep", "")
        .file(
            "lib/Fracht.toml",
            &format!("[package]\nname = \"lib\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n{PLIST}"),
        )
        .file("lib/include/lib/lib.hpp", "#pragma once\n")
        .file("lib/src/lib.cpp", "int lib() { return 1; }\n")
        .file("lib/Info.plist.in", "// fakegen output: #define PLIST 1\n")
        .build();
    let tool = mkplist(&p);
    let linux = p.install(fakecc::gcc("13.2.0"));
    let mac = p.install(fakecc::clang("17.0.0").target(MAC));
    let on_mac = p.fracht("build").toolchain(&mac).generators(&[&tool]).assert().success();
    assert!(on_mac.stderr().contains("Generating lib plist"), "{}", on_mac.stderr());
    let compile = mac.compilation_of("src/main.cpp").args.join(" ");
    assert!(compile.contains("/generated/lib/plist"), "{compile}");
    let on_linux = p.fracht("build").toolchain(&linux).generators(&[&tool]).assert().success();
    assert!(!on_linux.stderr().contains("Generating"), "{}", on_linux.stderr());
    let compile = linux.compilation_of("src/main.cpp").args.join(" ");
    assert!(!compile.contains("/generated/lib/plist"), "{compile}");
}

#[test]
fn step_names_are_unique_whatever_the_conditions() {
    let step = |cfg: &str| {
        format!(
            "[[target.'{cfg}'.generate]]\nname = \"x\"\ntool = \"mkplist\"\ninputs = []\noutputs = [\"x.h\"]\n\n"
        )
    };
    let p = app(&format!("{}{}", step("cfg(os = \"macos\")"), step("cfg(os = \"linux\")")));
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().failure().stderr_has(
        "[[generate]] `x` is declared under [[target.'cfg(os = \"macos\")'.generate]] and under \
         [[target.'cfg(os = \"linux\")'.generate]]\n  every step needs a name of its own across the package",
    );
}

#[test]
fn a_tool_package_of_a_conditional_step_is_built_only_where_the_step_exists() {
    let tool_main = "// fakecc generator\nint main() {}\n";
    let p = project()
        .file(
            "Fracht.toml",
            &format!(
                "{HEAD}[build-dependencies]\nschemac = {{ path = \"schemac\" }}\n\n\
                 [[target.'cfg(os = \"macos\")'.generate]]\nname = \"schema\"\ntool = \"${{bin:schemac}}\"\n\
                 inputs = [\"Info.plist.in\"]\nargs = [\"-o\", \"${{output}}\"]\noutputs = [\"s.h\"]\n"
            ),
        )
        .file("src/main.cpp", "int main() {}\n")
        .file("include/app/app.hpp", "#pragma once\n")
        .file("Info.plist.in", "x\n")
        .file("tests/.keep", "")
        .file(
            "schemac/Fracht.toml",
            "[package]\nname = \"schemac\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n",
        )
        .file("schemac/src/main.cpp", tool_main)
        .file("schemac/include/.keep", "")
        .build();
    let linux = p.install(fakecc::gcc("13.2.0"));
    let mac = p.install(fakecc::clang("17.0.0").target(MAC));
    p.fracht("build").toolchain(&linux).assert().success().stderr_lacks("schemac");
    p.fracht("build").toolchain(&mac).assert().success().stderr_has("Linking schemac");
}

const CONAN: &str = "[conan]\nconanfile = \"conanfile.txt\"\nprofile = \"profiles/default\"\n\n\
    [target.'cfg(arch = \"aarch64\")'.conan]\nprofile = \"profiles/aarch64\"\nbuild-profile = \"profiles/x86_64\"\n";

const ARM32_LINUX: &str = "arm-fake-linux-gnueabihf";

const CONAN_PER_TARGET: &str = "[conan]\nconanfile = \"conanfile.txt\"\nprofile = \"profiles/default\"\n\n\
    [target.'cfg(arch = \"aarch64\")'.conan]\nprofile = \"profiles/aarch64\"\n\n\
    [target.'cfg(arch = \"arm\")'.conan]\nprofile = \"profiles/arm\"\n";

fn conan_app(tables: &str) -> Project {
    project()
        .file("Fracht.toml", &format!("{HEAD}{tables}\n[system-dependencies]\nzlib = \">=1.3\"\n"))
        .file("conanfile.txt", "[requires]\nzlib/1.3.1\n")
        .file("include/app/app.hpp", "#pragma once\n")
        .file("tests/.keep", "")
        .file("src/main.cpp", "int main() {}\n")
        .build()
}

fn conan_command(
    p: &Project,
    command: &str,
    native: &Toolchain,
    cross: &[&Toolchain],
    conan: &Conan,
) -> Cmd {
    let cmd = p.fracht(command);
    let cmd = if command.contains("--target") { cmd.on_path(cross) } else { cmd.toolchain(native) };
    cmd.conan(conan).env("PKG_CONFIG_PATH", "").env("PKG_CONFIG_LIBDIR", "")
}

#[test]
fn conan_gets_the_profiles_of_the_target_and_each_target_keeps_its_install() {
    let p = project()
        .file("Fracht.toml", &format!("{HEAD}{CONAN}"))
        .file("conanfile.txt", "[requires]\n")
        .file("include/app/app.hpp", "#pragma once\n")
        .file("tests/.keep", "")
        .file("src/main.cpp", "int main() {}\n")
        .build();
    let native = p.install(fakecc::gcc("13.2.0").target("x86_64-pc-linux-gnu"));
    let arm = p.install(fakecc::gcc("13.2.0").cross(ARM_LINUX).target("aarch64-unknown-linux-gnu"));
    let conan = p.install_conan(fakecc::conan("2.35.0"));
    let isolated = |command: &str| conan_command(&p, command, &native, &[&arm], &conan);

    isolated("build")
        .assert()
        .success()
        .stderr_has("Installing conanfile.txt with profile profiles/default (Conan 2.35.0)");
    let out = p.root().join("build/conan").display().to_string();
    let installs = conan.installs();
    assert_eq!(installs.len(), 1);
    assert_eq!(
        installs[0].args.join(" "),
        format!(
            "install conanfile.txt -of {out} -g PkgConfigDeps -g VirtualRunEnv -g VirtualBuildEnv \
             -pr:h profiles/default -pr:b profiles/default"
        )
    );

    conan.clear_invocations();
    isolated(&format!("build --target {ARM_LINUX}")).assert().success().stderr_has(
        "Installing conanfile.txt with profile profiles/aarch64 and build profile \
             profiles/x86_64 (Conan 2.35.0)",
    );
    let out = p.root().join("build/target").join(ARM_LINUX).join("conan").display().to_string();
    let installs = conan.installs();
    assert_eq!(installs.len(), 1);
    assert_eq!(
        installs[0].args.join(" "),
        format!(
            "install conanfile.txt -of {out} -g PkgConfigDeps -g VirtualRunEnv -g VirtualBuildEnv \
             -pr:h profiles/aarch64 -pr:b profiles/x86_64"
        )
    );

    conan.clear_invocations();
    isolated(&format!("build --target {ARM_LINUX}")).assert().success();
    isolated("build").assert().success();
    assert_eq!(conan.calls(), 0, "each of the two keeps its install: nothing installs again");
}

#[test]
fn two_targets_install_into_their_own_directories() {
    let p = conan_app(CONAN_PER_TARGET);
    let native = p.install(fakecc::gcc("13.2.0").target("x86_64-pc-linux-gnu"));
    let arm = p.install(fakecc::gcc("13.2.0").cross(ARM_LINUX).target("aarch64-unknown-linux-gnu"));
    let arm32 =
        p.install(fakecc::gcc("13.2.0").cross(ARM32_LINUX).target("arm-unknown-linux-gnueabihf"));
    let conan = p.install_conan(fakecc::conan("2.35.0"));
    let run = |command: &str| conan_command(&p, command, &native, &[&arm, &arm32], &conan);
    let target_command = |triple: &str, command: &str| format!("{command} --target {triple}");
    let conan_dir = |triple: &str| {
        p.root().canonicalize().unwrap().join("build/target").join(triple).join("conan")
    };

    run("build").assert().success();
    run(&target_command(ARM_LINUX, "build")).assert().success();
    run(&target_command(ARM32_LINUX, "build")).assert().success();
    let profiles: Vec<String> = conan
        .installs()
        .iter()
        .map(|call| {
            call.args.iter().skip_while(|arg| *arg != "-pr:h").nth(1).cloned().unwrap_or_default()
        })
        .collect();
    assert_eq!(profiles, ["profiles/default", "profiles/aarch64", "profiles/arm"]);
    for triple in [ARM_LINUX, ARM32_LINUX] {
        let dir = conan_dir(triple);
        assert!(dir.join("fracht-install.json").is_file(), "{}", dir.display());
    }
    assert!(p.root().join("build/conan/fracht-install.json").is_file());

    conan.clear_invocations();
    for triple in [ARM32_LINUX, ARM_LINUX] {
        run(&target_command(triple, "build")).assert().success();
        let doctor = run(&target_command(triple, "doctor"));
        doctor.assert().success().stdout_has(&format!(
            "  conan    conanfile.txt with profile profiles/{}: installed and current in {}",
            if triple == ARM_LINUX { "aarch64" } else { "arm" },
            conan_dir(triple).display()
        ));
    }
    run("build").assert().success();
    assert!(conan.installs().is_empty(), "switching between the targets installs nothing");

    run("clean").assert().success();
    assert!(!p.root().join("build/conan").exists());
    assert!(!p.root().join("build/target").exists());
    for triple in [ARM_LINUX, ARM32_LINUX] {
        run(&target_command(triple, "build")).assert().success();
    }
    assert_eq!(conan.installs().len(), 2, "fracht clean removed both installs");
}

#[test]
fn metadata_with_a_target_names_the_directory_of_that_target() {
    let p = conan_app(CONAN_PER_TARGET);
    let native = p.install(fakecc::gcc("13.2.0").target("x86_64-pc-linux-gnu"));
    let arm = p.install(fakecc::gcc("13.2.0").cross(ARM_LINUX).target("aarch64-unknown-linux-gnu"));
    let conan = p.install_conan(fakecc::conan("2.35.0"));
    let run = |command: &str| conan_command(&p, command, &native, &[&arm], &conan);
    let root = p.root().canonicalize().unwrap();
    let found = |json: &serde_json::Value| json["system-dependencies"][0]["found"]["file"].clone();

    run("build").assert().success();
    let before = run("metadata").assert().success().stdout_json();
    assert_eq!(found(&before), format!("{}/build/conan/zlib.pc", root.display()));
    let without = run(&format!("metadata --target {ARM_LINUX}")).assert().success().stdout_json();
    assert!(found(&without).is_null(), "nothing is installed for the target yet: {without}");

    run(&format!("build --target {ARM_LINUX}")).assert().success();
    let with = run(&format!("metadata --target {ARM_LINUX}")).assert().success().stdout_json();
    assert_eq!(found(&with), format!("{}/build/target/{ARM_LINUX}/conan/zlib.pc", root.display()));
}

#[test]
fn conditional_conan_tables_are_checked_on_every_target() {
    let manifest = |tables: &str| format!("{HEAD}{tables}");
    let p = project()
        .file("Fracht.toml", &manifest("[target.'cfg(unix)'.conan]\nprofile = \"p\"\n"))
        .file("conanfile.txt", "[requires]\n")
        .file("include/app/app.hpp", "#pragma once\n")
        .file("src/main.cpp", "int main() {}\n")
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().failure().stderr_has(
        "[target.'cfg(unix)'.conan] has no [conan] to change\n  `conanfile` cannot be conditional",
    );
    p.write(
        "Fracht.toml",
        &manifest(
            "[conan]\nconanfile = \"conanfile.txt\"\n[target.'cfg(unix)'.conan]\nconanfile = \"x\"\n",
        ),
    );
    p.fracht("build").toolchain(&gcc).assert().failure().stderr_has(
        "`conanfile` cannot be made conditional; [target.'cfg(…)'.conan] takes `profile` and `build-profile`",
    );
}
