use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::time::Instant;

use fracht_core::bundle::{self, BUNDLE_DIR};
use fracht_core::plan::CommandSpec;
use fracht_core::programs;
use fracht_core::run_env;
use fracht_ops::bundle::{
    Contents, CopyRequest, Libraries, MacTools, file_name, inside_package, source_of,
};
use fracht_ops::detect::{self, Env};

use crate::Context;
use crate::build_session::{BuildOptions, Builds};

#[derive(clap::Args)]
pub struct BundleArgs {
    #[command(flatten)]
    options: BuildOptions,
}

pub fn bundle(context: &Context, args: &BundleArgs) -> crate::Result<()> {
    let started = Instant::now();
    let mut builds = Builds::open(context, &args.options)?;
    builds.resolve_exports(context, false, true)?;
    let build = builds.one("bundle")?;
    let plan = build.plan(false);
    if plan.programs.is_empty() {
        let package = &build.root().manifest.package.name;
        return Err(Box::new(programs::no_program(package, "program to bundle")));
    }
    let _lock = builds.lock(context)?;
    builds.write_compile_commands()?;
    build.build(context, &plan)?;

    let target = build.toolchain.target.target();
    let mut libraries = Libraries::of(&target, &plan.programs, &plan.run_paths)?;
    let declared = build.declared_run_env(false)?;
    let conan = build.conan_environments()?;
    let generated = &conan.run;
    let texts = |variables: &[(OsString, OsString)]| -> BTreeMap<String, String> {
        variables
            .iter()
            .map(|(name, value)| {
                (name.to_string_lossy().into_owned(), value.to_string_lossy().into_owned())
            })
            .collect()
    };
    let mut variables = texts(generated);
    let mut alone = texts(&conan.run_alone);
    for (name, merged) in &declared {
        variables.insert(name.to_string(), merged.value.clone());
        alone.insert(name.to_string(), merged.value.clone());
    }
    let library_path = alone.get(libraries.library_variable()).map(String::as_str);
    libraries.walk_programs(&plan.run_paths, library_path)?;

    let programs = match libraries.relinking(&plan.run_paths) {
        Some(named) => {
            let relinked = build.bundle_plan(&named);
            build.execute(context, &relinked)?;
            relinked.programs
        }
        None => plan.programs.clone(),
    };
    build.finished(context, started);

    let mut contents = Contents::default();
    for program in &programs {
        contents.program(&file_name(&program.path), &program.path)?;
    }
    for library in libraries.found() {
        contents.library(&library.file_name, &library.path)?;
    }
    let mut notes = Vec::new();
    for framework in libraries.frameworks() {
        notes.extend(contents.framework(framework)?);
    }
    let found_by_programs = libraries.found().len();
    let frameworks_by_programs = libraries.frameworks().len();

    let mut copied = 0;
    for (package, entries) in build.bundle_copies() {
        let name = package.manifest.package.name.as_str();
        for entry in &entries {
            let (source, several) = source_of(name, &package.root, &entry.from, &variables)?;
            let is_own = builds.scope.members.iter().any(|member| member.root == package.root);
            let source = if is_own {
                source
            } else {
                inside_package(name, &package.root, &entry.from, &source)?
            };
            if several {
                context.shell.note(bundle::several_dirs(name, &entry.from, &source));
            }
            let request = CopyRequest {
                package: name.to_owned(),
                from: entry.from.clone(),
                to: entry.to.clone(),
                source,
            };
            for (place, file) in contents.copy(&request)? {
                copied += 1;
                libraries.copied(place, file);
            }
        }
    }
    libraries.walk_copies()?;
    let for_copies = &libraries.found()[found_by_programs..];
    for library in for_copies {
        contents.library(&library.file_name, &library.path)?;
    }
    for framework in &libraries.frameworks()[frameworks_by_programs..] {
        notes.extend(contents.framework(framework)?);
    }

    let bundle_env = build.bundle_env()?;
    let script_env: BTreeMap<_, _> =
        bundle_env.iter().map(|(name, merged)| (name.clone(), merged.value.clone())).collect();
    if !bundle_env.is_empty() {
        for program in &programs {
            let name = file_name(&program.path);
            contents.script(&name, bundle::start_script(&name, &script_env))?;
        }
    }
    // Asked before the bundle is written, so that a missing tool leaves none half done.
    let changes = libraries.changes(&programs)?;
    let tools = if changes.values().any(|change| !change.edits.is_empty())
        || !libraries.frameworks().is_empty()
    {
        let found = detect::bundle_tools(&Env::from_process(), &build.toolchain);
        Some(MacTools::new(&found, &build.toolchain.cxx.program)?)
    } else {
        None
    };
    let dir = build.out_dir().join(BUNDLE_DIR);
    contents.write(&dir)?;
    let oldest = bundle::oldest_macos(&changes);
    let framework_binaries: BTreeSet<String> =
        libraries.frameworks().iter().map(|framework| framework.place()).collect();
    let show = |command: &CommandSpec| context.shell.command(command);
    for (place, change) in &changes {
        let Some(tools) = tools.as_ref().filter(|_| !change.edits.is_empty()) else { continue };
        if framework_binaries.contains(place) {
            tools.edit(&dir.join(place), &change.edits, &show)?;
        } else {
            tools.change(&dir.join(place), &change.edits, &show)?;
        }
    }
    // A framework is signed as a directory, so that the seal covers its `Resources`.
    if let Some(tools) = &tools {
        let framework_dirs: BTreeSet<String> =
            libraries.frameworks().iter().map(|framework| framework.place_dir()).collect();
        for place in framework_dirs {
            tools.sign(&dir.join(place), &show)?;
        }
    }

    let held = bundle::contents(
        programs.len(),
        libraries.found().len(),
        libraries.frameworks().len(),
        copied,
        !bundle_env.is_empty(),
    );
    context.shell.status("Bundled", format!("{}: {held}", context.shown(&dir).display()));
    let macos = libraries.is_macos();
    let left =
        bundle::left_to_the_machine(libraries.system(), libraries.absent(), macos, oldest.as_ref());
    let names: Vec<&str> = for_copies.iter().map(|library| library.file_name.as_str()).collect();
    let copies_only = bundle::loaded_by_copies_only(&names, &script_env, macos);
    let bundled: BTreeSet<&str> = bundle_env.keys().map(|name| name.as_str()).collect();
    let missing = run_env::not_bundled(&declared, generated, &bundled);
    for note in notes {
        context.shell.note(note);
    }
    for note in [left, copies_only, bundle::not_bundled(&missing)].into_iter().flatten() {
        context.shell.note(note);
    }
    Ok(())
}
