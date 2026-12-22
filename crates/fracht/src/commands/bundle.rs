use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Instant;

use fracht_core::bundle::{self, BUNDLE_DIR};
use fracht_core::elf::{Start, Walk};
use fracht_core::pkg_config::Defaults;
use fracht_core::run_env::{self, Origin};
use fracht_ops::bundle::{
    BundleError, Contents, CopyRequest, MachineFiles, dynamic, inside_package, source_of,
};

use crate::Context;
use crate::build_session::{self, BuildOptions, Builds};

#[derive(clap::Args)]
pub struct BundleArgs {
    #[command(flatten)]
    options: BuildOptions,
}

pub fn bundle(context: &Context, args: &BundleArgs) -> crate::Result<()> {
    let started = Instant::now();
    let builds = Builds::open(context, &args.options)?;
    let build = builds.one("bundle")?;
    let plan = build.plan(false);
    if plan.programs.is_empty() {
        let missing = "src/main.cpp or src/bin/<name>.cpp";
        return Err(
            build_session::missing_target(build.root(), "program to bundle", missing).into()
        );
    }
    let _lock = builds.lock(context)?;
    builds.write_compile_commands()?;
    build.build_tools(context, &plan)?;
    build.execute(context, &plan)?;

    let mut starts = Vec::new();
    for program in &plan.programs {
        match dynamic(&program.path)? {
            Some(dynamic) => starts.push(Start { path: program.path.clone(), dynamic }),
            None if !plan.run_paths.is_empty() => {
                let dirs: Vec<String> =
                    plan.run_paths.iter().map(|dir| dir.display().to_string()).collect();
                let program = program.path.clone();
                return Err(Box::new(BundleError::LinuxOnly { program, dirs: dirs.join(", ") }));
            }
            None => {}
        }
    }
    let defaults = Defaults::for_host(&build.toolchain.target.target());
    let is_system_dir = |dir: &Path| defaults.is_lib_dir(dir);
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
    let library_path = alone.get(bundle::LIBRARY_PATH).map(String::as_str);
    let dirs = bundle::library_dirs(&plan.run_paths, library_path, &is_system_dir);
    let mut walk = Walk::default();
    walk.add(&starts, &dirs, &is_system_dir, &mut MachineFiles);

    let relink = !starts.is_empty() && (!plan.run_paths.is_empty() || !walk.libraries.is_empty());
    let programs = if relink {
        let libraries: BTreeMap<String, Vec<PathBuf>> = starts
            .iter()
            .map(|start| {
                let reached = walk.reached_from(&start.path);
                (file_name(&start.path), reached.iter().map(|found| found.path.clone()).collect())
            })
            .collect();
        let relinked = build.bundle_plan(&libraries);
        build.execute(context, &relinked)?;
        relinked.programs
    } else {
        plan.programs.clone()
    };
    build.finished(context, started);

    let mut contents = Contents::default();
    for program in &programs {
        contents.program(&file_name(&program.path), &program.path)?;
    }
    for library in &walk.libraries {
        contents.library(&library.file_name, &library.path)?;
    }
    let found_by_programs = walk.libraries.len();

    let mut copied = 0;
    let mut copied_objects = Vec::new();
    for package in build.packages(false) {
        let name = package.manifest.package.name.as_str();
        for entry in &package.manifest.bundle.copy {
            let (source, several) = source_of(name, &package.root, &entry.from, &variables)?;
            let is_own = builds.scope.members.iter().any(|member| member.root == package.root);
            let source = if is_own {
                source
            } else {
                inside_package(name, &package.root, &entry.from, &source)?
            };
            if several {
                context.shell.note(format!(
                    "`{}` names several directories; [[bundle.copy]] of package `{name}` copies \
                     `{}` from the first, {}",
                    variable_of(&entry.from),
                    entry.from,
                    source.display()
                ));
            }
            let request = CopyRequest {
                package: name.to_owned(),
                from: entry.from.clone(),
                to: entry.to.clone(),
                source,
            };
            for file in contents.copy(&request)? {
                copied += 1;
                if let Some(first) = starts.first()
                    && let Ok(Some(dynamic)) = dynamic(&file)
                    && dynamic.fits(&first.dynamic)
                {
                    copied_objects.push(Start { path: file, dynamic });
                }
            }
        }
    }
    walk.add(&copied_objects, &dirs, &is_system_dir, &mut MachineFiles);
    let for_copies = &walk.libraries[found_by_programs..];
    for library in for_copies {
        contents.library(&library.file_name, &library.path)?;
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
    let dir = build.out_dir().join(BUNDLE_DIR);
    contents.write(&dir)?;

    let count =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut parts = vec![
        count(programs.len(), "program", "programs"),
        count(walk.libraries.len(), "shared library", "shared libraries"),
    ];
    if copied > 0 {
        parts.push(count(copied, "copied file", "copied files"));
    }
    if !bundle_env.is_empty() {
        parts.push(count(programs.len(), "start script", "start scripts"));
    }
    let shown = context.shown(&dir);
    context.shell.status("Bundled", format!("{}: {}", shown.display(), parts.join(", ")));

    if !walk.system.is_empty() {
        let names: Vec<&str> = walk.system.iter().map(String::as_str).collect();
        context.shell.note(format!(
            "the bundle leaves these libraries to the machine it runs on: {}\n  \
             they belong to the system; build the bundle on the oldest system it must run on, \
             since a program built against a newer glibc does not start on an older one",
            names.join(", ")
        ));
    }
    if !for_copies.is_empty() && !script_env.keys().any(|name| name.as_str() == "LD_LIBRARY_PATH") {
        let names: Vec<&str> =
            for_copies.iter().map(|library| library.file_name.as_str()).collect();
        context.shell.note(format!(
            "lib/ holds libraries that only copied files load: {}\n  \
             a library loaded later, such as a plugin, finds them only through LD_LIBRARY_PATH; \
             set it under [bundle.env]: LD_LIBRARY_PATH = \"${{bundle-dir}}/lib\"",
            names.join(", ")
        ));
    }
    let bundled: BTreeSet<&str> = bundle_env.keys().map(|name| name.as_str()).collect();
    let missing = run_env::not_bundled(&declared, generated, &bundled);
    if !missing.is_empty() {
        let lines: Vec<String> = missing
            .iter()
            .map(|(name, origin)| match origin {
                Origin::Declared(package) => {
                    format!("  {name}, from [run.env] of package `{package}`\n")
                }
                Origin::Generated => format!("  {name}, from the run environment of [conan]\n"),
            })
            .collect();
        context.shell.note(format!(
            "`fracht run` gives the programs variables that the bundle does not set:\n{}  \
             if a program needs one, copy what it names with [[bundle.copy]] and set it under [bundle.env]",
            lines.concat()
        ));
    }
    Ok(())
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn variable_of(from: &bundle::CopySource) -> String {
    match from {
        bundle::CopySource::Variable { name, .. } => name.to_string(),
        bundle::CopySource::Package(path) => path.as_str().to_owned(),
    }
}
