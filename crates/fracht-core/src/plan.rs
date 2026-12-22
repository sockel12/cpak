//! Turns packages, a toolchain and a profile into the commands that build
//! them. Nothing here touches the file system, so a plan can be inspected,
//! written out as a compilation database, or executed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::c_std::CStd;
use crate::checksum::Sha256;
use crate::cmake::{self, ImportedPackage, ToolchainFile};
use crate::cxx_std::{CxxStandard, CxxStd};
use crate::generate::{self, GENERATED_DIR, Generator};
use crate::layout::{self, Linked, Program};
use crate::libraries::{self, Soversion};
use crate::manifest::{LinkMode, Lists, OptLevel, Profile};
use crate::name::PackageName;
use crate::pkg_config::{ModuleName, SystemDependency, SystemFlags};
use crate::target::Os;
use crate::toolchain::{StdFlag, Toolchain};

/// One package as the planner sees it. All directories are absolute.
#[derive(Clone, Debug, Default)]
pub struct Unit {
    pub name: Option<PackageName>,
    pub root: PathBuf,
    /// Source paths are relative to `root`.
    pub library_sources: Vec<String>,
    pub main: Option<String>,
    /// Programs besides `main`. Like `main`, built for the root unit only.
    pub programs: Vec<Program>,
    pub test_sources: Vec<String>,
    /// Test programs besides the one of `test_sources`.
    pub test_programs: Vec<Program>,
    /// `[build.test]`, for the unit's own test sources only.
    pub test: Lists<String>,
    pub include_dirs: Vec<PathBuf>,
    pub private_include_dirs: Vec<PathBuf>,
    /// A package in the fixed layout reaches its own headers only with quotes.
    /// Applies to both lists of include directories.
    pub quote_own_includes: bool,
    /// A recipe's code is someone else's: it is compiled with `-w` also as the root.
    pub is_recipe: bool,
    /// Compiled with warnings like the root, as a member of the workspace
    /// is, whose code is the user's; other dependencies get `-w`.
    pub warnings: bool,
    /// Its link flags are used only when the unit is the root of the plan.
    pub own: Lists<String>,
    pub exported: Lists<String>,
    pub system_libs: Vec<String>,
    /// `[system-dependencies]` as they apply to the target.
    pub system_dependencies: BTreeMap<ModuleName, SystemDependency>,
    /// What those dependencies were found to need, for the unit and everything that depends on it.
    pub system: SystemFlags,
    /// Set if CMake builds the unit instead of the plan's own compile commands.
    pub cmake: Option<CMakeBuild>,
    /// Where the unit's objects and library go, if not directly into the
    /// plan's output directory. See [`dependency_out_dir`].
    pub out_dir: Option<PathBuf>,
    /// Indices into the unit list.
    pub dependencies: Vec<usize>,
    pub dev_dependencies: Vec<usize>,
    /// The standard of its C sources.
    pub c_std: Option<CStd>,
    /// The standard it names for C++. It is compiled with the level of the root,
    /// in this unit's dialect.
    pub cxx_std: Option<CxxStandard>,
    /// Its `[[generate]]` steps, with their tools found.
    pub generate: Vec<Generator>,
    /// Set if the unit is built as a shared library; never for one without code.
    pub shared: Option<Soversion>,
}

#[derive(Clone, Debug, Default)]
pub struct CMakeBuild {
    /// The directory with the top-level `CMakeLists.txt`: the unit's root or one below it.
    pub source_dir: PathBuf,
    /// Cache entries, passed as `-D<name>=<value>`.
    pub options: Vec<(String, String)>,
    /// Names of the libraries the build installs into `lib/`, in link order.
    pub libs: Vec<String>,
    /// Include directories below the install prefix.
    pub include_dirs: Vec<String>,
    /// Files relative to the unit's root whose change calls for a rebuild.
    pub inputs: Vec<String>,
}

impl Unit {
    fn label(&self) -> &str {
        self.name.as_ref().map_or("", PackageName::as_str)
    }
}

#[derive(Clone, Copy)]
pub struct PlanInput<'a> {
    pub units: &'a [Unit],
    pub root: usize,
    /// The root as the test programs use it, with the dev-dependencies:
    /// `root`, unless the tests need it with other dependencies.
    pub test_root: usize,
    pub toolchain: &'a Toolchain,
    /// The C++ standard of the whole graph, the root's.
    pub cxx_std: Option<CxxStd>,
    pub cmake: &'a Path,
    pub profile: &'a Profile,
    pub out_dir: &'a Path,
    pub with_tests: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Compile {
        source: PathBuf,
    },
    Archive,
    Link,
    CMakeConfigure {
        /// Emptied first: a configuration starts from nothing.
        dir: PathBuf,
        /// Written into the directory before CMake runs.
        files: Vec<GeneratedFile>,
    },
    /// Runs a `[[generate]]` step once.
    Generate {
        /// The step's own directory, which holds its outputs and nothing else.
        dir: PathBuf,
        /// Every file it writes; the action's `output` is the first.
        outputs: Vec<PathBuf>,
        /// The inputs that fracht built, the programs of `${bin:…}`, which
        /// are compared by content: built again to the same bytes, they
        /// leave the step's outputs valid.
        built: Vec<PathBuf>,
    },
    /// Builds and installs what was configured.
    CMakeBuild {
        /// Where the build installs to.
        prefix: PathBuf,
        /// The libraries of `[exports] libs`, which users link.
        libs: Vec<String>,
        /// Whether they are shared libraries.
        shared: bool,
    },
}

impl Step {
    pub fn verb(&self) -> &'static str {
        match self {
            Self::Compile { .. } => "Compiling",
            Self::Archive => "Archiving",
            Self::Link => "Linking",
            Self::CMakeConfigure { .. } => "Configuring",
            Self::Generate { .. } => "Generating",
            Self::CMakeBuild { .. } => "Building",
        }
    }

    /// True for a step that hands the work to another build system, which
    /// runs its own parallel jobs and reports in its own words.
    pub fn is_external(&self) -> bool {
        matches!(self, Self::CMakeConfigure { .. } | Self::CMakeBuild { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub step: Step,
    /// The name of the package it belongs to.
    pub package: String,
    /// What is being made, as shown to the user after the step's verb.
    pub subject: String,
    pub command: CommandSpec,
    pub inputs: Vec<PathBuf>,
    pub output: PathBuf,
    pub depfile: Option<PathBuf>,
    /// Where the executor records what the output was made from.
    pub fingerprint: PathBuf,
    /// Indices of the actions whose output this one reads.
    pub needs: Vec<usize>,
    /// Indices of actions that must finish first, but whose running does not
    /// make this one stale: what it reads of their output, it records itself.
    pub after: Vec<usize>,
}

impl Action {
    pub fn title(&self) -> String {
        format!("{} {}", self.step.verb(), self.subject)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedFile {
    pub path: PathBuf,
    pub contents: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuildPlan {
    pub actions: Vec<Action>,
    /// The program of `main` first, then the others in the order of the unit.
    pub programs: Vec<Executable>,
    /// The default test program first, then the others in the order of the unit.
    pub tests: Vec<Executable>,
    /// The directories of the shared libraries that the programs are linked
    /// with run paths for; none for programs linked statically.
    pub run_paths: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Executable {
    /// The name that selects it: the program's name, or the test program's,
    /// which is the package name for the default one.
    pub name: String,
    pub path: PathBuf,
}

/// Below the plan's output directory, or a unit's own.
const FINGERPRINT_DIR: &str = "fingerprint";
pub const DEPENDENCIES_DIR: &str = "deps";
const LIB_DIR: &str = "lib";
const OBJ_DIR: &str = "obj";
const CMAKE_DIR: &str = "cmake";
/// Below the CMake directory of a unit.
const CMAKE_BUILD_DIR: &str = "build";
const CMAKE_PREFIX_DIR: &str = "prefix";
/// Holds the descriptions of the dependencies that CMake did not build.
const CMAKE_DESCRIBED_DIR: &str = "deps";
/// Below the plan's output directory: the programs as linked for the bundle.
pub const BUNDLE_LINK_DIR: &str = "bundle-bin";

/// The output directory, below the plan's, of a dependency whose source
/// cannot change. `built_from` is everything that makes two builds of that
/// source differ. It becomes part of the name, so that another compiler or
/// another version of a dependency gets a directory of its own instead of
/// one that holds the output of both.
pub fn dependency_out_dir(out_dir: &Path, package_id: &str, built_from: &[&str]) -> PathBuf {
    let key = Sha256::of(built_from.join("\0").as_bytes());
    out_dir.join(DEPENDENCIES_DIR).join(format!("{package_id}-{}", &key.as_str()[..16]))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Library,
    Main,
    Test,
}

/// What the `[[generate]]` steps of a unit leave for its own compilation.
#[derive(Clone, Default)]
struct Generated {
    /// Each source with the name it is compiled under and the action that writes it.
    sources: Vec<(PathBuf, String, usize)>,
    /// The step directories and the directories of the other files they write.
    include_dirs: Vec<PathBuf>,
    /// The actions that write files other than sources, which any source may include.
    other_files: Vec<usize>,
}

/// What a unit leaves for the units that depend on it.
#[derive(Clone)]
struct Built {
    /// Its libraries in link order, static or shared as the unit is; none
    /// for a package of headers only.
    libraries: Vec<PathBuf>,
    /// The action after which the libraries, and for CMake the headers, are there.
    action: usize,
}

pub fn plan(input: &PlanInput<'_>) -> BuildPlan {
    plan_with(input, None)
}

/// The plan of [`plan`] without tests, but with each program linked for a
/// bundle: into [`BUNDLE_LINK_DIR`], with a run path relative to the
/// program instead of the absolute ones, and with `libraries`, by program
/// name, named on the link line, so that each is loaded as the program's
/// own. A library that only another library needs would otherwise be
/// searched for in that library's run path, which may lead to where it
/// was built. The other actions are those of the build and are fresh after it.
pub fn bundle(input: &PlanInput<'_>, libraries: &BTreeMap<String, Vec<PathBuf>>) -> BuildPlan {
    plan_with(&PlanInput { with_tests: false, ..*input }, Some(libraries))
}

fn plan_with(input: &PlanInput<'_>, bundled: Option<&BTreeMap<String, Vec<PathBuf>>>) -> BuildPlan {
    let mut planner = Planner {
        input,
        plan: BuildPlan::default(),
        built: vec![None; input.units.len()],
        generated: vec![None; input.units.len()],
        bundled,
        position_independent: position_independent(input.units),
    };
    let root = &input.units[input.root];
    let tested = &input.units[input.test_root];
    let with_dev =
        input.with_tests && (!tested.test_sources.is_empty() || !tested.test_programs.is_empty());

    // `link_order` puts dependents first; libraries are built in the reverse
    // order. Those of the programs come first, so that where the tests need
    // a unit in another form, the program's form is what is listed first.
    let linked = link_order(input.units, input.root, false);
    let order = if with_dev { link_order(input.units, input.test_root, true) } else { Vec::new() };
    for &unit in linked.iter().rev().chain(order.iter().rev()) {
        if planner.built[unit].is_none() {
            planner.library(unit);
        }
    }

    if input.profile.link != LinkMode::Static {
        planner.plan.run_paths = planner.run_paths(&linked);
    }
    let package = root.label();
    for program in layout::programs(package, root.main.as_ref(), &root.programs) {
        let executable = planner.executable(input.root, &program, Role::Main, &linked);
        planner.plan.programs.push(executable);
    }
    if with_dev {
        for test in layout::test_programs(package, &tested.test_sources, &tested.test_programs) {
            let executable = planner.executable(input.test_root, &test, Role::Test, &order);
            planner.plan.tests.push(executable);
        }
    }
    planner.plan
}

/// The unit and everything it depends on, each before its own dependencies.
/// That is the order a single-pass linker needs for static libraries.
fn link_order(units: &[Unit], start: usize, with_dev: bool) -> Vec<usize> {
    fn visit(
        units: &[Unit],
        unit: usize,
        with_dev: bool,
        seen: &mut BTreeSet<usize>,
        post: &mut Vec<usize>,
    ) {
        if !seen.insert(unit) {
            return;
        }
        let dev = if with_dev { units[unit].dev_dependencies.as_slice() } else { &[] };
        for &dependency in units[unit].dependencies.iter().chain(dev) {
            // Development dependencies apply to the starting unit only.
            visit(units, dependency, false, seen, post);
        }
        post.push(unit);
    }
    let mut post = Vec::new();
    visit(units, start, with_dev, &mut BTreeSet::new(), &mut post);
    post.reverse();
    post
}

struct Planner<'a> {
    input: &'a PlanInput<'a>,
    plan: BuildPlan,
    built: Vec<Option<Built>>,
    generated: Vec<Option<Generated>>,
    /// The libraries each program names when it is linked for a bundle.
    bundled: Option<&'a BTreeMap<String, Vec<PathBuf>>>,
    /// Whether everything is compiled with `-fPIC`, because some unit is shared.
    position_independent: bool,
}

/// Whether the units are compiled as position-independent code: once any
/// of them is a shared library, all of them, since an archive may end up
/// in one.
pub fn position_independent(units: &[Unit]) -> bool {
    units.iter().any(|unit| unit.shared.is_some())
}

/// The units as the rule against code in two images sees them.
pub fn library_nodes(units: &[Unit]) -> Vec<libraries::Node<'_>> {
    units
        .iter()
        .map(|unit| libraries::Node {
            name: unit.label(),
            shared: unit.shared.is_some(),
            has_code: has_code(unit),
            dependencies: &unit.dependencies,
        })
        .collect()
}

/// Whether the unit has code of its own that is linked: sources it
/// compiles, or libraries its CMake build installs.
pub fn has_code(unit: &Unit) -> bool {
    match &unit.cmake {
        Some(build) => !build.libs.is_empty(),
        None => has_library(unit),
    }
}

impl Planner<'_> {
    fn library(&mut self, index: usize) {
        let unit = &self.input.units[index];
        if unit.cmake.is_some() {
            return self.cmake(index);
        }
        let generated = self.generated(index);
        if unit.library_sources.is_empty() && generated.sources.is_empty() {
            return;
        }
        let mut objects: Vec<usize> = unit
            .library_sources
            .iter()
            .map(|source| self.compile(index, source, Role::Library))
            .collect();
        for (source, name, writer) in generated.sources {
            objects.push(self.compile_file(index, source, &name, Role::Library, Some(writer)));
        }
        if let Some(soversion) = &unit.shared {
            let os = self.os();
            let file_name = libraries::shared_library(unit.label(), soversion, os);
            return self.shared_library(index, &objects, file_name);
        }
        let file_name = layout::static_library(unit.label());
        let output = self.out_dir(index).join(LIB_DIR).join(&file_name);
        let inputs: Vec<PathBuf> =
            objects.iter().map(|&object| self.plan.actions[object].output.clone()).collect();

        let mut args = vec!["rcs".to_owned(), path_arg(&output)];
        args.extend(inputs.iter().map(|input| path_arg(input)));
        let action = self.push(Action {
            step: Step::Archive,
            package: unit.label().to_owned(),
            subject: file_name.clone(),
            command: CommandSpec {
                program: self.input.toolchain.ar.clone(),
                args,
                cwd: unit.root.clone(),
            },
            inputs,
            output: output.clone(),
            depfile: None,
            fingerprint: self.fingerprint(index, &format!("{LIB_DIR}/{file_name}")),
            needs: objects,
            after: Vec::new(),
        });
        self.built[index] = Some(Built { libraries: vec![output], action });
    }

    fn cmake(&mut self, index: usize) {
        let input = self.input;
        let unit = &input.units[index];
        let Some(build) = &unit.cmake else { return };
        let base = self.cmake_dir(index);
        let (build_dir, prefix) = (base.join(CMAKE_BUILD_DIR), base.join(CMAKE_PREFIX_DIR));
        let described = base.join(CMAKE_DESCRIBED_DIR);

        let mut needs = Vec::new();
        let mut prefix_path = vec![described.clone()];
        let mut files = Vec::new();
        let closure = link_order(input.units, index, false);
        for &dependency in &closure[1..] {
            needs.extend(self.built[dependency].as_ref().map(|built| built.action));
            if input.units[dependency].cmake.is_some() {
                prefix_path.push(self.cmake_dir(dependency).join(CMAKE_PREFIX_DIR));
            } else {
                let name = input.units[dependency].label();
                let path = ImportedPackage::path_below(&described, name);
                files.push(GeneratedFile { path, contents: self.imported(dependency) });
            }
        }
        let system = self.system(&closure);
        prefix_path.extend(system.prefixes.iter().cloned());
        let toolchain_file = base.join("toolchain.cmake");
        let profile = input.profile;
        let mut flags = profile_flags(profile);
        flags.extend(profile.lists.defines.iter().map(|define| format!("-D{define}")));
        flags.extend(profile.lists.flags.iter().cloned());
        let contents = ToolchainFile {
            toolchain: input.toolchain,
            position_independent: self.position_independent,
            shared: unit.shared.is_some(),
            cxx_std: input.cxx_std,
            cxx_gnu: is_gnu(unit),
            c_std_flag: self.c_std_flag(index),
            flags: &flags,
            link_flags: &profile.lists.link_flags,
            exported_flags: &self.inherited(List::Flags, &closure),
            exported_link_flags: &self.inherited(List::LinkFlags, &closure),
            prefix_path: &prefix_path,
            pkg_config_path: &system.pc_dirs,
        }
        .render();
        files.push(GeneratedFile { path: toolchain_file.clone(), contents });

        let mut args = vec![path_arg(&build.source_dir)];
        args.extend(build.options.iter().map(|(name, value)| format!("-D{name}={value}")));
        args.extend(cmake::configure_settings(&path_arg(&toolchain_file), &path_arg(&prefix)));
        let program = input.cmake.to_owned();
        let configure = self.push(Action {
            step: Step::CMakeConfigure { dir: base, files },
            package: unit.label().to_owned(),
            subject: unit.label().to_owned(),
            command: CommandSpec { program: program.clone(), args, cwd: build_dir.clone() },
            inputs: vec![build.source_dir.join(cmake::LISTS_FILE)],
            output: build_dir.join(cmake::CACHE_FILE),
            depfile: None,
            fingerprint: self
                .fingerprint(index, &format!("{CMAKE_DIR}/{}/configure", unit.label())),
            needs,
            after: Vec::new(),
        });

        let installed_libs = prefix.join(cmake::INSTALL_LIB_DIR);
        let shared = unit.shared.is_some();
        let os = self.os();
        let file_name = |lib: &str| match shared {
            true => libraries::linker_name(lib, os),
            false => layout::static_library(lib),
        };
        let libraries: Vec<PathBuf> =
            build.libs.iter().map(|lib| installed_libs.join(file_name(lib))).collect();
        let installed = libraries.first().cloned();
        let args = ["--build", &path_arg(&build_dir), "--target", "install"].map(str::to_owned);
        let action = self.push(Action {
            step: Step::CMakeBuild { prefix: prefix.clone(), libs: build.libs.clone(), shared },
            package: unit.label().to_owned(),
            subject: unit.label().to_owned(),
            command: CommandSpec { program, args: args.to_vec(), cwd: build_dir.clone() },
            inputs: build.inputs.iter().map(|file| unit.root.join(file)).collect(),
            output: installed.unwrap_or_else(|| build_dir.join(cmake::INSTALL_MANIFEST)),
            depfile: None,
            fingerprint: self.fingerprint(index, &format!("{CMAKE_DIR}/{}/build", unit.label())),
            needs: vec![configure],
            after: Vec::new(),
        });
        self.built[index] = Some(Built { libraries, action });
    }

    /// The description through which a CMake project finds a unit that the
    /// plan builds itself. It stands for the unit and all it depends on.
    fn imported(&self, index: usize) -> String {
        let units = self.input.units;
        let closure = link_order(units, index, false);
        let reached = self.statically_reached(&[index]);
        let mut libraries = self.linked_libraries(&closure, &reached, None).into_iter();
        let own = if has_library(&units[index]) { libraries.next() } else { None };
        let system = self.system(&closure);
        let mut links: Vec<String> = libraries.map(|library| path_arg(&library)).collect();
        links.extend(system.link_args());
        links.extend(system_lib_flags(units, &closure));
        if self.input.profile.link != LinkMode::Static {
            links.extend(run_path_args(&self.run_paths(&closure)));
        }
        let mut include_dirs: Vec<PathBuf> =
            closure.iter().flat_map(|&unit| self.include_dirs(unit)).collect();
        include_dirs.extend(system.include_dirs.iter().cloned());
        let mut defines = self.inherited(List::Defines, &closure);
        let system_defines = system.compile.iter().filter_map(|flag| flag.strip_prefix("-D"));
        defines.extend(system_defines.filter(|define| !define.is_empty()).map(str::to_owned));
        ImportedPackage {
            name: units[index].label(),
            shared: units[index].shared.is_some(),
            library: own.as_deref(),
            include_dirs: &include_dirs,
            defines: &defines,
            links: &links,
        }
        .render()
    }

    fn cmake_dir(&self, unit: usize) -> PathBuf {
        self.out_dir(unit).join(CMAKE_DIR).join(self.input.units[unit].label())
    }

    /// Where the units that depend on this one find its headers.
    fn include_dirs(&self, index: usize) -> Vec<PathBuf> {
        let unit = &self.input.units[index];
        match &unit.cmake {
            Some(build) => {
                let prefix = self.cmake_dir(index).join(CMAKE_PREFIX_DIR);
                build.include_dirs.iter().map(|dir| prefix.join(dir)).collect()
            }
            None => unit.include_dirs.clone(),
        }
    }

    /// Runs the unit's `[[generate]]` steps, once.
    fn generated(&mut self, index: usize) -> Generated {
        if let Some(generated) = &self.generated[index] {
            return generated.clone();
        }
        let unit = &self.input.units[index];
        let label = unit.label();
        let mut generated = Generated::default();
        for generator in &unit.generate {
            let step = generator.name.as_str();
            let dir = self.out_dir(index).join(GENERATED_DIR).join(label).join(step);
            let mut include_dirs = Vec::new();
            for invocation in generator.invocations(&unit.root, &dir) {
                let (subject, run) = match &invocation.input {
                    Some(input) => (format!("{label} {step} {input}"), format!("each/{input}")),
                    None => (format!("{label} {step}"), "once".to_owned()),
                };
                let built = generator.built_programs();
                let mut inputs = vec![generator.program.clone()];
                inputs
                    .extend(built.iter().filter(|program| **program != generator.program).cloned());
                inputs.extend(invocation.inputs);
                let fingerprint = format!("{GENERATED_DIR}/{label}/{step}/{run}");
                let action = self.push(Action {
                    step: Step::Generate {
                        dir: dir.clone(),
                        outputs: invocation.outputs.clone(),
                        built,
                    },
                    package: label.to_owned(),
                    subject,
                    command: CommandSpec {
                        program: generator.program.clone(),
                        args: invocation.args,
                        cwd: unit.root.clone(),
                    },
                    inputs,
                    output: invocation.outputs.first().cloned().unwrap_or_else(|| dir.clone()),
                    depfile: None,
                    fingerprint: self.fingerprint(index, &fingerprint),
                    needs: Vec::new(),
                    after: Vec::new(),
                });
                for output in invocation.outputs {
                    let relative = output.strip_prefix(&dir).unwrap_or(&output);
                    let relative = relative.to_string_lossy().into_owned();
                    if layout::is_source(&relative) {
                        let name = format!("{GENERATED_DIR}/{step}/{relative}");
                        generated.sources.push((output, name, action));
                        continue;
                    }
                    if include_dirs.is_empty() {
                        include_dirs.push(dir.clone());
                    }
                    if let Some(parent) = output.parent().map(Path::to_owned)
                        && !include_dirs.contains(&parent)
                    {
                        include_dirs.push(parent);
                    }
                    if !generated.other_files.contains(&action) {
                        generated.other_files.push(action);
                    }
                }
            }
            generated.include_dirs.extend(include_dirs);
        }
        self.generated[index] = Some(generated.clone());
        generated
    }

    fn compile(&mut self, index: usize, source: &str, role: Role) -> usize {
        let source_path = self.input.units[index].root.join(source);
        self.compile_file(index, source_path, source, role, None)
    }

    /// `name` is the source's path relative to the unit's root, or what
    /// stands for it; `writer` is the action that writes a generated source.
    fn compile_file(
        &mut self,
        index: usize,
        source_path: PathBuf,
        name: &str,
        role: Role,
        writer: Option<usize>,
    ) -> usize {
        let generated = self.generated(index);
        let input = self.input;
        let unit = &input.units[index];
        let toolchain = input.toolchain;
        let profile = input.profile;
        let is_root = index == input.root || index == input.test_root;
        let is_test = role == Role::Test;
        let is_c = layout::is_c_source(name);
        let relative = format!("{OBJ_DIR}/{}/{name}.o", unit.label());
        let object = self.out_dir(index).join(&relative);
        let depfile = object.with_extension("d");

        let mut args = Vec::new();
        let cxx_std = if is_gnu(unit) { &toolchain.cxx_std_gnu } else { &toolchain.cxx_std };
        let std_flag = if is_c { self.c_std_flag(index) } else { cxx_std.as_ref() };
        args.extend(std_flag.map(|std| std.flag.clone()));
        args.extend(profile_flags(profile));
        if self.position_independent {
            args.push("-fPIC".to_owned());
        }
        // Warnings in someone else's code are not the user's to fix.
        args.extend(if (is_root || unit.warnings) && !unit.is_recipe {
            vec!["-Wall".to_owned(), "-Wextra".to_owned()]
        } else {
            vec!["-w".to_owned()]
        });

        let own_flag = if unit.quote_own_includes { "-iquote" } else { "-I" };
        // Helpers of the tests, such as tests/support/temp_dir.hpp.
        let test_dir = is_test.then(|| unit.root.join(layout::TEST_DIR));
        let own_dirs = unit.include_dirs.iter().chain(&unit.private_include_dirs);
        for dir in own_dirs.chain(&generated.include_dirs).chain(&test_dir) {
            args.extend([own_flag.to_owned(), path_arg(dir)]);
        }

        let closure = link_order(input.units, index, is_test);
        let dependencies = closure.iter().filter(|&&other| other != index);
        // Headers that CMake installs are not there before it has run. Which
        // of them the source reads, and whether they changed, the depfile says.
        let mut after: Vec<usize> = generated
            .other_files
            .iter()
            .copied()
            .filter(|&action| Some(action) != writer)
            .collect();
        for &dependency in dependencies {
            for dir in self.include_dirs(dependency) {
                args.extend(["-isystem".to_owned(), path_arg(&dir)]);
            }
            if input.units[dependency].cmake.is_some() {
                after.extend(self.built[dependency].as_ref().map(|built| built.action));
            }
        }
        args.extend(self.system(&closure).compile_args());
        let list = |list| self.entries(&layers(list, &closure, role), list);
        args.extend(list(List::Defines).map(|define| format!("-D{define}")));
        if closure.iter().any(|&unit| uses_threads(&input.units[unit])) {
            args.push("-pthread".to_owned());
        }
        args.extend(list(List::Flags).cloned());
        args.extend(["-MD".to_owned(), "-MF".to_owned(), path_arg(&depfile)]);
        args.extend(["-c".to_owned(), path_arg(&source_path), "-o".to_owned(), path_arg(&object)]);

        let driver = toolchain.driver(is_c);
        let args = driver.args.iter().cloned().chain(args).collect();
        self.push(Action {
            step: Step::Compile { source: source_path.clone() },
            package: unit.label().to_owned(),
            subject: format!("{} {name}", unit.label()),
            command: CommandSpec { program: driver.program.clone(), args, cwd: unit.root.clone() },
            inputs: vec![source_path],
            output: object,
            depfile: Some(depfile),
            fingerprint: self.fingerprint(index, &relative),
            needs: writer.into_iter().collect(),
            after,
        })
    }

    fn executable(
        &mut self,
        root: usize,
        linked: &Linked<'_>,
        role: Role,
        units: &[usize],
    ) -> Executable {
        let objects: Vec<usize> =
            linked.sources.iter().map(|source| self.compile(root, source, role)).collect();
        let path = match self.bundled {
            Some(_) => self.input.out_dir.join(BUNDLE_LINK_DIR).join(&linked.file),
            None => layout::executable_path(self.input.out_dir, &linked.file),
        };
        let c_only = linked.sources.iter().all(|source| layout::is_c_source(source))
            && units.iter().all(|&unit| is_c_only(&self.input.units[unit]));
        let mut from = vec![root];
        if role == Role::Test {
            from.extend(self.input.units[root].dev_dependencies.iter().copied());
        }
        let reached = self.statically_reached(&from);
        self.link(&objects, units, &reached, &path, c_only);
        Executable { name: linked.name.to_owned(), path }
    }

    /// Links the objects of a unit and the libraries it needs into its
    /// shared library, which has no undefined symbols of its own.
    fn shared_library(&mut self, index: usize, objects: &[usize], file_name: String) {
        let input = self.input;
        let units = input.units;
        let unit = &units[index];
        let output = self.out_dir(index).join(LIB_DIR).join(&file_name);
        let closure = link_order(units, index, false);
        let reached = self.statically_reached(&unit.dependencies);
        let os = self.os();

        let mut args = vec!["-shared".to_owned()];
        args.push(match os {
            Some(Os::Macos) => format!("-Wl,-install_name,@rpath/{file_name}"),
            _ => format!("-Wl,-soname,{file_name}"),
        });
        let mut inputs: Vec<PathBuf> =
            objects.iter().map(|&object| self.plan.actions[object].output.clone()).collect();
        let mut needs = objects.to_vec();
        for &dependency in &closure[1..] {
            if let Some(built) = self.built[dependency]
                .as_ref()
                .filter(|_| reached.contains(&dependency) || units[dependency].shared.is_some())
            {
                inputs.extend(built.libraries.iter().cloned());
                needs.push(built.action);
            }
        }
        args.extend(inputs.iter().map(|input| path_arg(input)));
        let system = self.system(&closure);
        inputs.extend(system.libraries.iter().cloned());
        let link_flags: Vec<Layer> = layers(List::LinkFlags, &closure, Role::Library)
            .into_iter()
            .filter(|layer| !matches!(layer, Layer::Own(_)))
            .collect();
        args.extend(self.entries(&link_flags, List::LinkFlags).cloned());
        args.extend(system.link_args());
        args.extend(system_lib_flags(units, &closure));
        // Clang links the runtimes of its sanitizers into programs only.
        let profile = &input.profile.lists;
        let sanitized = profile
            .flags
            .iter()
            .chain(&profile.link_flags)
            .any(|flag| flag.starts_with("-fsanitize"));
        if os != Some(Os::Macos) && !sanitized {
            args.push("-Wl,--no-undefined".to_owned());
        }
        args.extend(run_path_args(&self.run_paths(&closure)));
        args.extend(["-o".to_owned(), path_arg(&output)]);

        let c_only = closure.iter().all(|&unit| is_c_only(&units[unit]));
        let driver = input.toolchain.driver(c_only);
        let action = self.push(Action {
            step: Step::Link,
            package: unit.label().to_owned(),
            subject: file_name.clone(),
            command: CommandSpec {
                program: driver.program.clone(),
                args: driver.args.iter().cloned().chain(args).collect(),
                cwd: unit.root.clone(),
            },
            inputs,
            output: output.clone(),
            depfile: None,
            fingerprint: self.fingerprint(index, &format!("{LIB_DIR}/{file_name}")),
            needs,
            after: Vec::new(),
        });
        self.built[index] = Some(Built { libraries: vec![output], action });
    }

    /// The units reached from `from` through units that are not shared:
    /// those whose code goes into the same image.
    fn statically_reached(&self, from: &[usize]) -> BTreeSet<usize> {
        libraries::statically_reached(&library_nodes(self.input.units), from)
    }

    /// The libraries an image links of `units`, in link order: the archives
    /// of those it `reached`, and every shared library, but `except` its own.
    fn linked_libraries(
        &self,
        units: &[usize],
        reached: &BTreeSet<usize>,
        except: Option<usize>,
    ) -> Vec<PathBuf> {
        let linked = units
            .iter()
            .filter(|&&unit| Some(unit) != except)
            .filter(|&&unit| reached.contains(&unit) || self.input.units[unit].shared.is_some());
        linked.flat_map(|&unit| self.built[unit].iter().flat_map(|b| b.libraries.clone())).collect()
    }

    /// The directories of the shared libraries of `units` that the loader
    /// does not search anyway: those fracht builds, then the system's.
    fn run_paths(&self, units: &[usize]) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        for &unit in units.iter().filter(|&&unit| self.input.units[unit].shared.is_some()) {
            let built = self.built[unit].iter().flat_map(|built| &built.libraries);
            for dir in built.filter_map(|library| library.parent()) {
                if !dirs.iter().any(|known| known == dir) {
                    dirs.push(dir.to_owned());
                }
            }
        }
        for dir in self.system(units).run_paths {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        dirs
    }

    fn os(&self) -> Option<Os> {
        self.input.toolchain.target.target().os
    }

    /// A program of C only is linked with the C compiler, which leaves out
    /// the C++ runtime. `reached` are the units whose archives it links.
    fn link(
        &mut self,
        objects: &[usize],
        units: &[usize],
        reached: &BTreeSet<usize>,
        output: &Path,
        c_only: bool,
    ) {
        let input = self.input;
        let root = &input.units[input.root];
        let mut inputs: Vec<PathBuf> =
            objects.iter().map(|&object| self.plan.actions[object].output.clone()).collect();
        let mut needs = objects.to_vec();
        for &unit in units {
            let linked = reached.contains(&unit) || input.units[unit].shared.is_some();
            if let Some(built) = self.built[unit].as_ref().filter(|_| linked) {
                inputs.extend(built.libraries.iter().cloned());
                needs.push(built.action);
            }
        }

        let mut args: Vec<String> = inputs.iter().map(|input| path_arg(input)).collect();
        let system = self.system(units);
        inputs.extend(system.libraries.iter().cloned());
        let link_flags = layers(List::LinkFlags, units, Role::Main);
        args.extend(self.entries(&link_flags, List::LinkFlags).cloned());
        match input.profile.link {
            LinkMode::Dynamic => {}
            LinkMode::StaticRuntime if c_only => args.push("-static-libgcc".to_owned()),
            LinkMode::StaticRuntime => {
                args.extend(["-static-libstdc++".to_owned(), "-static-libgcc".to_owned()])
            }
            LinkMode::Static => args.push("-static".to_owned()),
        }
        args.extend(system.link_args());
        args.extend(system_lib_flags(input.units, units));
        let file_name = output.file_name().unwrap_or_default().to_string_lossy();
        // A fully static program loads no library, so it needs no run path.
        if input.profile.link != LinkMode::Static {
            let run_paths = self.run_paths(units);
            match self.bundled {
                None => args.extend(run_path_args(&run_paths)),
                Some(bundled) => {
                    let libraries = bundled.get(file_name.as_ref()).map_or(&[][..], Vec::as_slice);
                    args.extend(bundle_link_args(&run_paths, libraries));
                }
            }
        }
        args.extend(["-o".to_owned(), path_arg(output)]);
        let (bin_dir, subject) = match self.bundled {
            Some(_) => (BUNDLE_LINK_DIR, format!("{file_name} for the bundle")),
            None => (layout::BIN_DIR, file_name.to_string()),
        };

        let driver = input.toolchain.driver(c_only);
        self.push(Action {
            step: Step::Link,
            package: root.label().to_owned(),
            subject,
            command: CommandSpec {
                program: driver.program.clone(),
                args: driver.args.iter().cloned().chain(args).collect(),
                cwd: root.root.clone(),
            },
            inputs,
            output: output.to_owned(),
            depfile: None,
            fingerprint: input.out_dir.join(FINGERPRINT_DIR).join(bin_dir).join(file_name.as_ref()),
            needs,
            after: Vec::new(),
        });
    }

    /// The entries of `list` in `layers`, in order.
    fn entries<'a>(
        &'a self,
        layers: &[Layer],
        list: List,
    ) -> impl Iterator<Item = &'a String> + use<'a> {
        let units = self.input.units;
        let lists: Vec<&Lists<String>> = layers
            .iter()
            .map(|layer| match *layer {
                Layer::Profile => &self.input.profile.lists,
                Layer::Exports(unit) => &units[unit].exported,
                Layer::Own(unit) => &units[unit].own,
                Layer::Test(unit) => &units[unit].test,
            })
            .collect();
        lists.into_iter().flat_map(move |lists| list.of(lists))
    }

    /// What `closure[0]` passes on of `list`: the exports of the layers of
    /// `list` without the profile and its own settings.
    fn inherited(&self, list: List, closure: &[usize]) -> Vec<String> {
        let layers: Vec<Layer> = layers(list, closure, Role::Library)
            .into_iter()
            .filter(|layer| matches!(layer, Layer::Exports(_)))
            .collect();
        self.entries(&layers, list).cloned().collect()
    }

    /// The system dependencies of `units`, given in link order.
    fn system(&self, units: &[usize]) -> SystemFlags {
        SystemFlags::merged(units.iter().map(|&unit| &self.input.units[unit].system))
    }

    /// Each unit's C sources are compiled with its own standard; the
    /// toolchain has the flag of every standard the units name.
    fn c_std_flag(&self, unit: usize) -> Option<&StdFlag> {
        let toolchain = self.input.toolchain;
        self.input.units[unit].c_std.and_then(|std| toolchain.c_stds.get(&std))
    }

    fn out_dir(&self, unit: usize) -> &Path {
        self.input.units[unit].out_dir.as_deref().unwrap_or(self.input.out_dir)
    }

    fn fingerprint(&self, unit: usize, relative_output: &str) -> PathBuf {
        self.out_dir(unit).join(FINGERPRINT_DIR).join(relative_output)
    }

    fn push(&mut self, action: Action) -> usize {
        self.plan.actions.push(action);
        self.plan.actions.len() - 1
    }
}

/// The run path of a program in a bundle, the directories the linker finds
/// what the libraries need in, and the libraries, kept even where the
/// toolchain links only what is needed.
fn bundle_link_args(run_paths: &[PathBuf], libraries: &[PathBuf]) -> Vec<String> {
    let mut args = vec![format!("-Wl,-rpath,{}", crate::bundle::RUN_PATH)];
    args.extend(run_paths.iter().map(|dir| format!("-Wl,-rpath-link,{}", path_arg(dir))));
    if !libraries.is_empty() {
        args.push("-Wl,--no-as-needed".to_owned());
        args.extend(libraries.iter().map(|library| path_arg(library)));
    }
    args
}

fn run_path_args(dirs: &[PathBuf]) -> Vec<String> {
    dirs.iter().map(|dir| format!("-Wl,-rpath,{}", path_arg(dir))).collect()
}

fn is_gnu(unit: &Unit) -> bool {
    unit.cxx_std.is_some_and(|std| std.gnu)
}

/// What CMake builds may be C++ even if its project declares only C.
fn is_c_only(unit: &Unit) -> bool {
    let mut sources = unit.library_sources.iter().chain(generate::sources(&unit.generate));
    unit.cmake.is_none() && sources.all(|source| layout::is_c_source(source))
}

/// Whether the plan archives a library of the unit's own sources.
fn has_library(unit: &Unit) -> bool {
    !unit.library_sources.is_empty() || generate::sources(&unit.generate).next().is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum List {
    Defines,
    Flags,
    LinkFlags,
}

impl List {
    fn of(self, lists: &Lists<String>) -> &[String] {
        match self {
            Self::Defines => &lists.defines,
            Self::Flags => &lists.flags,
            Self::LinkFlags => &lists.link_flags,
        }
    }
}

/// Where the entries of a list on a command line come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layer {
    /// The profile of the build.
    Profile,
    /// `[exports]` of a unit.
    Exports(usize),
    /// `[build]` of a unit.
    Own(usize),
    /// `[build.test]` of a unit.
    Test(usize),
}

/// The layers of `list` on the command line for `closure[0]` with `role`,
/// in the order in which their entries are written. `closure` is the unit
/// and what it depends on, as [`link_order`] gives them.
///
/// Defines and flags are compiled in, and a later entry overrides an earlier
/// one: the profile's, then the exports of the closure with the deepest
/// dependency first and the unit's own exports last, then the unit's own
/// lists, and for a test source its test lists last of all.
///
/// Link flags are for the program of `closure[0]`, the root. The exports
/// come in link order, each package before its dependencies, as for the
/// libraries they follow, and not de-duplicated, because flags may come in
/// pairs such as `-framework Cocoa`. Then the profile's, then the root's own.
fn layers(list: List, closure: &[usize], role: Role) -> Vec<Layer> {
    let Some(&unit) = closure.first() else { return Vec::new() };
    let exports = closure.iter().map(|&unit| Layer::Exports(unit));
    match list {
        List::Defines | List::Flags => {
            let test = (role == Role::Test).then_some(Layer::Test(unit));
            std::iter::once(Layer::Profile)
                .chain(exports.rev())
                .chain([Layer::Own(unit)])
                .chain(test)
                .collect()
        }
        List::LinkFlags => exports.chain([Layer::Profile, Layer::Own(unit)]).collect(),
    }
}

fn uses_threads(unit: &Unit) -> bool {
    unit.system_libs.iter().any(|lib| lib == "pthread")
}

/// In link order: each package's libraries as written, a package before its
/// dependencies. A library named twice keeps its last place, so that it
/// comes after everything that needs it, as a single-pass linker requires.
fn system_lib_flags(units: &[Unit], linked: &[usize]) -> Vec<String> {
    let libs: Vec<&str> =
        linked.iter().flat_map(|&unit| &units[unit].system_libs).map(String::as_str).collect();
    let last = |(index, lib): &(usize, &&str)| !libs[index + 1..].contains(lib);
    let flag =
        |lib: &str| if lib == "pthread" { "-pthread".to_owned() } else { format!("-l{lib}") };
    libs.iter().enumerate().filter(last).map(|(_, lib)| flag(lib)).collect()
}

fn profile_flags(profile: &Profile) -> Vec<String> {
    let mut flags = vec![optimization_flag(profile.opt_level).to_owned()];
    if profile.debug {
        flags.push("-g".to_owned());
    }
    if profile.opt_level != OptLevel::O0 {
        flags.push("-DNDEBUG".to_owned());
    }
    flags
}

fn optimization_flag(level: OptLevel) -> &'static str {
    match level {
        OptLevel::O0 => "-O0",
        OptLevel::O1 => "-O1",
        OptLevel::O2 => "-O2",
        OptLevel::O3 => "-O3",
        OptLevel::Size => "-Os",
    }
}

fn path_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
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
        assert!(
            app_cpp[1].contains("-DZIP_FAST ") && app_cpp[1].contains("build/dev/test/obj/app")
        );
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
        let files: Vec<&str> = database
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["file"].as_str().unwrap())
            .collect();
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
        assert!(
            alone.actions.iter().all(|action| action.needs.is_empty() && action.after.is_empty())
        );
    }

    #[test]
    fn package_of_headers_with_generated_sources_has_a_library_that_its_users_link() {
        let app =
            Unit { main: Some("src/main.cpp".to_owned()), dependencies: vec![1], ..native("app") };
        let widgets =
            Unit { library_sources: Vec::new(), generate: vec![moc()], ..native("widgets") };
        let plan = planned(&[app, widgets], false);
        let link = joined(plan.actions.last().unwrap());
        assert!(link.contains("/work/app/build/dev/lib/libwidgets.a"), "{link}");
        let app_cpp = plan.actions.iter().find(|a| a.subject == "app src/app.cpp").unwrap();
        assert!(!joined(app_cpp).contains("generated"), "generated headers are the package's own");
        let titles: Vec<String> = plan.actions.iter().map(Action::title).collect();
        assert!(
            titles.contains(&"Generating widgets moc include/app/v.hpp".to_owned()),
            "{titles:?}"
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
        let libraries: BTreeMap<String, Vec<PathBuf>> = [(
            "app".to_owned(),
            vec!["/opt/z/lib/libz.so.1".into(), "/opt/z/lib/libzdep.so.2".into()],
        )]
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
        let low =
            Unit { system_libs: vec!["pthread".to_owned(), "rt".to_owned()], ..native("low") };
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
            position("libapp.a") < position("libmid.a")
                && position("libmid.a") < position("liblow.a"),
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
        assert!(
            compile("zlib src/zlib.cpp").contains(" -w "),
            "a recipe's code is never the user's"
        );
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
        let compile =
            plan.actions.iter().find(|a| a.subject == "app src/bin/zip/util.cpp").unwrap();
        assert!(
            joined(compile)
                .contains("-Wall -Wextra -iquote /work/app/include -iquote /work/app/src")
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
        let units =
            [app, exporting("mid", vec![2]), exporting("low", vec![]), exporting("gt", vec![])];
        let plan = planned(&units, true);
        let args = |subject: &str| {
            let action = plan.actions.iter().find(|a| a.subject == subject).unwrap();
            joined(action)
        };
        let tail = |args: String, from: &str| args[args.find(from).unwrap()..].to_owned();

        let own = tail(args("app src/app.cpp"), "-flow");
        assert!(
            own.starts_with(
                "-flow -include low.h -fmid -include mid.h -fapp -include app.h -fown -MD"
            ),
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
            joined(compile)
                .contains("-DLEVEL=d -DLEVEL=a -DLEVEL=b -DLEVEL=t-exported -DLEVEL=t -MD"),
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
        let tls = Unit {
            dependencies: vec![2],
            system_libs: libs(&["ssl", "crypto", "z"]),
            ..native("tls")
        };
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
        let args =
            |subject: &str| joined(plan.actions.iter().find(|a| a.subject == subject).unwrap());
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
                    "-DCHECKED -DLOW -DAPP_API -DOWN -DDATA=\"/work/app/tests/data\" -fsanitize=address \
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
        assert!(
            args("app src/legacy.c").starts_with("-std=gnu99 -O0"),
            "{}",
            args("app src/legacy.c")
        );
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
            assert!(
                described.contents.contains(line),
                "{line} is missing in {}",
                described.contents
            );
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
        assert_eq!(
            plan.run_paths,
            [lib, &format!("{mesh_dir}/lib"), "/opt/z/lib"].map(PathBuf::from)
        );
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
        assert!(
            args.starts_with("-shared -Wl,-install_name,@rpath/libgeometry.1.dylib "),
            "{args}"
        );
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
    fn a_cmake_package_built_as_shared_libraries_is_linked_by_them_and_a_shared_one_is_described_so()
     {
        let app = Unit {
            main: Some("src/main.cpp".to_owned()),
            dependencies: vec![1, 2],
            ..native("app")
        };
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
                shared: true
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
}
