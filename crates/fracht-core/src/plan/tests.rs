use super::*;
use crate::c_std::CYear;
use crate::manifest::{Manifest, ProfileKind};
use crate::pkg_config::LinkItem;
use crate::target::Triple;
use crate::toolchain::{CompilerId, Driver, Vendor};

fn toolchain() -> Toolchain {
    Toolchain {
        cxx: Driver::new("/tc/g++".into()),
        cc: Driver::new("/tc/gcc".into()),
        ar: "/tc/ar".into(),
        id: CompilerId { vendor: Vendor::Gcc, version: [13, 2, 0] },
        target: Triple::new("x86_64-pc-linux-gnu".to_owned()),
        cxx_std: Some(StdFlag { flag: "-std=c++17".to_owned(), complete: true }),
        cxx_std_gnu: Some(StdFlag { flag: "-std=gnu++17".to_owned(), complete: true }),
        c_stds: [(
            CStd::gnu(CYear::C99),
            StdFlag { flag: "-std=gnu99".to_owned(), complete: true },
        )]
        .into(),
    }
}

fn profile(kind: ProfileKind) -> Profile {
    let manifest = "[package]\nname = \"x\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n";
    Manifest::parse(manifest).unwrap().profile(kind)
}

fn native(name: &str) -> Unit {
    let root = PathBuf::from(format!("/work/{name}"));
    Unit {
        name: Some(name.parse().unwrap()),
        include_dirs: vec![root.join("include")],
        private_include_dirs: vec![root.join("src")],
        quote_own_includes: true,
        library_sources: vec![format!("src/{name}.cpp")],
        root,
        ..Unit::default()
    }
}

fn planned(units: &[Unit], with_tests: bool) -> BuildPlan {
    let toolchain = toolchain();
    plan(&PlanInput {
        units,
        root: 0,
        test_root: 0,
        toolchain: &toolchain,
        cxx_std: Some(CxxStd::Cxx17),
        cmake: Path::new("/tc/cmake"),
        profile: &profile(ProfileKind::Dev),
        out_dir: Path::new("/work/app/build/dev"),
        with_tests,
    })
}

fn joined(action: &Action) -> String {
    action.command.args.join(" ")
}

#[test]
fn tests_that_need_a_dependency_in_another_form_get_the_root_in_another_form_too() {
    let out_dir = Path::new("/work/app/build/dev");
    let zip = |define: &str, built_from: &str| Unit {
        out_dir: Some(dependency_out_dir(out_dir, "zip-1.0.0", &[built_from])),
        exported: Lists { defines: vec![define.to_owned()], ..Lists::default() },
        ..native("zip")
    };
    let app = Unit {
        main: Some("src/main.cpp".to_owned()),
        test_sources: vec!["tests/app_test.cpp".to_owned()],
        dependencies: vec![1],
        ..native("app")
    };
    let tested = Unit {
        dependencies: vec![2],
        dev_dependencies: vec![3],
        out_dir: Some(out_dir.join(layout::TEST_VARIANT_DIR)),
        ..app.clone()
    };
    let mock = Unit { dependencies: vec![2], ..native("mock") };
    let units = [app, zip("ZIP", "plain"), zip("ZIP_FAST", "fast"), mock, tested];
    let toolchain = toolchain();
    let dev = profile(ProfileKind::Dev);
    let input = |with_tests| PlanInput {
        units: &units,
        root: 0,
        test_root: 4,
        toolchain: &toolchain,
        cxx_std: Some(CxxStd::Cxx17),
        cmake: Path::new("/tc/cmake"),
        profile: &dev,
        out_dir,
        with_tests,
    };
    let build = plan(&input(false));
    let test = plan(&input(true));

    let outputs = |plan: &BuildPlan| -> BTreeSet<PathBuf> {
        plan.actions.iter().map(|action| action.output.clone()).collect()
    };
    assert!(outputs(&build).is_subset(&outputs(&test)), "the build's outputs stay as they are");
    let compiled = |plan: &BuildPlan, source: &str| -> Vec<String> {
        let compiles = plan.actions.iter().filter(|action| {
                matches!(&action.step, Step::Compile { source: path } if path.ends_with(source))
            });
        compiles.map(joined).collect()
    };
    let app_cpp = compiled(&test, "src/app.cpp");
    assert_eq!(app_cpp.len(), 2);
    assert!(app_cpp[0].contains("-DZIP ") && app_cpp[0].contains("build/dev/obj/app"));
    assert!(app_cpp[1].contains("-DZIP_FAST ") && app_cpp[1].contains("build/dev/test/obj/app"));
    assert!(app_cpp.iter().all(|command| command.contains("-Wall")));
    assert!(compiled(&test, "src/main.cpp")[0].contains("-DZIP "));
    let test_cpp = compiled(&test, "tests/app_test.cpp");
    assert!(test_cpp[0].contains("-DZIP_FAST ") && test_cpp[0].contains("build/dev/test/obj"));

    let program = build.programs[0].path.clone();
    assert_eq!(test.programs[0].path, program);
    let link = |plan: &BuildPlan, output: &Path| -> String {
        plan.actions.iter().find(|action| action.output == output).map(joined).unwrap()
    };
    assert!(link(&test, &program).contains("build/dev/lib/libapp.a"));
    let tests_link = link(&test, &test.tests[0].path);
    assert!(tests_link.contains("build/dev/test/lib/libapp.a"), "{tests_link}");
    assert!(tests_link.contains("libmock.a") && !tests_link.contains("build/dev/lib/libapp.a"));

    let database: serde_json::Value =
        serde_json::from_str(&crate::compdb::compile_commands(&test)).unwrap();
    let files: Vec<&str> =
        database.as_array().unwrap().iter().map(|entry| entry["file"].as_str().unwrap()).collect();
    let unique: BTreeSet<&str> = files.iter().copied().collect();
    assert_eq!(files.len(), unique.len(), "{files:?}");
    let app_entry = database
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["file"] == "/work/app/src/app.cpp")
        .unwrap();
    assert!(app_entry["output"].as_str().unwrap().starts_with("/work/app/build/dev/obj/"));
}

#[test]
fn application_compiles_archives_and_links() {
    let app = Unit { main: Some("src/main.cpp".to_owned()), ..native("app") };
    let plan = planned(&[app], false);

    let labels: Vec<String> = plan.actions.iter().map(|action| action.title()).collect();
    assert_eq!(
        labels,
        [
            "Compiling app src/app.cpp",
            "Archiving libapp.a",
            "Compiling app src/main.cpp",
            "Linking app"
        ]
    );
    assert_eq!(
        joined(&plan.actions[0]),
        "-std=c++17 -O0 -g -Wall -Wextra -iquote /work/app/include -iquote /work/app/src \
             -MD -MF /work/app/build/dev/obj/app/src/app.cpp.d \
             -c /work/app/src/app.cpp -o /work/app/build/dev/obj/app/src/app.cpp.o"
    );
    assert_eq!(
        joined(&plan.actions[1]),
        "rcs /work/app/build/dev/lib/libapp.a /work/app/build/dev/obj/app/src/app.cpp.o"
    );
    assert_eq!(
        joined(&plan.actions[3]),
        "/work/app/build/dev/obj/app/src/main.cpp.o /work/app/build/dev/lib/libapp.a -o /work/app/build/dev/bin/app"
    );
    assert_eq!(plan.actions[3].needs, [2, 1]);
    assert_eq!(
        plan.programs,
        [Executable { name: "app".to_owned(), path: "/work/app/build/dev/bin/app".into() }]
    );
}

fn generator(step: &str, files: &[&str]) -> Generator {
    let manifest = Manifest::parse(&format!(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n[[generate]]\n{step}"
    ))
    .unwrap();
    let table = &manifest.generate[0];
    let files: Vec<String> = files.iter().map(|file| (*file).to_owned()).collect();
    let runs = table
        .runs(&"app".parse().unwrap(), &files, |_| {
            Ok::<_, crate::generate::GenerateError>(Vec::new())
        })
        .unwrap();
    let program = PathBuf::from(format!("/tools/{}", table.tool));
    Generator { program, ..Generator::new(table, Path::new("/work/app"), runs) }
}

fn moc() -> Generator {
    generator(
        "name = \"moc\"\ntool = \"moc\"\nfor-each = \"include/**/*.hpp\"\n\
             args = [\"${input}\", \"-o\", \"${output}\"]\noutputs = [\"moc_${stem}.cpp\"]\n",
        &["include/app/v.hpp", "include/app/w.hpp", "src/app.cpp"],
    )
}

fn protoc() -> Generator {
    generator(
        "name = \"protoc\"\ntool = \"protoc\"\nfor-each = \"proto/*.proto\"\n\
             args = [\"--cpp_out=${output-dir}\", \"${input}\"]\n\
             outputs = [\"${stem}.pb.cc\", \"${stem}.pb.h\"]\n",
        &["proto/m.proto"],
    )
}

#[test]
fn generated_sources_are_compiled_into_the_library_and_generated_headers_come_first() {
    let app = Unit {
        main: Some("src/main.cpp".to_owned()),
        generate: vec![moc(), protoc()],
        ..native("app")
    };
    let plan = planned(&[app], false);

    let titles: Vec<String> = plan.actions.iter().map(Action::title).collect();
    assert_eq!(
        titles,
        [
            "Generating app moc include/app/v.hpp",
            "Generating app moc include/app/w.hpp",
            "Generating app protoc proto/m.proto",
            "Compiling app src/app.cpp",
            "Compiling app generated/moc/include/app/moc_v.cpp",
            "Compiling app generated/moc/include/app/moc_w.cpp",
            "Compiling app generated/protoc/proto/m.pb.cc",
            "Archiving libapp.a",
            "Compiling app src/main.cpp",
            "Linking app",
        ]
    );
    let out = "/work/app/build/dev/generated/app";
    let moc_v = &plan.actions[0];
    assert_eq!(moc_v.command.program, Path::new("/tools/moc"));
    assert_eq!(moc_v.command.cwd, Path::new("/work/app"));
    assert_eq!(joined(moc_v), format!("include/app/v.hpp -o {out}/moc/include/app/moc_v.cpp"));
    assert_eq!(
        moc_v.inputs,
        [PathBuf::from("/tools/moc"), PathBuf::from("/work/app/include/app/v.hpp")],
        "the tool is an input: a replaced one runs the step again"
    );
    assert_eq!(
        moc_v.fingerprint,
        Path::new("/work/app/build/dev/fingerprint/generated/app/moc/each/include/app/v.hpp")
    );
    let protoc = &plan.actions[2];
    assert_eq!(joined(protoc), format!("--cpp_out={out}/protoc proto/m.proto"));
    assert_eq!(
        protoc.step,
        Step::Generate {
            dir: format!("{out}/protoc").into(),
            outputs: vec![
                format!("{out}/protoc/proto/m.pb.cc").into(),
                format!("{out}/protoc/proto/m.pb.h").into()
            ],
            built: Vec::new(),
        }
    );

    let compile = |title: &str| plan.actions.iter().find(|a| a.title() == title).unwrap();
    let headers = format!("-iquote {out}/protoc -iquote {out}/protoc/proto");
    for title in ["Compiling app src/app.cpp", "Compiling app src/main.cpp"] {
        let action = compile(title);
        assert!(
            joined(action).contains(&format!("-iquote /work/app/src {headers} -MD")),
            "{}",
            joined(action)
        );
        assert_eq!(action.after, [2], "{title} waits for the generated header");
        assert!(action.needs.is_empty());
    }
    let generated = compile("Compiling app generated/moc/include/app/moc_v.cpp");
    assert_eq!(
        (generated.needs.as_slice(), generated.after.as_slice()),
        ([0].as_slice(), [2].as_slice())
    );
    assert!(joined(generated).ends_with(&format!(
            "-c {out}/moc/include/app/moc_v.cpp -o /work/app/build/dev/obj/app/generated/moc/include/app/moc_v.cpp.o"
        )));
    assert!(joined(generated).contains("-Wall -Wextra"), "with the package's own flags");
    let pb = compile("Compiling app generated/protoc/proto/m.pb.cc");
    assert_eq!((pb.needs.as_slice(), pb.after.as_slice()), ([2].as_slice(), [].as_slice()));
    let archive = compile("Archiving libapp.a");
    assert!(
        joined(archive).contains("obj/app/generated/protoc/proto/m.pb.cc.o"),
        "{}",
        joined(archive)
    );

    let database = crate::compdb::compile_commands(&plan);
    assert!(
        database.contains(&format!("\"file\": \"{out}/moc/include/app/moc_w.cpp\"")),
        "{database}"
    );
    let alone = generate::only_generation(&plan);
    let titles: Vec<String> = alone.actions.iter().map(Action::title).collect();
    assert_eq!(titles, plan.actions[..3].iter().map(Action::title).collect::<Vec<_>>());
    assert!(alone.actions.iter().all(|action| action.needs.is_empty() && action.after.is_empty()));
}

#[test]
fn package_of_headers_with_generated_sources_has_a_library_that_its_users_link() {
    let app =
        Unit { main: Some("src/main.cpp".to_owned()), dependencies: vec![1], ..native("app") };
    let widgets = Unit { library_sources: Vec::new(), generate: vec![moc()], ..native("widgets") };
    let plan = planned(&[app, widgets], false);
    let link = joined(plan.actions.last().unwrap());
    assert!(link.contains("/work/app/build/dev/lib/libwidgets.a"), "{link}");
    let app_cpp = plan.actions.iter().find(|a| a.subject == "app src/app.cpp").unwrap();
    assert!(!joined(app_cpp).contains("generated"), "generated headers are the package's own");
    let titles: Vec<String> = plan.actions.iter().map(Action::title).collect();
    assert!(titles.contains(&"Generating widgets moc include/app/v.hpp".to_owned()), "{titles:?}");
}

fn protoc_step(name: &str, public: bool, depfile: bool) -> Generator {
    let depfile = if depfile { ", \"--dependency_out=${depfile}\"" } else { "" };
    generator(
        &format!(
            "name = \"{name}\"\ntool = \"protoc\"\nfor-each = \"proto/*.proto\"\n\
             args = [\"--cpp_out=${{output-dir}}\"{depfile}, \"${{input}}\"]\n\
             outputs = [\"${{stem}}.pb.cc\", \"${{stem}}.pb.h\"]\npublic = {public}\n"
        ),
        &["proto/m.proto"],
    )
}

#[test]
fn the_directory_of_a_public_step_is_searched_by_the_users_of_the_package_after_the_step_ran() {
    let app =
        Unit { main: Some("src/main.cpp".to_owned()), dependencies: vec![1], ..native("app") };
    let proto = Unit {
        generate: vec![protoc_step("shared", true, false), protoc_step("hidden", false, false)],
        ..native("proto")
    };
    let plan = planned(&[app, proto], false);
    let titles: Vec<String> = plan.actions.iter().map(Action::title).collect();
    let step = |subject: &str| titles.iter().position(|title| title.contains(subject)).unwrap();
    let (shared, hidden) = (step("proto shared"), step("proto hidden"));
    let app_cpp = &plan.actions[step("app src/app.cpp")];
    let args = joined(app_cpp);
    let out = "/work/app/build/dev/generated/proto";
    assert!(args.contains(&format!("-isystem {out}/shared -isystem {out}/shared/proto")), "{args}");
    assert!(!args.contains("hidden"), "a private step stays private: {args}");
    assert_eq!(app_cpp.after, [shared], "waits for the public step only");
    let own = joined(&plan.actions[step("proto src/proto.cpp")]);
    assert!(own.contains(&format!("-iquote {out}/hidden")), "its own package sees both: {own}");
    assert!(own.contains(&format!("-iquote {out}/shared")), "{own}");
    assert!(hidden != shared);
}

#[test]
fn a_step_that_asks_for_a_depfile_gets_one_of_its_own_per_run_that_the_executor_reads() {
    let app = Unit { generate: vec![protoc_step("proto", false, true)], ..native("app") };
    let plan = planned(&[app], false);
    let action = &plan.actions[0];
    let depfile = "/work/app/build/dev/generated/app/proto/.depfiles/proto/m.proto.d";
    assert_eq!(action.headers, Some(HeaderReport::Depfile(depfile.into())));
    assert_eq!(
        joined(action),
        format!(
            "--cpp_out=/work/app/build/dev/generated/app/proto --dependency_out={depfile} proto/m.proto"
        )
    );
}

#[test]
fn recipe_is_compiled_without_warnings_also_as_the_root() {
    let compile_flags = |unit: Unit| {
        let plan = planned(&[unit], false);
        joined(&plan.actions[0])
    };
    let own = compile_flags(native("app"));
    assert!(own.contains("-Wall -Wextra") && !own.contains(" -w "), "{own}");
    let recipe = compile_flags(Unit { is_recipe: true, ..native("zlib") });
    assert!(recipe.contains(" -w ") && !recipe.contains("-Wall"), "{recipe}");
}

#[test]
fn program_of_c_only_is_linked_with_the_c_compiler() {
    let c_unit = |name: &str, dependencies| Unit {
        library_sources: vec![format!("src/{name}.c")],
        dependencies,
        ..native(name)
    };
    let app = Unit { main: Some("src/main.c".to_owned()), ..c_unit("app", vec![1]) };
    let linker = |units: &[Unit]| {
        let plan = planned(units, false);
        let link = plan.actions.iter().find(|a| a.step == Step::Link).unwrap();
        link.command.program.clone()
    };
    assert_eq!(linker(&[app.clone(), c_unit("zlib", vec![])]), Path::new("/tc/gcc"));
    assert_eq!(linker(&[app.clone(), native("fmt")]), Path::new("/tc/g++"));
    assert_eq!(linker(&[app.clone(), built_by_cmake("zlib", &["z"])]), Path::new("/tc/g++"));
    let cpp_main = Unit { main: Some("src/main.cpp".to_owned()), ..app.clone() };
    assert_eq!(linker(&[cpp_main, c_unit("zlib", vec![])]), Path::new("/tc/g++"));

    let args = |args: [&str; 2]| args.map(str::to_owned).to_vec();
    let toolchain = Toolchain {
        cxx: Driver { args: args(["-m32", "-cxx"]), ..toolchain().cxx },
        cc: Driver { args: args(["-m32", "-cc"]), ..toolchain().cc },
        ..toolchain()
    };
    let plan = plan(&PlanInput {
        units: &[app, c_unit("zlib", vec![])],
        root: 0,
        test_root: 0,
        toolchain: &toolchain,
        cxx_std: Some(CxxStd::Cxx17),
        cmake: Path::new("/tc/cmake"),
        profile: &profile(ProfileKind::Dev),
        out_dir: Path::new("/work/app/build/dev"),
        with_tests: false,
    });
    let link = plan.actions.iter().find(|a| a.step == Step::Link).unwrap();
    assert_eq!(link.command.args[..2], ["-m32", "-cc"], "the C compiler's own arguments");
}

fn system(include: &str, define: &str, lib: &str) -> SystemFlags {
    SystemFlags {
        include_dirs: vec![format!("/opt/{lib}/include").into()],
        compile: vec![define.to_owned()],
        link_dirs: vec![format!("/opt/{lib}/lib").into()],
        link: vec![LinkItem(vec![format!("-l{lib}")]), LinkItem(vec!["-lm".to_owned()])],
        run_paths: vec![format!("/opt/{lib}/lib").into()],
        libraries: vec![format!("/opt/{lib}/lib/lib{lib}.so").into()],
        pc_dirs: vec![format!("/opt/{lib}/lib/pkgconfig").into()],
        prefixes: vec![format!("/opt/{include}").into()],
    }
}

#[test]
fn system_dependencies_reach_the_package_and_its_users_and_link_after_its_libraries() {
    let app = Unit {
        main: Some("src/main.cpp".to_owned()),
        dependencies: vec![1],
        system_libs: vec!["dl".to_owned()],
        ..native("app")
    };
    let mid =
        Unit { dependencies: vec![2], system: system("png", "-DPNG", "png"), ..native("mid") };
    let low = Unit { system: system("z", "-DZ", "z"), ..native("low") };
    let units = [app, mid, low];
    let plan = planned(&units, false);

    let compile =
        |subject: &str| joined(plan.actions.iter().find(|a| a.subject == subject).unwrap());
    let app = compile("app src/app.cpp");
    assert!(
        app.contains(
            "-isystem /work/mid/include -isystem /work/low/include \
                 -isystem /opt/png/include -isystem /opt/z/include -DPNG -DZ"
        ),
        "{app}"
    );
    assert!(compile("low src/low.cpp").contains("-isystem /opt/z/include -DZ "));
    assert!(
        !compile("low src/low.cpp").contains("png"),
        "a package does not see what depends on it"
    );

    let link = plan.actions.last().unwrap();
    let args = joined(link);
    assert!(
        args.ends_with(
            "liblow.a -L/opt/png/lib -L/opt/z/lib -lpng -lz -lm -ldl \
                 -Wl,-rpath,/opt/png/lib -Wl,-rpath,/opt/z/lib -o /work/app/build/dev/bin/app"
        ),
        "{args}"
    );
    assert!(
        link.inputs.contains(&PathBuf::from("/opt/z/lib/libz.so")),
        "a replaced library relinks"
    );

    let toolchain = toolchain();
    let static_plan = super::plan(&PlanInput {
        units: &units,
        root: 0,
        test_root: 0,
        toolchain: &toolchain,
        cxx_std: Some(CxxStd::Cxx17),
        cmake: Path::new("/tc/cmake"),
        profile: &Profile { link: LinkMode::Static, ..profile(ProfileKind::Release) },
        out_dir: Path::new("/work/app/build/release"),
        with_tests: false,
    });
    let args = joined(static_plan.actions.last().unwrap());
    assert!(args.contains("-static -L/opt/png/lib") && !args.contains("rpath"), "{args}");
}

#[test]
fn programs_linked_for_a_bundle_find_their_libraries_beside_themselves() {
    let app =
        Unit { main: Some("src/main.cpp".to_owned()), dependencies: vec![1], ..native("app") };
    let low = Unit { system: system("z", "-DZ", "z"), ..native("low") };
    let units = [app, low];
    let build = planned(&units, false);
    assert_eq!(build.run_paths, [PathBuf::from("/opt/z/lib")]);

    let toolchain = toolchain();
    let dev = profile(ProfileKind::Dev);
    let input = PlanInput {
        units: &units,
        root: 0,
        test_root: 0,
        toolchain: &toolchain,
        cxx_std: Some(CxxStd::Cxx17),
        cmake: Path::new("/tc/cmake"),
        profile: &dev,
        out_dir: Path::new("/work/app/build/dev"),
        with_tests: true,
    };
    let libraries: BTreeMap<String, Vec<PathBuf>> =
        [("app".to_owned(), vec!["/opt/z/lib/libz.so.1".into(), "/opt/z/lib/libzdep.so.2".into()])]
            .into();
    let bundle = bundle(&input, &libraries);
    let (link, others) = bundle.actions.split_last().unwrap();
    assert_eq!(others, &build.actions[..build.actions.len() - 1], "the build's own actions");
    assert!(bundle.tests.is_empty());
    assert_eq!(link.title(), "Linking app for the bundle");
    assert!(
        joined(link).ends_with(
            "-lz -lm -Wl,-rpath,$ORIGIN/../lib -Wl,-rpath-link,/opt/z/lib \
                 -Wl,--no-as-needed /opt/z/lib/libz.so.1 /opt/z/lib/libzdep.so.2 \
                 -o /work/app/build/dev/bundle-bin/app"
        ),
        "{}",
        joined(link)
    );
    assert_eq!(link.fingerprint, Path::new("/work/app/build/dev/fingerprint/bundle-bin/app"));
    assert_eq!(bundle.programs[0].path, Path::new("/work/app/build/dev/bundle-bin/app"));

    let nothing = super::bundle(&input, &BTreeMap::new());
    let args = joined(nothing.actions.last().unwrap());
    assert!(
        args.ends_with("-Wl,-rpath-link,/opt/z/lib -o /work/app/build/dev/bundle-bin/app"),
        "{args}"
    );
}

#[test]
fn dependency_headers_are_system_includes_and_its_library_follows_its_user() {
    let app =
        Unit { main: Some("src/main.cpp".to_owned()), dependencies: vec![1], ..native("app") };
    let mid = Unit {
        dependencies: vec![2],
        exported: Lists { defines: vec!["MID_API=1".to_owned()], ..Lists::default() },
        ..native("mid")
    };
    let low = Unit { system_libs: vec!["pthread".to_owned(), "rt".to_owned()], ..native("low") };
    let plan = planned(&[app, mid, low], false);

    let compile_app = plan.actions.iter().find(|a| a.subject == "app src/app.cpp").unwrap();
    let args = joined(compile_app);
    assert!(args.contains("-isystem /work/mid/include -isystem /work/low/include"), "{args}");
    assert!(args.contains("-DMID_API=1"), "{args}");
    assert!(args.contains("-pthread"), "{args}");

    let compile_low = plan.actions.iter().find(|a| a.subject == "low src/low.cpp").unwrap();
    assert!(joined(compile_low).contains(" -w "), "dependencies are compiled without warnings");
    assert!(!joined(compile_low).contains("mid"), "a package does not see what depends on it");

    let link = joined(plan.actions.last().unwrap());
    let position = |needle: &str| link.find(needle).unwrap();
    assert!(
        position("libapp.a") < position("libmid.a") && position("libmid.a") < position("liblow.a"),
        "{link}"
    );
    assert!(link.ends_with("-pthread -lrt -o /work/app/build/dev/bin/app"), "{link}");
}

#[test]
fn a_dependency_with_warnings_is_compiled_as_the_root_is() {
    let app = Unit { dependencies: vec![1, 2], ..native("app") };
    let member = Unit { warnings: true, ..native("core") };
    let recipe = Unit { warnings: true, is_recipe: true, ..native("zlib") };
    let plan = planned(&[app, member, recipe], false);
    let compile = |subject: &str| {
        let action = plan.actions.iter().find(|a| a.subject == subject).unwrap();
        joined(action)
    };
    assert!(compile("app src/app.cpp").contains(" -Wall -Wextra "));
    assert!(compile("core src/core.cpp").contains(" -Wall -Wextra "));
    assert!(compile("zlib src/zlib.cpp").contains(" -w "), "a recipe's code is never the user's");
}

#[test]
fn tests_see_development_dependencies() {
    let app = Unit {
        test_sources: vec!["tests/app_test.cpp".to_owned()],
        dev_dependencies: vec![1],
        ..native("app")
    };
    let gtest = Unit { quote_own_includes: false, ..native("googletest") };

    let without = planned(&[app.clone(), gtest.clone()], false);
    assert!(without.tests.is_empty());
    assert!(without.actions.iter().all(|action| !action.subject.contains("googletest")));

    let with = planned(&[app, gtest], true);
    let compile_test =
        with.actions.iter().find(|a| a.subject.ends_with("tests/app_test.cpp")).unwrap();
    let args = joined(compile_test);
    assert!(args.contains("-isystem /work/googletest/include"), "{args}");
    let link = joined(with.actions.last().unwrap());
    assert!(link.contains("libapp.a") && link.contains("libgoogletest.a"), "{link}");
    assert_eq!(with.tests.len(), 1);
    assert_eq!(with.tests[0].name, "app");
    assert!(with.tests[0].path.ends_with("bin/app-tests"));
}

fn program(name: &str, sources: &[&str]) -> Program {
    let sources = sources.iter().map(|&source| source.to_owned()).collect();
    Program { name: name.parse().unwrap(), sources }
}

#[test]
fn every_program_links_the_library_and_the_dependencies() {
    let app = Unit {
        main: Some("src/main.cpp".to_owned()),
        programs: vec![
            program("pack", &["src/bin/pack/main.cpp", "src/bin/pack/util.cpp"]),
            program("zip", &["src/bin/zip/main.cpp", "src/bin/zip/util.cpp"]),
        ],
        test_sources: vec!["tests/app_test.cpp".to_owned()],
        dependencies: vec![1],
        ..native("app")
    };
    let plan = planned(&[app, native("low")], false);

    let names: Vec<(&str, &Path)> =
        plan.programs.iter().map(|p| (p.name.as_str(), p.path.as_path())).collect();
    assert_eq!(
        names,
        [
            ("app", Path::new("/work/app/build/dev/bin/app")),
            ("pack", Path::new("/work/app/build/dev/bin/pack")),
            ("zip", Path::new("/work/app/build/dev/bin/zip")),
        ]
    );
    assert!(plan.tests.is_empty(), "tests are built only when asked for");
    for name in ["app", "pack", "zip"] {
        let link = plan.actions.iter().find(|a| a.step == Step::Link && a.subject == name);
        let args = joined(link.unwrap());
        assert!(
            args.contains("/work/app/build/dev/lib/libapp.a /work/app/build/dev/lib/liblow.a"),
            "{args}"
        );
        assert!(args.ends_with(&format!("-o /work/app/build/dev/bin/{name}")), "{args}");
    }
    let pack = plan.actions.iter().find(|a| a.title() == "Linking pack").unwrap();
    assert!(joined(pack).starts_with(
        "/work/app/build/dev/obj/app/src/bin/pack/main.cpp.o \
             /work/app/build/dev/obj/app/src/bin/pack/util.cpp.o /work/app/build/dev/lib/libapp.a"
    ));

    let objects: Vec<&Path> = plan
        .actions
        .iter()
        .filter(|a| matches!(a.step, Step::Compile { .. }))
        .map(|a| a.output.as_path())
        .collect();
    let distinct: BTreeSet<&Path> = objects.iter().copied().collect();
    assert_eq!(objects.len(), distinct.len(), "{objects:?}");
    let compile = plan.actions.iter().find(|a| a.subject == "app src/bin/zip/util.cpp").unwrap();
    assert!(
        joined(compile).contains("-Wall -Wextra -iquote /work/app/include -iquote /work/app/src")
    );
}

#[test]
fn every_test_program_links_the_library_and_the_development_dependencies() {
    let app = Unit {
        programs: vec![program("tool", &["tools/tool.cpp"])],
        test_sources: vec!["tests/app_test.cpp".to_owned()],
        test_programs: vec![
            program("long", &["tests/long/a.cpp", "tests/long/b.cpp"]),
            program("io", &["tests/io.cpp"]),
        ],
        dev_dependencies: vec![1],
        ..native("app")
    };
    let gtest = Unit { quote_own_includes: false, ..native("googletest") };
    let plan = planned(&[app.clone(), gtest.clone()], true);

    let tests: Vec<(&str, &Path)> =
        plan.tests.iter().map(|t| (t.name.as_str(), t.path.as_path())).collect();
    assert_eq!(
        tests,
        [
            ("app", Path::new("/work/app/build/dev/bin/app-tests")),
            ("long", Path::new("/work/app/build/dev/bin/app-long-tests")),
            ("io", Path::new("/work/app/build/dev/bin/app-io-tests")),
        ]
    );
    for test in &plan.tests {
        let file_name = test.path.file_name().unwrap().to_string_lossy();
        let link = plan.actions.iter().find(|a| a.title() == format!("Linking {file_name}"));
        let args = joined(link.unwrap());
        assert!(args.contains("libapp.a") && args.contains("libgoogletest.a"), "{args}");
    }
    let compile = plan.actions.iter().find(|a| a.subject == "app tests/long/b.cpp").unwrap();
    assert!(joined(compile).contains("-isystem /work/googletest/include"));
    let tool = plan.actions.iter().find(|a| a.title() == "Linking tool").unwrap();
    assert!(!joined(tool).contains("googletest"), "{}", joined(tool));

    let claimed_all = Unit { test_sources: Vec::new(), ..app };
    let plan = planned(&[claimed_all, gtest], true);
    let names: Vec<&str> = plan.tests.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["long", "io"], "no default test program without its sources");
}

#[test]
fn package_with_programs_only_links_them_without_a_library() {
    let app = Unit {
        library_sources: Vec::new(),
        programs: vec![program("tool", &["src/bin/tool.cpp"])],
        ..native("app")
    };
    let plan = planned(&[app], false);
    let titles: Vec<String> = plan.actions.iter().map(Action::title).collect();
    assert_eq!(titles, ["Compiling app src/bin/tool.cpp", "Linking tool"]);
}

#[test]
fn inherited_layers_lie_between_the_profile_and_the_units_own() {
    use Layer::{Exports, Own, Profile, Test};
    let closure = [0, 1, 2];
    let compiled = [Profile, Exports(2), Exports(1), Exports(0), Own(0)];
    assert_eq!(layers(List::Flags, &closure, Role::Library), compiled);
    assert_eq!(layers(List::Defines, &closure, Role::Main), compiled);
    let mut tested = compiled.to_vec();
    tested.push(Test(0));
    assert_eq!(layers(List::Defines, &closure, Role::Test), tested);
    assert_eq!(
        layers(List::LinkFlags, &closure, Role::Main),
        [Exports(0), Exports(1), Exports(2), Profile, Own(0)]
    );
    assert!(layers(List::Flags, &[], Role::Main).is_empty());
}

fn exporting(name: &str, dependencies: Vec<usize>) -> Unit {
    Unit {
        exported: Lists {
            flags: vec![format!("-f{name}"), "-include".to_owned(), format!("{name}.h")],
            link_flags: vec!["-framework".to_owned(), format!("{name}Kit")],
            ..Lists::default()
        },
        dependencies,
        ..native(name)
    }
}

#[test]
fn exported_flags_come_deepest_first_and_link_flags_in_link_order() {
    let app = Unit {
        main: Some("src/main.cpp".to_owned()),
        test_sources: vec!["tests/t.cpp".to_owned()],
        dev_dependencies: vec![3],
        own: Lists {
            flags: vec!["-fown".to_owned()],
            link_flags: vec!["-rdynamic".to_owned()],
            ..Lists::default()
        },
        system_libs: vec!["m".to_owned()],
        ..exporting("app", vec![1])
    };
    let units = [app, exporting("mid", vec![2]), exporting("low", vec![]), exporting("gt", vec![])];
    let plan = planned(&units, true);
    let args = |subject: &str| {
        let action = plan.actions.iter().find(|a| a.subject == subject).unwrap();
        joined(action)
    };
    let tail = |args: String, from: &str| args[args.find(from).unwrap()..].to_owned();

    let own = tail(args("app src/app.cpp"), "-flow");
    assert!(
        own.starts_with("-flow -include low.h -fmid -include mid.h -fapp -include app.h -fown -MD"),
        "{own}"
    );
    assert!(!own.contains("-fgt"), "development dependencies are for tests only: {own}");
    let mid = tail(args("mid src/mid.cpp"), "-flow");
    assert!(mid.starts_with("-flow -include low.h -fmid -include mid.h -MD"), "{mid}");
    let test = tail(args("app tests/t.cpp"), "-flow");
    assert!(
        test.starts_with("-flow -include low.h -fmid -include mid.h -fgt -include gt.h -fapp"),
        "{test}"
    );

    let link_of = |name: &str| {
        let action = plan.actions.iter().find(|a| a.subject == name).unwrap();
        tail(joined(action), "-framework")
    };
    assert_eq!(
        link_of("app"),
        "-framework appKit -framework midKit -framework lowKit -rdynamic -lm \
             -o /work/app/build/dev/bin/app"
    );
    assert_eq!(
        link_of("app-tests"),
        "-framework appKit -framework gtKit -framework midKit -framework lowKit -rdynamic -lm \
             -o /work/app/build/dev/bin/app-tests"
    );
}

#[test]
fn defines_come_deepest_first_and_the_packages_own_last() {
    let level = |name: &str| vec![format!("LEVEL={name}")];
    let defines = |name: &str| Lists { defines: level(name), ..Lists::default() };
    let t = Unit {
        dependencies: vec![1, 2],
        exported: defines("t-exported"),
        own: defines("t"),
        ..native("t")
    };
    let a = Unit { dependencies: vec![3], exported: defines("a"), ..native("a") };
    let b = Unit { dependencies: vec![3], exported: defines("b"), ..native("b") };
    let d = Unit { exported: defines("d"), ..native("d") };
    let plan = planned(&[t, a, b, d], false);
    let compile = plan.actions.iter().find(|a| a.subject == "t src/t.cpp").unwrap();
    assert!(
        joined(compile).contains("-DLEVEL=d -DLEVEL=a -DLEVEL=b -DLEVEL=t-exported -DLEVEL=t -MD"),
        "{}",
        joined(compile)
    );
}

#[test]
fn system_libs_keep_the_order_they_are_written_in_and_their_last_place() {
    let libs = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect();
    let app = Unit {
        main: Some("src/main.cpp".to_owned()),
        dependencies: vec![1, 2],
        system_libs: libs(&["png", "z"]),
        ..native("app")
    };
    let tls =
        Unit { dependencies: vec![2], system_libs: libs(&["ssl", "crypto", "z"]), ..native("tls") };
    let low = Unit { system_libs: libs(&["pthread", "crypto", "dl"]), ..native("low") };
    let plan = planned(&[app, tls, low], false);
    let link = joined(plan.actions.last().unwrap());
    assert!(
        link.ends_with("-lpng -lssl -lz -pthread -lcrypto -ldl -o /work/app/build/dev/bin/app"),
        "{link}"
    );
}

#[test]
fn profile_settings_and_test_settings_have_their_place_on_every_command_line() {
    let toolchain = toolchain();
    let manifest = "[package]\nname = \"x\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\
                        [profile.dev]\ndefines = [\"CHECKED\"]\nflags = [\"-fsanitize=address\"]\n\
                        link-flags = [\"-fsanitize=address\", \"-fuse-ld=gold\"]\n";
    let profile = Manifest::parse(manifest).unwrap().profile(ProfileKind::Dev);
    let mut app = Unit {
        main: Some("src/main.cpp".to_owned()),
        test_sources: vec!["tests/t.cpp".to_owned()],
        test_programs: vec![program("long", &["tests/long.cpp"])],
        own: Lists {
            defines: vec!["OWN".to_owned()],
            flags: vec!["-fown".to_owned()],
            link_flags: vec!["-rdynamic".to_owned()],
        },
        test: Lists {
            defines: vec!["DATA=\"/work/app/tests/data\"".to_owned()],
            flags: vec!["-ftest".to_owned()],
            ..Lists::default()
        },
        ..exporting("app", vec![1, 2])
    };
    app.exported.defines = vec!["APP_API".to_owned()];
    let mut low = exporting("low", vec![]);
    low.exported.defines = vec!["LOW".to_owned()];
    let units = [app, low, built_by_cmake("fmt", &["fmt"])];
    let plan = plan(&PlanInput {
        units: &units,
        root: 0,
        test_root: 0,
        toolchain: &toolchain,
        cxx_std: Some(CxxStd::Cxx17),
        cmake: Path::new("/tc/cmake"),
        profile: &profile,
        out_dir: Path::new("/work/app/build/dev"),
        with_tests: true,
    });
    let args = |subject: &str| joined(plan.actions.iter().find(|a| a.subject == subject).unwrap());
    let from = |args: String, from: &str| args[args.find(from).unwrap()..].to_owned();

    let library = args("app src/app.cpp");
    assert!(
        library.contains("-iquote /work/app/include -iquote /work/app/src -isystem"),
        "{library}"
    );
    assert_eq!(
        from(library, "-DCHECKED"),
        "-DCHECKED -DLOW -DAPP_API -DOWN -fsanitize=address -flow -include low.h -fapp -include app.h \
             -fown -MD -MF /work/app/build/dev/obj/app/src/app.cpp.d \
             -c /work/app/src/app.cpp -o /work/app/build/dev/obj/app/src/app.cpp.o"
    );
    for test in ["app tests/t.cpp", "app tests/long.cpp"] {
        let test = args(test);
        assert!(
            test.contains(
                "-iquote /work/app/include -iquote /work/app/src -iquote /work/app/tests -isystem"
            ),
            "{test}"
        );
        let tail = from(test, "-DCHECKED");
        assert!(
            tail.starts_with(
                "-DCHECKED -DLOW -DAPP_API -DOWN -DDATA=\"/work/app/tests/data\" \
                     -DFRACHT_BIN_APP=\"/work/app/build/dev/bin/app\" -fsanitize=address \
                     -flow -include low.h -fapp -include app.h -fown -ftest -MD"
            ),
            "{tail}"
        );
    }
    let dependency = args("low src/low.cpp");
    assert!(dependency.contains(" -w -iquote /work/low/include -iquote /work/low/src -DCHECKED -DLOW -fsanitize=address -flow"), "{dependency}");
    assert!(!dependency.contains("tests") && !dependency.contains("-ftest"), "{dependency}");

    for program in ["app", "app-tests", "app-long-tests"] {
        let link = from(args(program), "-framework");
        assert!(
            link.contains(
                "-framework appKit -framework lowKit -fsanitize=address -fuse-ld=gold -rdynamic -o"
            ),
            "{link}"
        );
    }

    let configure = plan.actions.iter().find(|a| a.title() == "Configuring fmt").unwrap();
    let toolchain_file = &written_by(configure)[0].contents;
    for line in [
        "set(CMAKE_CXX_FLAGS_RELEASE \"-O0 -g -DCHECKED -fsanitize=address\" CACHE STRING \"\" FORCE)",
        "set(CMAKE_EXE_LINKER_FLAGS_RELEASE \"-fsanitize=address -fuse-ld=gold\" CACHE STRING \"\" FORCE)",
    ] {
        assert!(toolchain_file.contains(line), "{line} is missing in {toolchain_file}");
    }
}

#[test]
fn release_static_build_and_c_sources() {
    let toolchain = toolchain();
    let manifest = "[package]\nname = \"x\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n[profile.release]\nlink = \"static\"\n";
    let app = Unit {
        main: Some("src/main.cpp".to_owned()),
        library_sources: vec!["src/legacy.c".to_owned()],
        ..native("app")
    };
    let plan = plan(&PlanInput {
        units: &[app],
        root: 0,
        test_root: 0,
        toolchain: &toolchain,
        cxx_std: Some(CxxStd::Cxx17),
        cmake: Path::new("/tc/cmake"),
        profile: &Manifest::parse(manifest).unwrap().profile(ProfileKind::Release),
        out_dir: Path::new("/out"),
        with_tests: false,
    });
    let compile_c = &plan.actions[0];
    assert_eq!(compile_c.command.program, Path::new("/tc/gcc"));
    assert!(
        joined(compile_c).starts_with("-O2 -DNDEBUG"),
        "no C++ standard flag for C: {}",
        joined(compile_c)
    );
    assert!(joined(plan.actions.last().unwrap()).contains(" -static "));
}

#[test]
fn c_sources_get_their_packages_standard_and_cxx_sources_the_graphs() {
    let gnu99 = Some(CStd::gnu(CYear::C99));
    let app = Unit {
        main: Some("src/main.cpp".to_owned()),
        library_sources: vec!["src/legacy.c".to_owned()],
        dependencies: vec![1],
        c_std: gnu99,
        ..native("app")
    };
    let zlib = Unit { library_sources: vec!["src/zlib.c".to_owned()], ..native("zlib") };
    let plan = planned(&[app, zlib], false);
    let args = |subject: &str| {
        let action = plan.actions.iter().find(|a| a.subject == subject).unwrap();
        joined(action)
    };
    assert!(args("app src/legacy.c").starts_with("-std=gnu99 -O0"), "{}", args("app src/legacy.c"));
    assert!(args("app src/main.cpp").starts_with("-std=c++17 -O0"));
    assert!(args("zlib src/zlib.c").starts_with("-O0"), "a unit without c-std gets no flag");
}

#[test]
fn cxx_sources_get_the_graphs_level_in_their_units_dialect() {
    let gnu17 = Some(CxxStandard { level: CxxStd::Cxx17, gnu: true });
    let app =
        Unit { main: Some("src/main.cpp".to_owned()), dependencies: vec![1], ..native("app") };
    let low = Unit { cxx_std: gnu17, ..native("low") };
    let plan = planned(&[app.clone(), low.clone()], false);
    let args = |plan: &BuildPlan, subject: &str| {
        let action = plan.actions.iter().find(|a| a.subject == subject).unwrap();
        joined(action)
    };
    assert!(args(&plan, "low src/low.cpp").starts_with("-std=gnu++17 -O0"));
    assert!(args(&plan, "app src/app.cpp").starts_with("-std=c++17 -O0"));
    assert!(args(&plan, "app src/main.cpp").starts_with("-std=c++17 -O0"));

    let gnu_app = Unit { cxx_std: gnu17, ..app };
    let plan = planned(&[gnu_app, Unit { cxx_std: None, ..low }], false);
    assert!(args(&plan, "app src/main.cpp").starts_with("-std=gnu++17 -O0"));
    assert!(args(&plan, "low src/low.cpp").starts_with("-std=c++17 -O0"));
}

#[test]
fn unit_with_its_own_output_directory_is_built_there() {
    let app = Unit {
        test_sources: vec!["tests/t.cpp".to_owned()],
        dev_dependencies: vec![1],
        ..native("app")
    };
    let out_dir = Path::new("/work/app/build/dev");
    let gtest_dir = dependency_out_dir(out_dir, "googletest-1.18.0", &["gcc 13", "-O0"]);
    let gtest = Unit { out_dir: Some(gtest_dir.clone()), ..native("googletest") };
    let plan = planned(&[app, gtest], true);

    let mut own = plan.actions.iter().filter(|action| action.package == "googletest");
    let (compile, archive) = (own.next().unwrap(), own.next().unwrap());
    assert_eq!(compile.title(), "Compiling googletest src/googletest.cpp");
    assert_eq!(compile.output, gtest_dir.join("obj/googletest/src/googletest.cpp.o"));
    assert_eq!(
        compile.fingerprint,
        gtest_dir.join("fingerprint/obj/googletest/src/googletest.cpp.o")
    );
    assert_eq!(archive.output, gtest_dir.join("lib/libgoogletest.a"));
    let library = gtest_dir.join("lib/libgoogletest.a");
    assert!(joined(plan.actions.last().unwrap()).contains(&path_arg(&library)));
}

#[test]
fn dependency_directory_is_named_after_what_the_dependency_is_built_from() {
    let out_dir = Path::new("/work/app/build/dev");
    let dir = |built_from: &[&str]| dependency_out_dir(out_dir, "fmt-10.2.1", built_from);
    let name = dir(&["gcc 13", "-O0"]).strip_prefix(out_dir).unwrap().to_owned();
    let name = name.to_string_lossy().into_owned();
    let key = name.strip_prefix("deps/fmt-10.2.1-").unwrap();
    assert!(key.len() == 16 && key.bytes().all(|byte| byte.is_ascii_hexdigit()), "{name}");

    assert_eq!(dir(&["gcc 13", "-O0"]), dir(&["gcc 13", "-O0"]));
    assert_ne!(dir(&["gcc 13", "-O0"]), dir(&["gcc 14", "-O0"]));
    assert_ne!(dir(&["gcc 13", "-O0"]), dir(&["gcc 13", "-O2"]));
    assert_ne!(dir(&["ab", "c"]), dir(&["a", "bc"]));
}

#[test]
fn header_only_package_has_no_library() {
    let app = Unit {
        main: Some("src/main.cpp".to_owned()),
        library_sources: Vec::new(),
        ..native("app")
    };
    let plan = planned(&[app], false);
    assert!(plan.actions.iter().all(|action| action.step != Step::Archive));
}

fn written_by(configure: &Action) -> &[GeneratedFile] {
    match &configure.step {
        Step::CMakeConfigure { files, .. } => files,
        other => panic!("{other:?} is not a configuration"),
    }
}

fn built_by_cmake(name: &str, libs: &[&str]) -> Unit {
    Unit {
        name: Some(name.parse().unwrap()),
        root: format!("/src/{name}").into(),
        cmake: Some(CMakeBuild {
            source_dir: format!("/src/{name}").into(),
            options: vec![("FMT_DOC".to_owned(), "OFF".to_owned())],
            libs: libs.iter().map(|&lib| lib.to_owned()).collect(),
            include_dirs: vec!["include".to_owned()],
            inputs: vec!["CMakeLists.txt".to_owned()],
            ..CMakeBuild::default()
        }),
        ..Unit::default()
    }
}

#[test]
fn cmake_package_is_configured_built_and_linked() {
    let app =
        Unit { main: Some("src/main.cpp".to_owned()), dependencies: vec![1], ..native("app") };
    let plan = planned(&[app, built_by_cmake("fmt", &["fmt"])], false);
    let base = "/work/app/build/dev/cmake/fmt";

    let (configure, build) = (&plan.actions[0], &plan.actions[1]);
    assert_eq!(
        (configure.title(), build.title()),
        ("Configuring fmt".into(), "Building fmt".into())
    );
    assert_eq!(configure.command.program, Path::new("/tc/cmake"));
    assert_eq!(configure.command.cwd, Path::new(&format!("{base}/build")));
    assert_eq!(
        joined(configure),
        format!(
            "/src/fmt -DFMT_DOC=OFF -DCMAKE_TOOLCHAIN_FILE={base}/toolchain.cmake \
                 -DCMAKE_INSTALL_PREFIX={base}/prefix -DCMAKE_BUILD_TYPE=Release"
        )
    );
    assert_eq!(configure.output, Path::new(&format!("{base}/build/CMakeCache.txt")));
    assert_eq!(joined(build), format!("--build {base}/build --target install"));
    assert_eq!(build.output, Path::new(&format!("{base}/prefix/lib/libfmt.a")));
    assert_eq!(build.needs, [0]);
    let fingerprints = "/work/app/build/dev/fingerprint/cmake/fmt";
    assert_eq!(configure.fingerprint, Path::new(&format!("{fingerprints}/configure")));
    assert_eq!(build.fingerprint, Path::new(&format!("{fingerprints}/build")));

    let files = written_by(configure);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, Path::new(&format!("{base}/toolchain.cmake")));
    assert!(files[0].contents.contains("set(CMAKE_CXX_FLAGS_RELEASE \"-O0 -g\""));

    let compile = plan.actions.iter().find(|a| a.subject == "app src/app.cpp").unwrap();
    assert!(joined(compile).contains(&format!("-isystem {base}/prefix/include")));
    assert!(compile.needs.is_empty());
    assert_eq!(compile.after, [1], "the headers are installed before they are read");
    let link = plan.actions.last().unwrap();
    assert!(joined(link).contains(&format!("libapp.a {base}/prefix/lib/libfmt.a")));
    assert!(link.needs.contains(&1));
}

fn with_modules(mut unit: Unit, modules: &[&str]) -> Unit {
    if let Some(build) = &mut unit.cmake {
        build.pkg_config = modules.iter().map(|module| module.parse().unwrap()).collect();
    }
    unit
}

#[test]
fn a_package_whose_modules_name_its_libraries_is_installed_before_they_are_known() {
    let app =
        Unit { main: Some("src/main.cpp".to_owned()), dependencies: vec![1], ..native("app") };
    let fmt = with_modules(built_by_cmake("fmt", &[]), &["fmt"]);
    assert!(has_code(&fmt));
    let plan = planned(&[app.clone(), fmt.clone()], false);
    let build = plan.actions.iter().find(|a| a.title() == "Building fmt").unwrap();
    assert!(matches!(build.step, Step::CMakeBuild { pkg_config: true, .. }));
    assert_eq!(
        build.output,
        Path::new("/work/app/build/dev/cmake/fmt/build/install_manifest.txt"),
        "what the install holds is not known yet, and the same output is named after it"
    );

    let mut known = fmt;
    if let Some(build) = &mut known.cmake {
        build.libs = vec!["fmt".to_owned()];
        build.resolved = true;
    }
    let plan = planned(&[app, known], false);
    let build = plan.actions.iter().find(|a| a.title() == "Building fmt").unwrap();
    assert_eq!(build.output, Path::new("/work/app/build/dev/cmake/fmt/build/install_manifest.txt"));
    let link = plan.actions.last().unwrap();
    assert!(joined(link).contains("/work/app/build/dev/cmake/fmt/prefix/lib/libfmt.a"));
}

#[test]
fn what_the_modules_name_goes_before_what_is_listed_and_nothing_twice() {
    let mut unit = with_modules(built_by_cmake("abseil", &["extra", "absl_base"]), &["absl_hash"]);
    unit.exported.defines = vec!["LISTED".to_owned()];
    unit.system_libs = vec!["rt".to_owned()];
    let exports = InstalledExports {
        libs: vec!["absl_hash".to_owned(), "absl_base".to_owned()],
        defines: vec!["LISTED".to_owned(), "FOUND".to_owned()],
        system_libs: vec!["pthread".to_owned(), "rt".to_owned()],
        include_dirs: vec!["include".to_owned(), "include/abseil".to_owned()],
        link_flags: vec!["-framework".to_owned(), "Cocoa".to_owned()],
        ..InstalledExports::default()
    };
    take_installed_exports(&mut unit, &exports);
    let build = unit.cmake.as_ref().unwrap();
    assert_eq!(build.libs, ["absl_hash", "absl_base", "extra"]);
    assert_eq!(build.include_dirs, ["include", "include/abseil"]);
    assert!(build.resolved);
    assert_eq!(unit.exported.defines, ["LISTED", "FOUND"]);
    assert_eq!(unit.system_libs, ["rt", "pthread"]);
    assert_eq!(unit.exported.link_flags, ["-framework", "Cocoa"]);
}

#[test]
fn only_the_installs_that_are_asked_for_are_kept_with_what_they_wait_for() {
    let app =
        Unit { main: Some("src/main.cpp".to_owned()), dependencies: vec![1, 2], ..native("app") };
    let spdlog =
        Unit { dependencies: vec![2], ..with_modules(built_by_cmake("spdlog", &[]), &["spdlog"]) };
    let fmt = built_by_cmake("fmt", &["fmt"]);
    let plan = planned(&[app, spdlog, fmt], false);

    let part = only_installing(&plan, &["spdlog"]);
    let titles: Vec<String> = part.actions.iter().map(Action::title).collect();
    assert_eq!(
        titles,
        ["Configuring fmt", "Building fmt", "Configuring spdlog", "Building spdlog"]
    );
    for (index, action) in part.actions.iter().enumerate() {
        assert!(action.needs.iter().chain(&action.after).all(|&need| need < index), "{action:?}");
    }
    assert_eq!(part.actions[2].needs, [1], "the configuration of spdlog waits for fmt");
    assert_eq!(part.actions[3].needs, [2]);
    assert_eq!(
        cmake_prefix(&part, "spdlog"),
        Some(Path::new("/work/app/build/dev/cmake/spdlog/prefix"))
    );
    assert_eq!(cmake_prefix(&part, "other"), None);
    assert!(only_installing(&plan, &["app"]).actions.is_empty());
}

#[test]
fn cmake_project_in_a_subdirectory_is_configured_from_there() {
    let mut zstd = built_by_cmake("zstd", &["zstd"]);
    if let Some(build) = &mut zstd.cmake {
        build.source_dir = "/src/zstd/build/cmake".into();
    }
    let plan = planned(&[zstd], false);
    let configure = &plan.actions[0];
    assert_eq!(configure.command.args[0], "/src/zstd/build/cmake");
    assert_eq!(configure.inputs, [Path::new("/src/zstd/build/cmake/CMakeLists.txt")]);
}

#[test]
fn cmake_package_finds_its_dependencies() {
    let app = Unit { dependencies: vec![1], ..native("app") };
    let spdlog = Unit {
        dependencies: vec![2, 3],
        exported: Lists {
            flags: vec!["-fspdlog".to_owned()],
            link_flags: vec!["-framework".to_owned(), "spdlogKit".to_owned()],
            ..Lists::default()
        },
        ..built_by_cmake("spdlog", &["spdlog"])
    };
    let fmt_dir = "/work/app/build/dev/deps/fmt-10.2.1-0123456789abcdef";
    let fmt = Unit { out_dir: Some(fmt_dir.into()), ..built_by_cmake("fmt", &[]) };
    let zlib = Unit {
        system_libs: vec!["m".to_owned()],
        exported: Lists {
            defines: vec!["ZLIB_CONST".to_owned()],
            flags: vec!["-fzlib".to_owned()],
            link_flags: vec!["-framework".to_owned(), "zlibKit".to_owned()],
        },
        ..native("zlib")
    };
    let plan = planned(&[app, spdlog, fmt, zlib], false);
    let base = "/work/app/build/dev/cmake/spdlog";

    let configure = plan.actions.iter().find(|a| a.title() == "Configuring spdlog").unwrap();
    let files = written_by(configure);
    let toolchain = files.iter().find(|f| f.path.ends_with("toolchain.cmake")).unwrap();
    let prefixes = format!("{base}/deps;{fmt_dir}/cmake/fmt/prefix");
    assert!(toolchain.contents.contains(&format!("set(CMAKE_PREFIX_PATH \"{prefixes}\")")));

    let config = format!("{base}/deps/lib/cmake/zlib/zlib-config.cmake");
    let described = files.iter().find(|file| file.path == Path::new(&config)).unwrap();
    for line in [
        "IMPORTED_LOCATION \"/work/app/build/dev/lib/libzlib.a\"",
        "INTERFACE_INCLUDE_DIRECTORIES \"/work/zlib/include\"",
        "INTERFACE_COMPILE_DEFINITIONS \"ZLIB_CONST\"",
        "INTERFACE_LINK_LIBRARIES \"-lm\"",
    ] {
        assert!(described.contents.contains(line), "{line} is missing in {}", described.contents);
    }

    assert!(
        toolchain.contents.contains("set(CMAKE_CXX_FLAGS \"-std=c++17 -fzlib -fspdlog\""),
        "{}",
        toolchain.contents
    );
    let link_flags = "\"-framework spdlogKit -framework zlibKit\" CACHE STRING \"\" FORCE)";
    assert!(
        toolchain.contents.contains(&format!("CMAKE_CXX_STANDARD_LIBRARIES {link_flags}")),
        "{}",
        toolchain.contents
    );
    let compile = plan.actions.iter().find(|a| a.subject == "app src/app.cpp").unwrap();
    assert!(joined(compile).contains(" -fzlib -fspdlog -MD "), "{}", joined(compile));

    let needed: Vec<String> =
        configure.needs.iter().map(|&need| plan.actions[need].title()).collect();
    assert_eq!(needed, ["Archiving libzlib.a", "Building fmt"]);

    let headers_only = plan.actions.iter().find(|a| a.title() == "Building fmt").unwrap();
    assert_eq!(
        headers_only.output,
        Path::new(&format!("{fmt_dir}/cmake/fmt/build/install_manifest.txt"))
    );
}

#[test]
fn cmake_package_is_told_the_public_generated_headers_of_a_native_dependency() {
    let app = Unit { dependencies: vec![1], ..native("app") };
    let lib = Unit { dependencies: vec![2], ..built_by_cmake("lib", &["lib"]) };
    let proto = Unit {
        library_sources: Vec::new(),
        generate: vec![protoc_step("shared", true, false)],
        ..native("proto")
    };
    let plan = planned(&[app, lib, proto], false);
    let configure = plan.actions.iter().find(|a| a.title() == "Configuring lib").unwrap();
    let base = "/work/app/build/dev/cmake/lib";
    let config = format!("{base}/deps/lib/cmake/proto/proto-config.cmake");
    let described = written_by(configure).iter().find(|f| f.path == Path::new(&config)).unwrap();
    let out = "/work/app/build/dev/generated/proto/shared";
    let dirs = format!("INTERFACE_INCLUDE_DIRECTORIES \"/work/proto/include;{out};{out}/proto\"");
    assert!(described.contents.contains(&dirs), "{}", described.contents);
    let needed: Vec<String> =
        configure.needs.iter().map(|&need| plan.actions[need].title()).collect();
    assert!(needed.contains(&"Generating proto shared proto/m.proto".to_owned()), "{needed:?}");
}

fn shared(unit: Unit, version: &str) -> Unit {
    Unit { shared: Some(Soversion::of(&version.parse().unwrap())), ..unit }
}

#[test]
fn a_shared_package_is_linked_from_its_objects_and_what_it_depends_on_and_programs_load_it() {
    // app -> geometry (shared) -> zlib; geometry -> mesh (shared)
    let app =
        Unit { main: Some("src/main.cpp".to_owned()), dependencies: vec![1], ..native("app") };
    let geometry = Unit {
        dependencies: vec![2, 3],
        library_sources: vec!["src/a.cpp".to_owned(), "src/b.cpp".to_owned()],
        system_libs: vec!["m".to_owned()],
        ..shared(native("geometry"), "1.4.2")
    };
    let zlib = Unit { system: system("z", "-DZ", "z"), ..native("zlib") };
    let mesh_dir = "/work/app/build/dev/deps/mesh-0.3.1-0123456789abcdef";
    let mesh = Unit { out_dir: Some(mesh_dir.into()), ..shared(native("mesh"), "0.3.1") };
    let units = [app, geometry, zlib, mesh];
    let plan = planned(&units, false);

    let titles: Vec<String> = plan.actions.iter().map(Action::title).collect();
    assert_eq!(
        titles,
        [
            "Compiling zlib src/zlib.cpp",
            "Archiving libzlib.a",
            "Compiling mesh src/mesh.cpp",
            "Linking libmesh.so.0.3",
            "Compiling geometry src/a.cpp",
            "Compiling geometry src/b.cpp",
            "Linking libgeometry.so.1",
            "Compiling app src/app.cpp",
            "Archiving libapp.a",
            "Compiling app src/main.cpp",
            "Linking app",
        ]
    );
    for action in plan.actions.iter().filter(|a| matches!(a.step, Step::Compile { .. })) {
        assert!(joined(action).starts_with("-std=c++17 -O0 -g -fPIC "), "{}", joined(action));
    }
    let lib = "/work/app/build/dev/lib";
    let geometry = &plan.actions[6];
    assert_eq!(geometry.package, "geometry");
    assert_eq!(geometry.command.program, Path::new("/tc/g++"));
    assert_eq!(
        joined(geometry),
        format!(
            "-shared -Wl,-soname,libgeometry.so.1 \
                 /work/app/build/dev/obj/geometry/src/a.cpp.o /work/app/build/dev/obj/geometry/src/b.cpp.o \
                 {mesh_dir}/lib/libmesh.so.0.3 {lib}/libzlib.a \
                 -L/opt/z/lib -lz -lm -lm -Wl,--no-undefined \
                 -Wl,-rpath,{mesh_dir}/lib -Wl,-rpath,/opt/z/lib \
                 -o {lib}/libgeometry.so.1"
        )
    );
    assert_eq!(geometry.needs, [4, 5, 3, 1]);
    assert_eq!(geometry.inputs[4], Path::new("/opt/z/lib/libz.so"), "a replaced one relinks");
    assert_eq!(geometry.output, Path::new(&format!("{lib}/libgeometry.so.1")));
    assert_eq!(
        geometry.fingerprint,
        Path::new("/work/app/build/dev/fingerprint/lib/libgeometry.so.1")
    );

    let link = plan.actions.last().unwrap();
    assert_eq!(
        joined(link),
        format!(
            "/work/app/build/dev/obj/app/src/main.cpp.o {lib}/libapp.a {lib}/libgeometry.so.1 \
                 {mesh_dir}/lib/libmesh.so.0.3 -L/opt/z/lib -lz -lm -lm \
                 -Wl,-rpath,{lib} -Wl,-rpath,{mesh_dir}/lib -Wl,-rpath,/opt/z/lib \
                 -o /work/app/build/dev/bin/app"
        ),
        "zlib is inside libgeometry and not linked again"
    );
    assert_eq!(link.needs, [9, 8, 6, 3], "not the archive of zlib");
    assert_eq!(plan.run_paths, [lib, &format!("{mesh_dir}/lib"), "/opt/z/lib"].map(PathBuf::from));
}

#[test]
fn without_a_shared_package_nothing_is_position_independent() {
    let app =
        Unit { main: Some("src/main.cpp".to_owned()), dependencies: vec![1], ..native("app") };
    let plan = planned(&[app, native("zlib")], false);
    assert!(plan.actions.iter().all(|action| !joined(action).contains("-fPIC")));
}

#[test]
fn a_shared_root_is_loaded_by_its_programs_and_its_tests_link_their_dev_dependencies() {
    let app = Unit {
        main: Some("src/main.cpp".to_owned()),
        test_sources: vec!["tests/app_test.cpp".to_owned()],
        dependencies: vec![1],
        dev_dependencies: vec![2],
        ..shared(native("app"), "2.0.0")
    };
    let gtest = Unit { quote_own_includes: false, ..native("googletest") };
    let plan = planned(&[app, native("zlib"), gtest], true);
    let titles: Vec<String> = plan.actions.iter().map(Action::title).collect();
    assert!(titles.contains(&"Linking libapp.so.2".to_owned()), "{titles:?}");
    assert!(!titles.iter().any(|title| title == "Archiving libapp.a"), "{titles:?}");
    let lib = "/work/app/build/dev/lib";
    let program = plan.actions.iter().find(|a| a.title() == "Linking app").unwrap();
    assert!(
        joined(program).starts_with(&format!(
            "/work/app/build/dev/obj/app/src/main.cpp.o {lib}/libapp.so.2 -Wl,-rpath,{lib} -o"
        )),
        "{}",
        joined(program)
    );
    let tests = plan.actions.iter().find(|a| a.title() == "Linking app-tests").unwrap();
    let args = joined(tests);
    assert!(args.contains(&format!("{lib}/libapp.so.2 {lib}/libgoogletest.a")), "{args}");
    assert!(!args.contains("libzlib.a"), "zlib is inside libapp: {args}");
}

#[test]
fn on_macos_a_shared_package_is_a_dylib_found_through_the_run_path() {
    let app =
        Unit { main: Some("src/main.cpp".to_owned()), dependencies: vec![1], ..native("app") };
    let units = [app, shared(native("geometry"), "1.0.0")];
    let toolchain =
        Toolchain { target: Triple::new("arm64-apple-darwin25.1.0".to_owned()), ..toolchain() };
    let plan = plan(&PlanInput {
        units: &units,
        root: 0,
        test_root: 0,
        toolchain: &toolchain,
        cxx_std: Some(CxxStd::Cxx17),
        cmake: Path::new("/tc/cmake"),
        profile: &profile(ProfileKind::Dev),
        out_dir: Path::new("/work/app/build/dev"),
        with_tests: false,
    });
    let lib = "/work/app/build/dev/lib";
    let library = plan.actions.iter().find(|a| a.package == "geometry" && a.step == Step::Link);
    let args = joined(library.unwrap());
    assert!(args.starts_with("-shared -Wl,-install_name,@rpath/libgeometry.1.dylib "), "{args}");
    assert!(!args.contains("--no-undefined"), "{args}");
    assert!(args.ends_with(&format!("-o {lib}/libgeometry.1.dylib")), "{args}");
    let program = joined(plan.actions.last().unwrap());
    assert!(
        program.contains(&format!("{lib}/libgeometry.1.dylib -Wl,-rpath,{lib} -o")),
        "{program}"
    );
}

#[test]
fn a_sanitized_profile_leaves_undefined_symbols_to_the_program() {
    let units = [shared(native("geometry"), "1.0.0")];
    let toolchain = toolchain();
    let mut profile = profile(ProfileKind::Dev);
    profile.lists.flags.push("-fsanitize=address".to_owned());
    let plan = plan(&PlanInput {
        units: &units,
        root: 0,
        test_root: 0,
        toolchain: &toolchain,
        cxx_std: Some(CxxStd::Cxx17),
        cmake: Path::new("/tc/cmake"),
        profile: &profile,
        out_dir: Path::new("/work/app/build/dev"),
        with_tests: false,
    });
    let link = joined(plan.actions.last().unwrap());
    assert!(link.starts_with("-shared ") && !link.contains("--no-undefined"), "{link}");
}

#[test]
fn a_cmake_package_built_as_shared_libraries_is_linked_by_them_and_a_shared_one_is_described_so() {
    let app =
        Unit { main: Some("src/main.cpp".to_owned()), dependencies: vec![1, 2], ..native("app") };
    let fmt = shared(built_by_cmake("fmt", &["fmt"]), "10.2.1");
    let spdlog = Unit { dependencies: vec![3], ..built_by_cmake("spdlog", &["spdlog"]) };
    let zlib = shared(native("zlib"), "1.3.1");
    let plan = planned(&[app, fmt, spdlog, zlib], false);
    let base = "/work/app/build/dev/cmake/fmt";

    let build = plan.actions.iter().find(|a| a.title() == "Building fmt").unwrap();
    assert_eq!(
        build.step,
        Step::CMakeBuild {
            prefix: format!("{base}/prefix").into(),
            libs: vec!["fmt".to_owned()],
            shared: true,
            pkg_config: false
        }
    );
    assert_eq!(build.output, Path::new(&format!("{base}/prefix/lib/libfmt.so")));
    let configure = plan.actions.iter().find(|a| a.title() == "Configuring fmt").unwrap();
    let files = written_by(configure);
    let toolchain = files.iter().find(|file| file.path.ends_with("toolchain.cmake")).unwrap();
    assert!(toolchain.contents.contains("set(BUILD_SHARED_LIBS ON CACHE BOOL \"\" FORCE)\n"));
    assert!(toolchain.contents.contains("set(CMAKE_POSITION_INDEPENDENT_CODE ON"));

    let configure = plan.actions.iter().find(|a| a.title() == "Configuring spdlog").unwrap();
    let files = written_by(configure);
    let toolchain = files.iter().find(|f| f.path.ends_with("toolchain.cmake")).unwrap();
    assert!(toolchain.contents.contains("set(BUILD_SHARED_LIBS OFF CACHE BOOL \"\" FORCE)\n"));
    assert!(toolchain.contents.contains("set(CMAKE_POSITION_INDEPENDENT_CODE ON"));
    let described = files.iter().find(|f| f.path.ends_with("zlib-config.cmake")).unwrap();
    for line in [
        "add_library(zlib::zlib SHARED IMPORTED)",
        "IMPORTED_LOCATION \"/work/app/build/dev/lib/libzlib.so.1\"",
        "IMPORTED_SONAME \"libzlib.so.1\"",
        "INTERFACE_LINK_LIBRARIES \"-Wl,-rpath,/work/app/build/dev/lib\"",
    ] {
        assert!(described.contents.contains(line), "{line}: {}", described.contents);
    }

    let link = joined(plan.actions.last().unwrap());
    assert!(
        link.contains(&format!(
            "libapp.a /work/app/build/dev/cmake/spdlog/prefix/lib/libspdlog.a \
                 /work/app/build/dev/lib/libzlib.so.1 {base}/prefix/lib/libfmt.so"
        )),
        "{link}"
    );
    assert!(link.contains(&format!("-Wl,-rpath,{base}/prefix/lib")), "{link}");
}

use crate::compiler::{
    self, CodeGeneration, Compile, CompileCommand, Link, LinkKind, RunPaths, SystemLibraries,
};

/// A family that spells nothing as GCC does, so that a plan made with it
/// shows which arguments the planner writes itself.
struct Spelled;

impl CompilerFamily for Spelled {
    fn standard_flags(&self, standard: compiler::Standard) -> Vec<String> {
        vec![format!("standard:{standard:?}")]
    }

    fn object_file(&self, source: &str) -> String {
        format!("{source}.obj")
    }

    fn static_library(&self, name: &str) -> String {
        format!("{name}.lib")
    }

    fn static_library_name<'f>(&self, file: &'f str) -> Option<&'f str> {
        file.strip_suffix(".lib")
    }

    fn shared_library(&self, name: &str, soversion: &Soversion, _: Option<Os>) -> String {
        format!("{name}-{}.dll", soversion.as_str())
    }

    fn linker_name(&self, name: &str, _: Option<Os>) -> String {
        format!("{name}.dll.lib")
    }

    fn code_generation(&self, code: CodeGeneration) -> Vec<String> {
        vec![format!("code:{:?}", code.opt_level)]
    }

    fn defines(&self, defines: &[&str]) -> Vec<String> {
        defines.iter().map(|define| format!("define:{define}")).collect()
    }

    fn compile(&self, _: &Toolchain, compile: &Compile<'_>) -> CompileCommand {
        let mut args = vec![format!("compile:{:?}", compile.language)];
        args.extend(compile.standard.map(|standard| standard.flag.clone()));
        args.extend(self.code_generation(compile.code));
        args.extend(compile.include_dirs.iter().map(|dir| format!("include:{dir:?}")));
        args.extend(self.defines(compile.defines));
        args.extend([path_arg(compile.source), path_arg(compile.object)]);
        let report = compile.object.with_extension("headers");
        CompileCommand {
            invocation: Invocation { program: "cl".into(), args },
            headers: HeaderReport::Depfile(report),
        }
    }

    fn archive(&self, _: &Toolchain, output: &Path, objects: &[PathBuf]) -> Invocation {
        let mut args = vec![format!("out:{}", output.display())];
        args.extend(objects.iter().map(|object| path_arg(object)));
        Invocation { program: "lib".into(), args }
    }

    fn link(&self, _: &Toolchain, link: &Link<'_>) -> Invocation {
        let mut args = vec![match link.kind {
            LinkKind::Program { mode } => format!("program:{mode:?}"),
            LinkKind::SharedLibrary { file_name, .. } => format!("library:{file_name}"),
        }];
        args.extend(link.inputs.iter().map(|input| path_arg(input)));
        args.extend(link.system.names.iter().map(|name| format!("system:{name}")));
        match link.run_paths {
            RunPaths::Absolute(dirs) => {
                args.extend(dirs.iter().map(|dir| format!("run-path:{}", dir.display())))
            }
            RunPaths::Bundle { .. } => args.push("bundle".to_owned()),
        }
        args.push(format!("out:{}", link.output.display()));
        Invocation { program: "link".into(), args }
    }

    fn link_interface(
        &self,
        libraries: &[PathBuf],
        _: &SystemLibraries<'_>,
        _: &[PathBuf],
    ) -> Vec<String> {
        libraries.iter().map(|library| path_arg(library)).collect()
    }
}

#[test]
fn the_planner_leaves_every_argument_and_file_name_to_the_compiler_family() {
    // app -> geometry (shared) -> core, with tests and a C source
    let app = Unit {
        main: Some("src/main.cpp".to_owned()),
        library_sources: vec!["src/app.cpp".to_owned(), "src/legacy.c".to_owned()],
        test_sources: vec!["tests/app.cpp".to_owned()],
        c_std: Some(CStd::gnu(CYear::C99)),
        dependencies: vec![1],
        ..native("app")
    };
    let geometry = Unit {
        dependencies: vec![2],
        system_libs: vec!["m".to_owned(), "pthread".to_owned()],
        ..shared(native("geometry"), "1.4.2")
    };
    let core = Unit {
        exported: Lists { defines: vec!["CORE".to_owned()], ..Lists::default() },
        ..native("core")
    };
    let units = [app, geometry, core];
    // What detection asked the family for.
    let spelled = |flag: &str| Some(StdFlag { flag: flag.to_owned(), complete: true });
    let toolchain = Toolchain {
        cxx_std: spelled("standard:c++17"),
        cxx_std_gnu: spelled("standard:gnu++17"),
        c_stds: [(CStd::gnu(CYear::C99), spelled("standard:gnu99").unwrap())].into(),
        ..toolchain()
    };
    for kind in [ProfileKind::Dev, ProfileKind::Release] {
        let input = PlanInput {
            units: &units,
            root: 0,
            test_root: 0,
            toolchain: &toolchain,
            cxx_std: Some(CxxStd::Cxx17),
            cmake: Path::new("/tc/cmake"),
            profile: &profile(kind),
            out_dir: Path::new("/work/app/build/dev"),
            with_tests: true,
        };
        let plan = plan_with(&input, None, &Spelled);

        for action in &plan.actions {
            let flag = action.command.args.iter().find(|arg| arg.starts_with('-'));
            assert_eq!(flag, None, "{}: {}", action.title(), joined(action));
        }
        let outputs: Vec<String> =
            plan.actions.iter().map(|action| path_arg(&action.output)).collect();
        for expected in [
            "/work/app/build/dev/obj/core/src/core.cpp.obj",
            "/work/app/build/dev/lib/core.lib",
            "/work/app/build/dev/lib/geometry-1.dll",
            "/work/app/build/dev/obj/app/src/legacy.c.obj",
            "/work/app/build/dev/bin/app",
        ] {
            assert!(outputs.iter().any(|output| output == expected), "{expected} in {outputs:?}");
        }
        let legacy = plan.actions.iter().find(|a| a.subject == "app src/legacy.c").unwrap();
        assert_eq!(legacy.command.args[..2], ["compile:C", "standard:gnu99"].map(str::to_owned));
    }
}

fn app_with_programs(programs: Vec<Program>) -> Vec<Unit> {
    let app = Unit {
        main: Some("src/main.cpp".to_owned()),
        programs,
        test_sources: vec!["tests/app_test.cpp".to_owned()],
        ..native("app")
    };
    vec![app]
}

fn compile_of<'a>(plan: &'a BuildPlan, source: &str) -> &'a Action {
    let found = plan.actions.iter().find(|action| action.subject.ends_with(source));
    found.unwrap()
}

#[test]
fn test_sources_are_compiled_with_the_path_of_every_program_of_the_package() {
    let units = app_with_programs(vec![program("my-tool", &["src/bin/my-tool.cpp"])]);
    let plan = planned(&units, true);

    let test = joined(compile_of(&plan, "tests/app_test.cpp"));
    assert!(test.contains(" -DFRACHT_BIN_APP=\"/work/app/build/dev/bin/app\" "), "{test}");
    assert!(test.contains(" -DFRACHT_BIN_MY_TOOL=\"/work/app/build/dev/bin/my-tool\" "), "{test}");
    for source in ["src/app.cpp", "src/main.cpp", "src/bin/my-tool.cpp"] {
        assert!(!joined(compile_of(&plan, source)).contains("FRACHT_BIN_"), "{source}");
    }
    let link = plan.actions.iter().find(|a| a.step == Step::Link && a.subject == "my-tool");
    assert!(link.is_some_and(|link| link.output == plan.programs[1].path));
}

#[test]
fn the_path_of_a_program_in_the_macro_is_the_one_of_the_profile() {
    let units = app_with_programs(Vec::new());
    let toolchain = toolchain();
    let release = profile(ProfileKind::Release);
    let plan = plan(&PlanInput {
        units: &units,
        root: 0,
        test_root: 0,
        toolchain: &toolchain,
        cxx_std: Some(CxxStd::Cxx17),
        cmake: Path::new("/tc/cmake"),
        profile: &release,
        out_dir: Path::new("/work/app/build/x86_64-unknown-linux-musl/release"),
        with_tests: true,
    });
    let test = joined(compile_of(&plan, "tests/app_test.cpp"));
    let wanted = "-DFRACHT_BIN_APP=\"/work/app/build/x86_64-unknown-linux-musl/release/bin/app\"";
    assert!(test.contains(wanted), "{test}");
    assert_eq!(plan.programs[0].path, Path::new(&wanted[18..wanted.len() - 1]));
}

#[test]
fn a_package_without_programs_gets_no_macros_and_the_dependencies_none_at_all() {
    let without = Unit { main: None, ..app_with_programs(Vec::new()).remove(0) };
    let gtest = Unit { test_sources: vec!["tests/t.cpp".to_owned()], ..native("low") };
    let app = Unit { dependencies: vec![1], ..without };
    let plan = planned(&[app, gtest], true);
    assert!(plan.actions.iter().all(|action| !joined(action).contains("FRACHT_BIN_")));

    let with_main = app_with_programs(Vec::new()).remove(0);
    let low = Unit { main: Some("src/main.cpp".to_owned()), ..native("low") };
    let plan = planned(&[Unit { dependencies: vec![1], ..with_main }, low], true);
    let uses = |source: &str| joined(compile_of(&plan, source)).contains("FRACHT_BIN_LOW");
    assert!(!uses("tests/app_test.cpp") && !uses("low.cpp"));
}

/// The names of the packages installed in each round until none is left, as the
/// binary does it: each round reads the installs, which resolves them.
fn rounds_of_installs(mut units: Vec<Unit>) -> Vec<Vec<String>> {
    let mut rounds = Vec::new();
    loop {
        let ready = installable_now(&units, &planned(&units, false));
        if ready.is_empty() {
            return rounds;
        }
        rounds.push(
            ready
                .iter()
                .filter_map(|&index| units[index].name.clone())
                .map(|n| n.to_string())
                .collect(),
        );
        for index in ready {
            if let Some(build) = &mut units[index].cmake {
                build.resolved = true;
            }
        }
    }
}

fn app_with(dependencies: Vec<usize>) -> Unit {
    Unit { main: Some("src/main.cpp".to_owned()), dependencies, ..native("app") }
}

fn needing(mut unit: Unit, dependencies: Vec<usize>) -> Unit {
    unit.dependencies = dependencies;
    unit
}

#[test]
fn a_chain_of_packages_with_modules_is_installed_in_one_round_each_from_the_end() {
    let units = vec![
        app_with(vec![1]),
        needing(with_modules(built_by_cmake("re2", &[]), &["re2"]), vec![2]),
        needing(with_modules(built_by_cmake("protobuf", &[]), &["protobuf"]), vec![3]),
        with_modules(built_by_cmake("abseil", &[]), &["absl_base"]),
    ];
    assert_eq!(rounds_of_installs(units), [["abseil"], ["protobuf"], ["re2"]]);
}

#[test]
fn packages_with_modules_that_do_not_wait_for_each_other_are_installed_together() {
    let units = vec![
        app_with(vec![1, 2]),
        with_modules(built_by_cmake("fmt", &[]), &["fmt"]),
        with_modules(built_by_cmake("zlib", &[]), &["zlib"]),
    ];
    assert_eq!(rounds_of_installs(units), [["fmt", "zlib"]]);
}

#[test]
fn a_package_waits_for_one_with_modules_behind_a_package_without() {
    let units = vec![
        app_with(vec![1]),
        needing(with_modules(built_by_cmake("top", &[]), &["top"]), vec![2]),
        needing(built_by_cmake("middle", &["middle"]), vec![3]),
        with_modules(built_by_cmake("bottom", &[]), &["bottom"]),
    ];
    assert_eq!(rounds_of_installs(units.clone()), [["bottom"], ["top"]]);
    let plan = planned(&units, false);
    assert_eq!(pending_exports(&units, &plan), [1, 3]);
    assert_eq!(dependency_closure(&units, 1), [2, 3]);
    assert_eq!(installable_now(&units, &plan), [3]);
}

#[test]
fn what_the_plan_does_not_build_is_not_pending() {
    let units = vec![app_with(vec![]), with_modules(built_by_cmake("unused", &[]), &["unused"])];
    assert!(pending_exports(&units, &planned(&units, false)).is_empty());
}
