//! Turns packages, a toolchain and a profile into the commands that build
//! them. Nothing here touches the file system, so a plan can be inspected,
//! written out as a compilation database, or executed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::c_std::CStd;
use crate::checksum::Sha256;
use crate::compiler::{CompilerFamily, HeaderReport, Invocation};
use crate::cxx_std::{CxxStandard, CxxStd};
use crate::generate::{self, Generator};
use crate::layout::{self, Program};
use crate::libraries::{self, Soversion};
use crate::manifest::{LinkMode, Lists, Profile};
use crate::name::PackageName;
use crate::pkg_config::{
    InstalledExports, ModuleName, ModulePattern, SystemDependency, SystemFlags,
};
use crate::target::Os;
use crate::toolchain::{StdFlag, Toolchain};

mod cmake_build;
mod compile;
mod exports;
mod generated;
mod library;
mod link;
mod lists;

#[cfg(test)]
use lists::{Layer, List, layers};

pub use exports::{dependency_closure, installable_now, pending_exports};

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
    /// The modules of the `.pc` files of the install that name the rest of what
    /// the package exports, if the manifest says so.
    pub pkg_config: Vec<ModulePattern>,
    /// Whether what the modules name is in `libs` and the lists of the unit,
    /// which is so once the build installed. Meaningless without modules.
    pub resolved: bool,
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

impl CommandSpec {
    fn of(invocation: Invocation, cwd: PathBuf) -> Self {
        Self { program: invocation.program, args: invocation.args, cwd }
    }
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
        /// Whether `[exports] pkg-config` names them, so that the libraries
        /// that the build installs without them are the choice of the modules.
        pkg_config: bool,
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
        match self {
            Self::CMakeConfigure { .. } | Self::CMakeBuild { .. } => true,
            Self::Compile { .. } | Self::Archive | Self::Link | Self::Generate { .. } => false,
        }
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
    /// How the step reports the further files it read.
    pub headers: Option<HeaderReport>,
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

/// Adds what the modules of a CMake build's install named to what the manifest
/// wrote beside `pkg-config`. The modules' libraries come first, then the
/// listed ones they do not hold, which fill in what a `.pc` file misses and
/// so belong at the end of the link line, where a library that others need goes.
/// A define, system library or directory that is listed already is not added again.
pub fn take_installed_exports(unit: &mut Unit, exports: &InstalledExports) {
    let Some(build) = &mut unit.cmake else { return };
    let listed = std::mem::take(&mut build.libs);
    build.libs = exports.libs.clone();
    build.libs.extend(listed.into_iter().filter(|lib| !exports.libs.contains(lib)));
    let add = |into: &mut Vec<String>, more: &[String]| {
        for item in more {
            if !into.contains(item) {
                into.push(item.clone());
            }
        }
    };
    add(&mut build.include_dirs, &exports.include_dirs);
    build.resolved = true;
    add(&mut unit.exported.defines, &exports.defines);
    add(&mut unit.system_libs, &exports.system_libs);
    unit.exported.link_flags.extend(exports.link_flags.iter().cloned());
}

/// Where the CMake build of `package` installs to, if `plan` has one.
pub fn cmake_prefix<'a>(plan: &'a BuildPlan, package: &str) -> Option<&'a Path> {
    plan.actions.iter().find_map(|action| match &action.step {
        Step::CMakeBuild { prefix, .. } if action.subject == package => Some(prefix.as_path()),
        _ => None,
    })
}

/// The part of `plan` that installs the CMake builds of `packages`: those
/// builds and everything they wait for, and nothing else.
pub fn only_installing(plan: &BuildPlan, packages: &[&str]) -> BuildPlan {
    let mut wanted = vec![false; plan.actions.len()];
    let mut open: Vec<usize> = plan
        .actions
        .iter()
        .enumerate()
        .filter(|(_, action)| {
            matches!(action.step, Step::CMakeBuild { .. })
                && packages.contains(&action.subject.as_str())
        })
        .map(|(index, _)| index)
        .collect();
    while let Some(index) = open.pop() {
        if std::mem::replace(&mut wanted[index], true) {
            continue;
        }
        let action = &plan.actions[index];
        open.extend(action.needs.iter().chain(&action.after));
    }
    let mut renumbered = vec![0; plan.actions.len()];
    let kept = (0..wanted.len()).filter(|&index| wanted[index]);
    for (new, old) in kept.enumerate() {
        renumbered[old] = new;
    }
    let renumber = |indices: &[usize]| -> Vec<usize> {
        indices.iter().filter(|&&index| wanted[index]).map(|&index| renumbered[index]).collect()
    };
    let actions = plan.actions.iter().zip(&wanted).filter(|(_, wanted)| **wanted);
    let actions = actions.map(|(action, _)| Action {
        needs: renumber(&action.needs),
        after: renumber(&action.after),
        ..action.clone()
    });
    BuildPlan { actions: actions.collect(), ..BuildPlan::default() }
}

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
    /// The part of `include_dirs` that the units depending on this one search too:
    /// those of the steps with `public = true`.
    public_dirs: Vec<PathBuf>,
    /// The actions of those steps that write headers.
    public_actions: Vec<usize>,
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
    plan_with(input, None, input.toolchain.family())
}

/// The plan of [`plan`] without tests, but with each program linked for a
/// bundle: into [`BUNDLE_LINK_DIR`], with a run path relative to the
/// program instead of the absolute ones, and with `libraries`, by program
/// name, named on the link line, so that each is loaded as the program's
/// own. A library that only another library needs would otherwise be
/// searched for in that library's run path, which may lead to where it
/// was built. The other actions are those of the build and are fresh after it.
pub fn bundle(input: &PlanInput<'_>, libraries: &BTreeMap<String, Vec<PathBuf>>) -> BuildPlan {
    plan_with(&PlanInput { with_tests: false, ..*input }, Some(libraries), input.toolchain.family())
}

fn plan_with<'a>(
    input: &'a PlanInput<'a>,
    bundled: Option<&'a BTreeMap<String, Vec<PathBuf>>>,
    family: &'a dyn CompilerFamily,
) -> BuildPlan {
    let mut planner = Planner {
        input,
        family,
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
    family: &'a dyn CompilerFamily,
    plan: BuildPlan,
    built: Vec<Option<Built>>,
    generated: Vec<Option<Generated>>,
    /// The libraries each program names when it is linked for a bundle.
    bundled: Option<&'a BTreeMap<String, Vec<PathBuf>>>,
    /// Whether everything is compiled as position-independent code, because some unit is shared.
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
        Some(build) => !build.libs.is_empty() || !build.pkg_config.is_empty(),
        None => has_library(unit),
    }
}

impl Planner<'_> {
    fn os(&self) -> Option<Os> {
        self.input.toolchain.target.target().os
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

fn uses_threads(unit: &Unit) -> bool {
    unit.system_libs.iter().any(|lib| lib == "pthread")
}

fn path_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests;
