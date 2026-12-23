use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Instant;

use fracht_core::bundle::{self, BUNDLE_DIR};
use fracht_core::elf::{Start, Walk};
use fracht_core::macho::{self, Change, Cpu, Placed};
use fracht_core::pkg_config::Defaults;
use fracht_core::run_env::{self, Origin};
use fracht_core::target::Os;
use fracht_ops::bundle::{
    BundleError, Contents, CopyRequest, MacTools, MachineFiles, dynamic, inside_package, mach_o,
    source_of,
};
use fracht_ops::detect::{self, Env};

use crate::Context;
use crate::build_session::{self, BuildOptions, Builds};

#[derive(clap::Args)]
pub struct BundleArgs {
    #[command(flatten)]
    options: BuildOptions,
}

/// The libraries of the bundle, found in ELF files for Linux and the
/// others, or in Mach-O files for macOS.
enum Libraries {
    Elf { starts: Vec<Start>, walk: Walk },
    MachO { cpu: Cpu, starts: Vec<macho::Start>, walk: macho::Walk },
}

impl Libraries {
    fn found(&self) -> &[bundle::Found] {
        match self {
            Self::Elf { walk, .. } => &walk.libraries,
            Self::MachO { walk, .. } => &walk.libraries,
        }
    }

    fn system(&self) -> &BTreeSet<String> {
        match self {
            Self::Elf { walk, .. } => &walk.system,
            Self::MachO { walk, .. } => &walk.system,
        }
    }

    /// What is loaded weakly and was found nowhere.
    fn absent(&self) -> &BTreeSet<String> {
        static NONE: BTreeSet<String> = BTreeSet::new();
        match self {
            Self::Elf { .. } => &NONE,
            Self::MachO { walk, .. } => &walk.absent,
        }
    }

    fn has_starts(&self) -> bool {
        match self {
            Self::Elf { starts, .. } => !starts.is_empty(),
            Self::MachO { starts, .. } => !starts.is_empty(),
        }
    }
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
    build.build(context, &plan)?;

    let target = build.toolchain.target.target();
    let macos = target.os == Some(Os::Macos);
    let mut libraries = if macos {
        let cpu = target.arch.and_then(Cpu::of);
        let mut starts = Vec::new();
        for program in &plan.programs {
            let file = mach_o(&program.path)?;
            match (cpu, file) {
                (Some(cpu), Some(file)) if file.image(cpu).is_some() => {
                    starts.push(macho::Start { path: program.path.clone(), file });
                }
                _ => {
                    let arch =
                        target.arch.map_or("this processor".to_owned(), |arch| arch.to_string());
                    let program = program.path.clone();
                    return Err(Box::new(BundleError::NoCode { program, arch }));
                }
            }
        }
        let cpu = cpu.unwrap_or(Cpu::ARM64);
        Libraries::MachO { cpu, starts, walk: macho::Walk::new(cpu) }
    } else {
        let mut starts = Vec::new();
        for program in &plan.programs {
            match dynamic(&program.path)? {
                Some(dynamic) => starts.push(Start { path: program.path.clone(), dynamic }),
                None if !plan.run_paths.is_empty() => {
                    let dirs: Vec<String> =
                        plan.run_paths.iter().map(|dir| dir.display().to_string()).collect();
                    let program = program.path.clone();
                    return Err(Box::new(BundleError::UnknownFormat {
                        program,
                        dirs: dirs.join(", "),
                    }));
                }
                None => {}
            }
        }
        Libraries::Elf { starts, walk: Walk::default() }
    };
    let defaults = Defaults::for_host(&target);
    let is_system_dir = |dir: &Path| {
        if macos {
            macho::is_system(&format!("{}/", dir.display()))
        } else {
            defaults.is_lib_dir(dir)
        }
    };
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
    let library_variable = if macos { bundle::MACOS_LIBRARY_PATH } else { bundle::LIBRARY_PATH };
    let library_path = alone.get(library_variable).map(String::as_str);
    let executable_dir = plan
        .programs
        .first()
        .and_then(|program| program.path.parent())
        .map(Path::to_owned)
        .unwrap_or_default();
    let dirs = match &mut libraries {
        Libraries::Elf { starts, walk } => {
            let dirs = bundle::library_dirs(&plan.run_paths, library_path, &is_system_dir);
            walk.add(starts, &dirs, &is_system_dir, &mut MachineFiles);
            dirs
        }
        Libraries::MachO { starts, walk, .. } => {
            let dirs = bundle::library_dirs(&[], library_path, &is_system_dir);
            walk.add(starts, &executable_dir, &dirs, &mut MachineFiles)
                .map_err(BundleError::from)?;
            dirs
        }
    };

    let relink =
        libraries.has_starts() && (!plan.run_paths.is_empty() || !libraries.found().is_empty());
    let programs = if relink {
        let named: BTreeMap<String, Vec<PathBuf>> = match &libraries {
            Libraries::Elf { starts, walk } => starts
                .iter()
                .map(|start| {
                    let reached = walk.reached_from(&start.path);
                    let paths = reached.iter().map(|found| found.path.clone()).collect();
                    (file_name(&start.path), paths)
                })
                .collect(),
            Libraries::MachO { .. } => BTreeMap::new(),
        };
        let relinked = build.bundle_plan(&named);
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
    for library in libraries.found() {
        contents.library(&library.file_name, &library.path)?;
    }
    let found_by_programs = libraries.found().len();

    let mut copied = 0;
    let mut copied_elf = Vec::new();
    let mut copied_mach_o: Vec<(String, macho::Start)> = Vec::new();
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
            for (place, file) in contents.copy(&request)? {
                copied += 1;
                match &libraries {
                    Libraries::Elf { starts, .. } => {
                        if let Some(first) = starts.first()
                            && let Ok(Some(dynamic)) = dynamic(&file)
                            && dynamic.fits(&first.dynamic)
                        {
                            copied_elf.push(Start { path: file, dynamic });
                        }
                    }
                    Libraries::MachO { cpu, .. } => {
                        if let Ok(Some(object)) = mach_o(&file)
                            && object.image(*cpu).is_some()
                        {
                            copied_mach_o.push((place, macho::Start { path: file, file: object }));
                        }
                    }
                }
            }
        }
    }
    match &mut libraries {
        Libraries::Elf { walk, .. } => {
            walk.add(&copied_elf, &dirs, &is_system_dir, &mut MachineFiles);
        }
        Libraries::MachO { walk, .. } => {
            let starts: Vec<macho::Start> =
                copied_mach_o.iter().map(|(_, start)| start.clone()).collect();
            walk.add(&starts, &executable_dir, &dirs, &mut MachineFiles)
                .map_err(BundleError::from)?;
        }
    }
    let for_copies = &libraries.found()[found_by_programs..];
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
    // Asked before the bundle is written, so that a missing tool leaves none half done.
    let mut changes = BTreeMap::new();
    let mut tools = None;
    if let Libraries::MachO { starts, walk, .. } = &libraries {
        let mut relinked = Vec::new();
        for program in &programs {
            let name = file_name(&program.path);
            let start = starts.iter().find(|start| file_name(&start.path) == name);
            if let (Some(start), Some(file)) = (start, mach_o(&program.path)?) {
                relinked.push((format!("{}/{name}", bundle::BIN_DIR), file, start.path.clone()));
            }
        }
        let mut placed: Vec<Placed<'_>> = relinked
            .iter()
            .map(|(place, file, walked)| Placed { place: place.clone(), file, walked })
            .collect();
        placed.extend(copied_mach_o.iter().map(|(place, start)| Placed {
            place: place.clone(),
            file: &start.file,
            walked: &start.path,
        }));
        changes = walk.changes(&placed);
        if changes.values().any(|change| !change.edits.is_empty()) {
            let found = detect::bundle_tools(&Env::from_process(), &build.toolchain);
            tools = Some(MacTools::new(&found, &build.toolchain.cxx.program)?);
        }
    }
    let dir = build.out_dir().join(BUNDLE_DIR);
    contents.write(&dir)?;
    let mut oldest = None;
    for (place, Change { edits, min_macos }) in changes {
        if let Some(version) = min_macos
            && oldest.as_ref().is_none_or(|(known, _)| version > *known)
        {
            oldest = Some((version, place.clone()));
        }
        if let Some(tools) = tools.as_ref().filter(|_| !edits.is_empty()) {
            tools.change(&dir.join(&place), &edits, &|command| context.shell.command(command))?;
        }
    }

    let count =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut parts = vec![
        count(programs.len(), "program", "programs"),
        count(libraries.found().len(), "shared library", "shared libraries"),
    ];
    if copied > 0 {
        parts.push(count(copied, "copied file", "copied files"));
    }
    if !bundle_env.is_empty() {
        parts.push(count(programs.len(), "start script", "start scripts"));
    }
    let shown = context.shown(&dir);
    context.shell.status("Bundled", format!("{}: {}", shown.display(), parts.join(", ")));

    let system = libraries.system();
    let absent = libraries.absent();
    if !system.is_empty() || !absent.is_empty() {
        let names: Vec<&str> = system.union(absent).map(String::as_str).collect();
        let mut why = match &oldest {
            _ if !macos => "they belong to the system; build the bundle on the oldest system it \
                            must run on, since a program built against a newer glibc does not \
                            start on an older one"
                .to_owned(),
            Some((version, place)) => format!(
                "they belong to macOS; the bundle starts on macOS {version} and later, which \
                 {place} was built for (-mmacosx-version-min)"
            ),
            None => "they belong to macOS".to_owned(),
        };
        if !absent.is_empty() {
            let names: Vec<&str> = absent.iter().map(String::as_str).collect();
            let (is, it) = if names.len() == 1 { ("is", "it") } else { ("are", "they") };
            why.push_str(&format!(
                "; {} {is} loaded only if {it} {is} there, and {it} {is} not here either",
                names.join(", ")
            ));
        }
        context.shell.note(format!(
            "the bundle leaves these libraries to the machine it runs on: {}\n  {why}",
            names.join(", ")
        ));
    }
    if !macos
        && !for_copies.is_empty()
        && !script_env.keys().any(|name| name.as_str() == "LD_LIBRARY_PATH")
    {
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
