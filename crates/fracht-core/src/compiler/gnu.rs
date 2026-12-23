//! Drivers in the manner of GCC, which compile, link and pass on to the
//! linker through one program: GCC, Clang and Apple Clang. `ar` makes the
//! archives, and the depfile of `-MD` reports the headers.

use std::path::{Path, PathBuf};

use super::{
    CodeGeneration, Compile, CompileCommand, CompilerFamily, HeaderReport, IncludeDir, Invocation,
    Language, Link, LinkKind, RunPaths, Standard, SystemLibraries, Warnings, c_string_literal,
};
use crate::libraries::{self, Soversion};
use crate::manifest::{LinkMode, OptLevel};
use crate::target::Os;
use crate::toolchain::Toolchain;
use crate::{bundle, layout};

pub struct Gnu;

/// The arguments with which a driver preprocesses its standard input as
/// `language`, which the compiler answers without writing a file.
pub fn preprocess_args(language: Language) -> [&'static str; 4] {
    ["-E", "-x", language_name(language), "-"]
}

/// The arguments that make the driver print the target it builds for.
pub const TARGET_ARGS: [&str; 1] = ["-dumpmachine"];

/// The arguments with which the driver accepts `standard_flag` only if it
/// knows the standard.
pub fn probe_args(standard_flag: &str, language: Language) -> Vec<String> {
    std::iter::once(standard_flag).chain(preprocess_args(language)).map(str::to_owned).collect()
}

fn language_name(language: Language) -> &'static str {
    match language {
        Language::C => "c",
        Language::Cxx => "c++",
    }
}

impl CompilerFamily for Gnu {
    fn standard_flags(&self, standard: Standard) -> Vec<String> {
        let names = match standard {
            Standard::C(standard) => standard.flag_names(),
            Standard::Cxx(standard) => standard.flag_names(),
        };
        names.iter().map(|name| format!("-std={name}")).collect()
    }

    fn object_file(&self, source: &str) -> String {
        format!("{source}.o")
    }

    fn static_library(&self, name: &str) -> String {
        layout::static_library(name)
    }

    fn static_library_name<'f>(&self, file: &'f str) -> Option<&'f str> {
        layout::static_library_name(file)
    }

    fn shared_library(&self, name: &str, soversion: &Soversion, os: Option<Os>) -> String {
        libraries::shared_library(name, soversion, os)
    }

    fn linker_name(&self, name: &str, os: Option<Os>) -> String {
        libraries::linker_name(name, os)
    }

    fn code_generation(&self, code: CodeGeneration) -> Vec<String> {
        let mut args = vec![optimization(code.opt_level).to_owned()];
        if code.debug_info {
            args.push("-g".to_owned());
        }
        if !code.assertions {
            args.push("-DNDEBUG".to_owned());
        }
        args
    }

    fn defines(&self, defines: &[&str]) -> Vec<String> {
        defines.iter().map(|define| format!("-D{define}")).collect()
    }

    fn compile(&self, toolchain: &Toolchain, compile: &Compile<'_>) -> CompileCommand {
        let driver = toolchain.driver(compile.language == Language::C);
        let mut args = driver.args.clone();
        args.extend(compile.standard.map(|standard| standard.flag.clone()));
        args.extend(self.code_generation(compile.code));
        if compile.position_independent {
            args.push("-fPIC".to_owned());
        }
        match compile.warnings {
            Warnings::Shown => args.extend(["-Wall".to_owned(), "-Wextra".to_owned()]),
            Warnings::Suppressed => args.push("-w".to_owned()),
        }
        for dir in compile.include_dirs {
            let (option, dir) = match *dir {
                IncludeDir::Searched(dir) => ("-I", dir),
                IncludeDir::QuotesOnly(dir) => ("-iquote", dir),
                IncludeDir::System(dir) => ("-isystem", dir),
            };
            args.extend([option.to_owned(), path_arg(dir)]);
        }
        args.extend(compile.system_flags.iter().cloned());
        args.extend(self.defines(compile.defines));
        args.extend(compile.path_defines.iter().map(|define| {
            format!("-D{}={}", define.name, c_string_literal(&define.path.to_string_lossy()))
        }));
        if compile.threads {
            args.push("-pthread".to_owned());
        }
        args.extend(compile.flags.iter().map(|&flag| flag.to_owned()));
        let depfile = compile.object.with_extension("d");
        args.extend(["-MD".to_owned(), "-MF".to_owned(), path_arg(&depfile)]);
        args.extend(
            ["-c", &path_arg(compile.source), "-o", &path_arg(compile.object)].map(str::to_owned),
        );
        CompileCommand {
            invocation: Invocation { program: driver.program.clone(), args },
            headers: HeaderReport::Depfile(depfile),
        }
    }

    fn archive(&self, toolchain: &Toolchain, output: &Path, objects: &[PathBuf]) -> Invocation {
        let mut args = vec!["rcs".to_owned(), path_arg(output)];
        args.extend(objects.iter().map(|object| path_arg(object)));
        Invocation { program: toolchain.ar.clone(), args }
    }

    fn link(&self, toolchain: &Toolchain, link: &Link<'_>) -> Invocation {
        let os = toolchain.target.target().os;
        let driver = toolchain.driver(link.language == Language::C);
        let mut args = driver.args.clone();
        if let LinkKind::SharedLibrary { file_name, .. } = link.kind {
            args.push("-shared".to_owned());
            args.push(match os {
                Some(Os::Macos) => format!("-Wl,-install_name,@rpath/{file_name}"),
                _ => format!("-Wl,-soname,{file_name}"),
            });
        }
        args.extend(link.inputs.iter().map(|input| path_arg(input)));
        args.extend(link.flags.iter().map(|&flag| flag.to_owned()));
        match link.kind {
            LinkKind::Program { mode } => {
                args.extend(link_mode(mode, link.language));
                args.extend(system_args(&link.system));
            }
            LinkKind::SharedLibrary { profile, .. } => {
                args.extend(system_args(&link.system));
                // Clang links the runtimes of its sanitizers into programs only.
                let sanitized = profile
                    .flags
                    .iter()
                    .chain(&profile.link_flags)
                    .any(|flag| flag.starts_with("-fsanitize"));
                if os != Some(Os::Macos) && !sanitized {
                    args.push("-Wl,--no-undefined".to_owned());
                }
            }
        }
        args.extend(run_path_args(&link.run_paths, os));
        args.extend(["-o".to_owned(), path_arg(link.output)]);
        Invocation { program: driver.program.clone(), args }
    }

    fn link_interface(
        &self,
        libraries: &[PathBuf],
        system: &SystemLibraries<'_>,
        run_paths: &[PathBuf],
    ) -> Vec<String> {
        let mut args: Vec<String> = libraries.iter().map(|library| path_arg(library)).collect();
        args.extend(system_args(system));
        args.extend(run_path_args(&RunPaths::Absolute(run_paths), None));
        args
    }
}

fn optimization(level: OptLevel) -> &'static str {
    match level {
        OptLevel::O0 => "-O0",
        OptLevel::O1 => "-O1",
        OptLevel::O2 => "-O2",
        OptLevel::O3 => "-O3",
        OptLevel::Size => "-Os",
    }
}

fn link_mode(mode: LinkMode, language: Language) -> Vec<String> {
    let args: &[&str] = match (mode, language) {
        (LinkMode::Dynamic, _) => &[],
        (LinkMode::StaticRuntime, Language::C) => &["-static-libgcc"],
        (LinkMode::StaticRuntime, Language::Cxx) => &["-static-libstdc++", "-static-libgcc"],
        (LinkMode::Static, _) => &["-static"],
    };
    args.iter().map(|&arg| arg.to_owned()).collect()
}

/// `-L` for each directory, the items of the `.pc` files, then the libraries by name.
fn system_args(system: &SystemLibraries<'_>) -> Vec<String> {
    let mut args: Vec<String> =
        system.search_dirs.iter().map(|dir| format!("-L{}", path_arg(dir))).collect();
    args.extend(system.link.iter().flat_map(|item| item.0.iter().cloned()));
    args.extend(system.names.iter().map(|&name| match name {
        "pthread" => "-pthread".to_owned(),
        name => format!("-l{name}"),
    }));
    args
}

fn run_path_args(run_paths: &RunPaths<'_>, os: Option<Os>) -> Vec<String> {
    let run_path = |dir: &str| format!("-Wl,-rpath,{dir}");
    match *run_paths {
        RunPaths::Absolute(dirs) => dirs.iter().map(|dir| run_path(&path_arg(dir))).collect(),
        // ld64 knows neither `-rpath-link` nor `--no-as-needed`, and needs
        // neither: dyld resolves `@rpath` through the program for every
        // library. The room in the header is for `fracht bundle`, which
        // changes the names that the program loads its libraries by.
        RunPaths::Bundle { .. } if os == Some(Os::Macos) => {
            vec![run_path(bundle::MACOS_RUN_PATH), "-Wl,-headerpad_max_install_names".to_owned()]
        }
        RunPaths::Bundle { link_dirs, libraries } => {
            let mut args = vec![run_path(bundle::RUN_PATH)];
            args.extend(link_dirs.iter().map(|dir| format!("-Wl,-rpath-link,{}", path_arg(dir))));
            // Named also where the toolchain links only what is needed.
            if !libraries.is_empty() {
                args.push("-Wl,--no-as-needed".to_owned());
                args.extend(libraries.iter().map(|library| path_arg(library)));
            }
            args
        }
    }
}

fn path_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::c_std::{CStd, CYear};
    use crate::compiler::PathDefine;
    use crate::cxx_std::{CxxStandard, CxxStd};
    use crate::manifest::Lists;
    use crate::pkg_config::LinkItem;
    use crate::target::Triple;
    use crate::toolchain::{CompilerId, Driver, StdFlag, Vendor};
    use crate::version::Version;

    fn toolchain(triple: &str) -> Toolchain {
        Toolchain {
            cxx: Driver::new("/tc/g++".into()),
            cc: Driver { program: "/tc/ccache".into(), args: vec!["gcc".to_owned()] },
            ar: "/tc/ar".into(),
            id: CompilerId { vendor: Vendor::Gcc, version: [13, 2, 0] },
            target: Triple::new(triple.to_owned()),
            cxx_std: None,
            cxx_std_gnu: None,
            c_stds: BTreeMap::new(),
        }
    }

    fn linux() -> Toolchain {
        toolchain("x86_64-pc-linux-gnu")
    }

    fn macos() -> Toolchain {
        toolchain("arm64-apple-darwin25.1.0")
    }

    fn paths(paths: &[&str]) -> Vec<PathBuf> {
        paths.iter().map(PathBuf::from).collect()
    }

    fn joined(invocation: &Invocation) -> String {
        format!("{} {}", invocation.program.display(), invocation.args.join(" "))
    }

    const DEV: CodeGeneration =
        CodeGeneration { opt_level: OptLevel::O0, debug_info: true, assertions: true };

    #[test]
    fn standards_are_asked_for_with_std_and_their_final_name_first() {
        let cxx17 = Standard::Cxx(CxxStandard::strict(CxxStd::Cxx17));
        assert_eq!(Gnu.standard_flags(cxx17), ["-std=c++17", "-std=c++1z"]);
        let gnu11 = Standard::Cxx(CxxStandard { level: CxxStd::Cxx11, gnu: true });
        assert_eq!(Gnu.standard_flags(gnu11), ["-std=gnu++11", "-std=gnu++0x"]);
        assert_eq!(
            Gnu.standard_flags(Standard::C(CStd::gnu(CYear::C99))),
            ["-std=gnu99", "-std=gnu9x"]
        );
        assert_eq!(Gnu.standard_flags(Standard::C(CStd::strict(CYear::C90))), ["-std=c89"]);
    }

    #[test]
    fn the_driver_is_asked_about_its_standard_input() {
        assert_eq!(preprocess_args(Language::Cxx), ["-E", "-x", "c++", "-"]);
        assert_eq!(probe_args("-std=c11", Language::C), ["-std=c11", "-E", "-x", "c", "-"]);
        assert_eq!(TARGET_ARGS, ["-dumpmachine"]);
    }

    #[test]
    fn files_are_named_as_on_unix() {
        assert_eq!(Gnu.object_file("src/a.cpp"), "src/a.cpp.o");
        assert_eq!(Gnu.static_library("z"), "libz.a");
        assert_eq!(Gnu.static_library_name("libz.a"), Some("z"));
        assert_eq!(Gnu.static_library_name("z.lib"), None);
        let soversion = Soversion::of(&Version::new(1, 4, 2));
        assert_eq!(Gnu.shared_library("geo", &soversion, Some(Os::Linux)), "libgeo.so.1");
        assert_eq!(Gnu.shared_library("geo", &soversion, Some(Os::Macos)), "libgeo.1.dylib");
        assert_eq!(Gnu.linker_name("geo", None), "libgeo.so");
        assert_eq!(Gnu.linker_name("geo", Some(Os::Macos)), "libgeo.dylib");
    }

    #[test]
    fn optimized_code_leaves_out_assertions() {
        assert_eq!(Gnu.code_generation(DEV), ["-O0", "-g"]);
        let release =
            CodeGeneration { opt_level: OptLevel::O2, debug_info: false, assertions: false };
        assert_eq!(Gnu.code_generation(release), ["-O2", "-DNDEBUG"]);
        let small = CodeGeneration { opt_level: OptLevel::Size, debug_info: true, ..release };
        assert_eq!(Gnu.code_generation(small), ["-Os", "-g", "-DNDEBUG"]);
        assert_eq!(Gnu.defines(&["A", "B=1"]), ["-DA", "-DB=1"]);
    }

    #[test]
    fn a_path_define_is_one_argument_with_a_c_string_literal() {
        let path = Path::new("/a b/\"q\\/app?");
        let compiled = Gnu.compile(
            &linux(),
            &Compile {
                language: Language::Cxx,
                standard: None,
                code: DEV,
                position_independent: false,
                warnings: Warnings::Shown,
                include_dirs: &[],
                system_flags: &[],
                defines: &["A=1"],
                path_defines: &[PathDefine { name: "FRACHT_BIN_APP", path }],
                threads: false,
                flags: &[],
                source: Path::new("t.cpp"),
                object: Path::new("t.o"),
            },
        );
        let args = &compiled.invocation.args;
        let wanted = r#"-DFRACHT_BIN_APP="/a b/\"q\\/app\?""#;
        let at = args.iter().position(|arg| arg == wanted);
        assert!(at > args.iter().position(|arg| arg == "-DA=1"), "{args:?}");
        assert!(at.is_some(), "{args:?}");
    }

    #[test]
    fn a_compile_has_its_standard_code_warnings_headers_flags_and_depfile_in_that_order() {
        let std = StdFlag { flag: "-std=c++17".to_owned(), complete: true };
        let (own, quoted, system) =
            (Path::new("/p/include"), Path::new("/p/src"), Path::new("/d/include"));
        let compiled = Gnu.compile(
            &linux(),
            &Compile {
                language: Language::Cxx,
                standard: Some(&std),
                code: DEV,
                position_independent: true,
                warnings: Warnings::Shown,
                include_dirs: &[
                    IncludeDir::Searched(own),
                    IncludeDir::QuotesOnly(quoted),
                    IncludeDir::System(system),
                ],
                system_flags: &["-DZ_DLL".to_owned()],
                defines: &["A=1"],
                path_defines: &[],
                threads: true,
                flags: &["-fno-rtti"],
                source: Path::new("/p/src/a.cpp"),
                object: Path::new("/o/obj/p/src/a.cpp.o"),
            },
        );
        assert_eq!(
            joined(&compiled.invocation),
            "/tc/g++ -std=c++17 -O0 -g -fPIC -Wall -Wextra -I /p/include -iquote /p/src \
             -isystem /d/include -DZ_DLL -DA=1 -pthread -fno-rtti \
             -MD -MF /o/obj/p/src/a.cpp.d -c /p/src/a.cpp -o /o/obj/p/src/a.cpp.o"
        );
        assert_eq!(compiled.headers, HeaderReport::Depfile("/o/obj/p/src/a.cpp.d".into()));
    }

    #[test]
    fn c_is_compiled_by_the_c_driver_after_its_own_arguments_and_someone_elses_code_without_warnings()
     {
        let compiled = Gnu.compile(
            &linux(),
            &Compile {
                language: Language::C,
                standard: None,
                code: DEV,
                position_independent: false,
                warnings: Warnings::Suppressed,
                include_dirs: &[],
                system_flags: &[],
                defines: &[],
                path_defines: &[],
                threads: false,
                flags: &[],
                source: Path::new("z.c"),
                object: Path::new("z.c.o"),
            },
        );
        assert_eq!(
            joined(&compiled.invocation),
            "/tc/ccache gcc -O0 -g -w -MD -MF z.c.d -c z.c -o z.c.o"
        );
    }

    #[test]
    fn an_archive_is_replaced_with_its_objects() {
        let archive = Gnu.archive(&linux(), Path::new("/o/libz.a"), &paths(&["a.o", "b.o"]));
        assert_eq!(joined(&archive), "/tc/ar rcs /o/libz.a a.o b.o");
    }

    fn system<'a>(link: &'a [LinkItem], names: &'a [&'a str]) -> SystemLibraries<'a> {
        SystemLibraries { search_dirs: &[], link, names }
    }

    #[test]
    fn a_program_links_its_inputs_flags_mode_system_libraries_and_run_paths() {
        let dirs = paths(&["/opt/z/lib"]);
        let items = [LinkItem(vec!["-framework".to_owned(), "Cocoa".to_owned()])];
        let run_paths = paths(&["/o/lib"]);
        let link = |mode, language| {
            joined(&Gnu.link(
                &linux(),
                &Link {
                    kind: LinkKind::Program { mode },
                    language,
                    inputs: &paths(&["main.o", "/o/libapp.a"]),
                    flags: &["-Wl,-z,now"],
                    system: SystemLibraries {
                        search_dirs: &dirs,
                        link: &items,
                        names: &["m", "pthread"],
                    },
                    run_paths: RunPaths::Absolute(&run_paths),
                    output: Path::new("/o/bin/app"),
                },
            ))
        };
        assert_eq!(
            link(LinkMode::Dynamic, Language::Cxx),
            "/tc/g++ main.o /o/libapp.a -Wl,-z,now -L/opt/z/lib -framework Cocoa -lm -pthread \
             -Wl,-rpath,/o/lib -o /o/bin/app"
        );
        assert!(
            link(LinkMode::StaticRuntime, Language::Cxx)
                .contains(" -Wl,-z,now -static-libstdc++ -static-libgcc -L/opt/z/lib ")
        );
        let c = link(LinkMode::StaticRuntime, Language::C);
        assert!(
            c.starts_with("/tc/ccache gcc main.o ") && c.contains(" -Wl,-z,now -static-libgcc -L"),
            "{c}"
        );
        assert!(
            link(LinkMode::Static, Language::Cxx).contains(" -Wl,-z,now -static -L/opt/z/lib ")
        );
    }

    #[test]
    fn a_program_for_a_bundle_finds_its_libraries_beside_itself() {
        let (link_dirs, libraries) = (paths(&["/opt/z/lib"]), paths(&["/opt/z/lib/libz.so.1"]));
        let link = |libraries| {
            joined(&Gnu.link(
                &linux(),
                &Link {
                    kind: LinkKind::Program { mode: LinkMode::Dynamic },
                    language: Language::Cxx,
                    inputs: &paths(&["main.o"]),
                    flags: &[],
                    system: system(&[], &[]),
                    run_paths: RunPaths::Bundle { link_dirs: &link_dirs, libraries },
                    output: Path::new("/o/bundle-bin/app"),
                },
            ))
        };
        assert_eq!(
            link(&libraries),
            "/tc/g++ main.o -Wl,-rpath,$ORIGIN/../lib -Wl,-rpath-link,/opt/z/lib \
             -Wl,--no-as-needed /opt/z/lib/libz.so.1 -o /o/bundle-bin/app"
        );
        assert_eq!(
            link(&[]),
            "/tc/g++ main.o -Wl,-rpath,$ORIGIN/../lib -Wl,-rpath-link,/opt/z/lib -o /o/bundle-bin/app"
        );
        let for_macos = joined(&Gnu.link(
            &macos(),
            &Link {
                kind: LinkKind::Program { mode: LinkMode::Dynamic },
                language: Language::Cxx,
                inputs: &paths(&["main.o"]),
                flags: &[],
                system: system(&[], &[]),
                run_paths: RunPaths::Bundle { link_dirs: &link_dirs, libraries: &libraries },
                output: Path::new("/o/bundle-bin/app"),
            },
        ));
        assert_eq!(
            for_macos,
            "/tc/g++ main.o -Wl,-rpath,@executable_path/../lib -Wl,-headerpad_max_install_names \
             -o /o/bundle-bin/app"
        );
    }

    fn shared(toolchain: &Toolchain, profile: &Lists<String>) -> String {
        joined(&Gnu.link(
            toolchain,
            &Link {
                kind: LinkKind::SharedLibrary { file_name: "libgeo.so.1", profile },
                language: Language::Cxx,
                inputs: &paths(&["geo.o", "/o/libcore.a"]),
                flags: &["-framework", "Cocoa"],
                system: system(&[], &["m"]),
                run_paths: RunPaths::Absolute(&paths(&["/o/lib"])),
                output: Path::new("/o/lib/libgeo.so.1"),
            },
        ))
    }

    #[test]
    fn a_shared_library_is_named_for_its_loader_and_has_no_undefined_symbols_on_linux() {
        assert_eq!(
            shared(&linux(), &Lists::default()),
            "/tc/g++ -shared -Wl,-soname,libgeo.so.1 geo.o /o/libcore.a -framework Cocoa -lm \
             -Wl,--no-undefined -Wl,-rpath,/o/lib -o /o/lib/libgeo.so.1"
        );
        assert_eq!(
            shared(&macos(), &Lists::default()),
            "/tc/g++ -shared -Wl,-install_name,@rpath/libgeo.so.1 geo.o /o/libcore.a \
             -framework Cocoa -lm -Wl,-rpath,/o/lib -o /o/lib/libgeo.so.1"
        );
    }

    #[test]
    fn a_sanitizer_of_the_profile_leaves_its_runtime_to_the_program() {
        for sanitized in [
            Lists { flags: vec!["-fsanitize=address".to_owned()], ..Lists::default() },
            Lists { link_flags: vec!["-fsanitize=undefined".to_owned()], ..Lists::default() },
        ] {
            assert!(!shared(&linux(), &sanitized).contains("--no-undefined"));
        }
    }

    #[test]
    fn the_link_interface_names_libraries_then_the_systems_then_run_paths() {
        let items = [LinkItem(vec!["-lz".to_owned()])];
        let args = Gnu.link_interface(
            &paths(&["/o/libcore.a"]),
            &SystemLibraries {
                search_dirs: &paths(&["/opt/z/lib"]),
                link: &items,
                names: &["pthread"],
            },
            &paths(&["/o/lib"]),
        );
        assert_eq!(args, ["/o/libcore.a", "-L/opt/z/lib", "-lz", "-pthread", "-Wl,-rpath,/o/lib"]);
    }
}
