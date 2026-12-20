//! `[exports] flags` and `link-flags`: where they appear on the command lines
//! of the package itself and of everything that depends on it.

use fracht_testkit::fakecc::Invocation;
use fracht_testkit::{Project, fakecc, package, registry};

/// A library beside the project, in the fixed layout.
fn library(p: &Project, name: &str, tables: &str) {
    p.write(
        format!("../{name}/Fracht.toml"),
        &format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n\n{tables}"),
    );
    p.write(format!("../{name}/include/{name}/{name}.hpp"), "#pragma once\n");
    p.write(format!("../{name}/src/{name}.cpp"), &format!("#include \"{name}/{name}.hpp\"\n"));
}

fn joined(call: &Invocation) -> String {
    call.args.join(" ")
}

/// `app` depends on `mid`, which depends on `low`; `devlib` is a
/// development dependency of `app`. Each exports flags and link flags.
fn app_mid_low() -> Project {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dependencies]\nmid = { path = \"../mid\" }\n\n\
                    [dev-dependencies]\ndevlib = { path = \"../devlib\" }\n\n\
                    [build]\nflags = [\"-fapp-build\"]\nlink-flags = [\"-rdynamic\"]\n\n\
                    [exports]\nflags = [\"-fapp-exported\"]\nlink-flags = [\"-framework\", \"AppKit\"]\n\
                    system-libs = [\"m\"]\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    library(
        &p,
        "mid",
        "[dependencies]\nlow = { path = \"../low\" }\n\n\
         [exports]\nflags = [\"-fmid\"]\nlink-flags = [\"-framework\", \"Cocoa\"]\n",
    );
    library(
        &p,
        "low",
        "[exports]\nflags = [\"-flow\", \"-include\", \"low/low.hpp\"]\n\
         link-flags = [\"-framework\", \"Cocoa\", \"-Wl,-low\"]\n",
    );
    library(&p, "devlib", "[exports]\nflags = [\"-fdev\"]\nlink-flags = [\"-Wl,-dev\"]\n");
    p
}

#[test]
fn exported_flags_reach_the_package_and_everything_above_it_in_order() {
    let p = app_mid_low();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("test").toolchain(&gcc).assert().success();
    p.fracht("build").toolchain(&gcc).assert().success();

    // The package itself: its exported flags, then its own [build] flags.
    let low = joined(&gcc.compilation_of("low/src/low.cpp"));
    assert!(low.contains(" -flow -include low/low.hpp -MD "), "{low}");
    // A direct dependent: what it inherits first, then its own.
    let mid = joined(&gcc.compilation_of("mid/src/mid.cpp"));
    assert!(mid.contains(" -flow -include low/low.hpp -fmid -MD "), "{mid}");
    // Two levels up.
    let inherited = " -flow -include low/low.hpp -fmid -fapp-exported -fapp-build -MD ";
    for source in ["src/app.cpp", "src/main.cpp"] {
        let app = joined(&gcc.compilation_of(source));
        assert!(app.contains(inherited), "{app}");
        assert!(!app.contains("-fdev"), "{app}");
    }
    // Development dependencies reach the tests only.
    let test = joined(&gcc.compilation_of("tests/app_test.cpp"));
    let with_dev = " -flow -include low/low.hpp -fmid -fdev -fapp-exported -fapp-build -MD ";
    assert!(test.contains(with_dev), "{test}");

    let lib =
        |name: &str| p.root().join(format!("build/dev/lib/lib{name}.a")).display().to_string();
    let bin = p.root().join("build/dev/bin").display().to_string();
    let app = joined(&gcc.link_of("bin/app"));
    let expected = format!(
        "{} {} {} -framework AppKit -framework Cocoa -framework Cocoa -Wl,-low -rdynamic -lm -o {bin}/app",
        lib("app"),
        lib("mid"),
        lib("low"),
    );
    assert!(app.ends_with(&expected), "{app}");
    let tests = joined(&gcc.link_of("bin/app-tests"));
    let expected = format!(
        "{} {} {} {} -framework AppKit -Wl,-dev -framework Cocoa -framework Cocoa -Wl,-low \
         -rdynamic -lm -o {bin}/app-tests",
        lib("app"),
        lib("devlib"),
        lib("mid"),
        lib("low"),
    );
    assert!(tests.ends_with(&expected), "{tests}");

    let database = p.read("build/compile_commands.json");
    let entries: serde_json::Value = serde_json::from_str(&database).unwrap();
    let arguments = |file: &str| {
        let entry = entries
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["file"].as_str().unwrap().ends_with(file))
            .unwrap();
        let arguments = entry["arguments"].as_array().unwrap().iter();
        arguments.map(|arg| arg.as_str().unwrap().to_owned()).collect::<Vec<_>>().join(" ")
    };
    assert!(arguments("src/app.cpp").contains(inherited));
    assert!(arguments("tests/app_test.cpp").contains(with_dev));
}

#[test]
fn changed_exported_flags_rebuild_the_users() {
    let p = app_mid_low();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    let manifest = p.read("../low/Fracht.toml").replace("-flow", "-flow2");
    p.write("../low/Fracht.toml", &manifest);
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .success()
        .stderr_has("Compiling app src/app.cpp")
        .stderr_has("Compiling mid src/mid.cpp");
}

#[test]
fn package_from_a_registry_exports_what_its_archived_manifest_says() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dependencies]\ngui = \"1\"\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    let reg = registry()
        .package("gui", "1.0.0")
        .manifest_tables(
            "\n[exports]\nflags = [\"-fgui\"]\nlink-flags = [\"-framework\", \"Cocoa\"]\n",
        )
        .publish(&p);
    let index = std::fs::read_to_string(reg.dir().join("3/g/gui")).unwrap();
    assert!(!index.contains("Cocoa"), "the index does not carry exports: {index}");

    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    assert!(joined(&gcc.compilation_of("src/app.cpp")).contains(" -fgui -MD "));
    assert!(joined(&gcc.compilation_of("src/gui.cpp")).contains(" -fgui -MD "));
    let link = joined(&gcc.link_of("bin/app"));
    assert!(link.contains("/libgui.a -framework Cocoa -o "), "{link}");
}

#[test]
fn system_lib_that_is_no_library_name_is_refused() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [exports]\nsystem-libs = [\"framework Cocoa\"]\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    p.fracht("build")
        .assert()
        .failure()
        .stderr_has("error: [..]Fracht.toml: TOML parse error at line 7, column 15")
        .stderr_has(
            "the entry \"framework Cocoa\" of `exports.system-libs` contains whitespace; \
             it takes library names such as \"m\", which become -l<name>",
        )
        .stderr_has(
            "  put other linker arguments into `exports.link-flags`, one argument per entry, \
             such as link-flags = [\"-framework\", \"Cocoa\"]",
        );
}

#[test]
fn system_libs_are_linked_in_the_order_they_are_written() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dependencies]\ntls = { path = \"../tls\" }\n\n\
                    [exports]\nsystem-libs = [\"png\", \"z\"]\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    library(&p, "tls", "[exports]\nsystem-libs = [\"ssl\", \"crypto\", \"z\"]\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    let link = joined(&gcc.link_of("bin/app"));
    assert!(link.contains("libtls.a -lpng -lssl -lcrypto -lz -o "), "{link}");
}

#[test]
fn own_defines_override_what_dependencies_export() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dependencies]\nmid = { path = \"../mid\" }\n\n\
                    [build]\ndefines = [\"LOG_LEVEL=2\"]\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    library(&p, "mid", "[exports]\ndefines = [\"LOG_LEVEL=0\", \"MID_API\"]\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    let app = joined(&gcc.compilation_of("src/app.cpp"));
    assert!(app.contains(" -DLOG_LEVEL=0 -DMID_API -DLOG_LEVEL=2 "), "{app}");
}

#[test]
fn keys_meant_for_the_other_kind_of_package_are_errors() {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dependencies]\nd = { path = \"../d\" }\n";
    let p = package("app").file("Fracht.toml", manifest).build();
    library(&p, "d", "[exports]\nlibs = [\"zzz\"]\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has(
            "`libs` under [exports] has no effect, because fracht compiles this package itself, not CMake",
        )
        .stderr_has("  it names what a CMake build installs; the library fracht makes is linked without it");

    library(&p, "d", "[build]\nsystem = \"cmake\"\ninclude-dirs = [\"extra\"]\n");
    p.fracht("build").toolchain(&gcc).assert().failure().stderr_has(
        "`include-dirs` under [build] has no effect, because CMake builds this package",
    );
}
