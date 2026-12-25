//! The builds most commands share: place the units of each graph, plan,
//! write the compilation database, build.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use fracht_core::build_libraries::{self, Libraries};
use fracht_core::combine::{self, Combined, Part};
use fracht_core::conan::ConanTable;
use fracht_core::cxx_std::CxxStd;
use fracht_core::environment::ToolEnvironment;
use fracht_core::manifest::{LinkMode, Profile, ProfileKind};
use fracht_core::name::{PackageName, package_id};
use fracht_core::pkg_config::{
    DependencyInstall, InstalledExports, ModuleFile, Note, unexported_requirements,
};
use fracht_core::placement::{self, Key, Placeable};
use fracht_core::plan::{self, Action, BuildPlan, PlanInput, Step, Unit};
use fracht_core::run_env::{BundleValue, MergeError, Merged, VariableName};
use fracht_core::target::{CfgFacts, CompilerKind, Platform, Target, TargetName};
use fracht_core::toolchain::Toolchain;
use fracht_core::{cmake, compdb, generate, language, layout};
use fracht_ops::conan::{self, ConanError, Environments};
use fracht_ops::detect::Env;
use fracht_ops::execute::{self, BuildLock, Options, Progress, Salt};
use fracht_ops::generate::{self as generators, ToolSearch};
use fracht_ops::graph::{self, Graph, GraphError, Loaded, Locking, Machines, Origin};
use fracht_ops::package::Package;
use fracht_ops::run_env;
use fracht_ops::{fsx, pkg_config};

use crate::Context;
use crate::error::CliError;
use crate::graphs::{self, FeatureOptions, NetworkOptions};
use crate::scope::{PackageSelection, Scope};
use crate::shell::{self, Shell};
use crate::toolchains::{Compilers, Toolchains, add_c_standards, add_cxx_dialects};

#[derive(clap::Args)]
pub struct BuildOptions {
    /// Build with optimizations, into build/release
    #[arg(long)]
    release: bool,
    /// Number of parallel jobs; defaults to the number of CPUs
    #[arg(short, long, value_name = "N")]
    jobs: Option<usize>,
    /// Fail if Fracht.lock would have to change
    #[arg(long)]
    locked: bool,
    /// Build for this target with its cross compiler <TRIPLE>-g++, into build/target/<TRIPLE>
    #[arg(long, value_name = "TRIPLE")]
    target: Option<TargetName>,
    #[command(flatten)]
    pub features: FeatureOptions,
    #[command(flatten)]
    pub network: NetworkOptions,
    #[command(flatten)]
    pub selection: PackageSelection,
}

pub struct BuildSession {
    pub graph: Graph,
    pub toolchain: Toolchain,
    units: Vec<Unit>,
    test_root: usize,
    cmake: PathBuf,
    profile_kind: ProfileKind,
    profile: Profile,
    target: Option<TargetName>,
    out_dir: PathBuf,
    conan: Rc<ConanEnvironments>,
    /// What the tools of `[[generate]]` steps get besides a build step's environment.
    tools: ToolEnvironment,
    jobs: usize,
    /// The builds of the build-dependencies whose programs the steps run,
    /// each after those it needs.
    tool_builds: Vec<ToolSession>,
}

/// The build of a build-dependency, for the machine that builds.
pub struct ToolSession {
    pub session: BuildSession,
    /// Whether the build needs it, rather than only the tests.
    for_build: bool,
}

/// The environments that Conan generated for `[conan]` of the root
/// manifest, read when a build of the command first needs them, so that
/// the shell starts at most once.
#[derive(Default)]
pub struct ConanEnvironments {
    /// Where `[conan]` installed, if it applies.
    dir: Option<PathBuf>,
    read: OnceCell<Environments>,
}

impl ConanEnvironments {
    pub fn new(scope: &Scope, target: Option<&TargetName>) -> Self {
        let dir = scope.root_tables.conan.as_ref().map(|_| layout::conan_dir(&scope.dir, target));
        Self { dir, read: OnceCell::new() }
    }

    pub fn get(&self) -> Result<&Environments, ConanError> {
        if let Some(read) = self.read.get() {
            return Ok(read);
        }
        let read = match &self.dir {
            Some(dir) => conan::environments(dir)?,
            None => Environments::default(),
        };
        Ok(self.read.get_or_init(|| read))
    }
}

/// The builds of the members a command acts on: of the package, or of
/// the selected members of a workspace, which share `build/`.
pub struct Builds {
    pub scope: Scope,
    pub sessions: Vec<BuildSession>,
    /// When the installs that came before the build began, which `Finished` counts.
    install_began: Option<Instant>,
}

impl Builds {
    pub fn open(context: &Context, options: &BuildOptions) -> crate::Result<Self> {
        let scope = Scope::find(context, &options.selection)?;
        let locking = if options.locked { Locking::Frozen } else { Locking::Keep };
        let features = Some(&options.features);
        let env = Env::from_process().with_target(options.target.clone());
        // Tools run on the machine that builds: its compiler, which CXX, CC
        // and AR do not name in a cross build, since there they name the target's.
        let host_env = match &options.target {
            Some(_) => Env { cxx: None, cc: None, ar: None, target: None, path: env.path.clone() },
            None => env.clone(),
        };
        let mut toolchains = Toolchains::new(&env);
        let mut host_toolchains = Toolchains::new(&host_env);
        let level = scope.selected().next().and_then(|package| package.manifest.package.cxx_std);
        let (loaded, session) = graphs::load_checking_vendor(
            context,
            &scope,
            &options.network,
            &locking,
            features,
            Some(&Detected {
                target: RefCell::new(&mut toolchains),
                host: options.target.is_some().then(|| RefCell::new(&mut host_toolchains)),
                level: level.map(|std| std.level),
            }),
            true,
        )?;
        let Loaded { graphs, homes, .. } = loaded;
        check_build_dir(&scope.dir.join(layout::BUILD_DIR))?;
        note_unused_conan(context, &graphs, &scope);
        note_links_leading_out(context, &graphs);
        crate::libraries::warn(context, &graphs, &scope);
        let conan_table = conan_table(&scope, &graphs, &mut toolchains)?;
        let generated = install_conan(
            context,
            &scope,
            options.target.as_ref(),
            conan_table.as_ref(),
            &env,
            session.http.offline(),
        )?;
        let profile_kind = if options.release { ProfileKind::Release } else { ProfileKind::Dev };
        let profile = scope.root_tables.profile.profile(profile_kind);
        let no_homes = BTreeMap::new();
        let placing = Placing {
            scope: &scope,
            target: options.target.as_ref(),
            profile_kind,
            profile: &profile,
            homes: &no_homes,
            beside: None,
        };
        let homes = home_keys(&homes, &placing, &mut toolchains);
        let placing = Placing { homes: &homes, ..placing };
        let conan = Rc::new(ConanEnvironments::new(&scope, options.target.as_ref()));
        let host = options.target.is_some().then_some(&mut host_toolchains);
        let mut compilers = Compilers { target: &mut toolchains, host };
        let sessions = graphs
            .into_iter()
            .map(|graph| {
                BuildSession::new(
                    context,
                    graph,
                    &placing,
                    &mut compilers,
                    (&generated, Rc::clone(&conan)),
                    options,
                )
            })
            .collect::<crate::Result<_>>()?;
        Ok(Self { scope, sessions, install_began: None })
    }

    /// Has the CMake packages whose `[exports]` name `pkg-config` modules installed,
    /// so that what the modules say is known when the builds are planned, which
    /// the commands do after this. `with_tests` includes what only the tests use.
    /// Without `install` nothing is built and only an install that is there is read.
    pub fn resolve_exports(
        &mut self,
        context: &Context,
        with_tests: bool,
        install: bool,
    ) -> crate::Result<()> {
        let pending = |session: &BuildSession| session.has_unread_exports(with_tests);
        let mut lock = None;
        for index in 0..self.sessions.len() {
            if install && lock.is_none() && pending(&self.sessions[index]) {
                self.install_began.get_or_insert_with(Instant::now);
                lock = Some(self.lock(context)?);
            }
            self.sessions[index].resolve_exports(context, with_tests, install)?;
        }
        Ok(())
    }

    /// The packages whose `pkg-config` modules are not read, after
    /// [`Builds::resolve_exports`] had nothing to read them from.
    pub fn unread_exports(&self, with_tests: bool) -> Vec<String> {
        let mut names: Vec<String> =
            self.sessions.iter().flat_map(|session| session.unread_exports(with_tests)).collect();
        names.sort();
        names.dedup();
        names
    }

    /// The one build of a command that acts on one package.
    pub fn one(&self, command: &str) -> crate::Result<&BuildSession> {
        self.scope.one(command)?;
        Ok(self.sessions.first().ok_or(CliError::NothingToBuild)?)
    }

    /// Waits until no other command uses the build directory.
    pub fn lock(&self, context: &Context) -> crate::Result<BuildLock> {
        let build_dir = self.scope.dir.join(layout::BUILD_DIR);
        Ok(execute::lock_build_dir(&build_dir, || waiting(context))?)
    }

    /// Writes `build/compile_commands.json`, covering the tests as well so
    /// that editors understand every file of the package. In a workspace
    /// the sources of the members not built now keep their entries.
    pub fn write_compile_commands(&self) -> crate::Result<PathBuf> {
        let path = layout::compile_commands_file(&self.scope.dir);
        let plans: Vec<BuildPlan> = self.sessions.iter().map(|build| build.plan(true)).collect();
        let names = self.sessions.iter().map(|build| build.root().manifest.package.name.as_str());
        let plans: Vec<(&BuildPlan, &str)> = plans.iter().zip(names).collect();
        let previous = fsx::read_small_text(&path, fsx::Small::BUILD_STATE).ok();
        let contents = match &self.scope.workspace {
            None => {
                compdb::database(plans.first().map_or(&BuildPlan::default(), |(plan, _)| plan))?
            }
            Some(workspace) => {
                let built: Vec<&Path> =
                    self.sessions.iter().map(|build| build.root().root.as_path()).collect();
                let kept = |file: &str| {
                    let member = workspace.member_of(Path::new(file));
                    member.is_some_and(|member| !built.contains(&member))
                };
                compdb::database_of(&plans, previous.as_deref(), kept)?
            }
        };
        // Rewriting an unchanged file would make editors reload it for nothing.
        if previous.as_ref() != Some(&contents) {
            fsx::replace(&path, contents)?;
        }
        Ok(path)
    }

    /// Builds `plans`, one for each session, under one lock, as one graph.
    pub fn build(&self, context: &Context, plans: &[BuildPlan]) -> crate::Result<()> {
        let started = self.install_began.unwrap_or_else(Instant::now);
        let _lock = self.lock(context)?;
        self.write_compile_commands()?;
        let builds: Vec<(&BuildSession, &BuildPlan)> = self.sessions.iter().zip(plans).collect();
        let tools = tool_plans(&builds);
        execute(context, &with_tools(&tools, &builds))?;
        if let Some(build) = self.sessions.first() {
            build.finished(context, started);
        }
        Ok(())
    }

    /// The actions that building `plans` would run, each once, those of the
    /// tools included.
    pub fn actions(&self, plans: &[BuildPlan]) -> crate::Result<Vec<Action>> {
        let builds: Vec<(&BuildSession, &BuildPlan)> = self.sessions.iter().zip(plans).collect();
        let tools = tool_plans(&builds);
        let (combined, _) = combine(&with_tools(&tools, &builds))?;
        Ok(combined.plan.actions)
    }

    /// Runs the `[[generate]]` steps of the sessions alone, with the tests,
    /// under the lock the caller holds, so that clangd and clang-tidy find
    /// the files they write.
    pub fn generate(&self, context: &Context) -> crate::Result<()> {
        let plans: Vec<BuildPlan> = self.sessions.iter().map(|build| build.plan(true)).collect();
        let alone: Vec<BuildPlan> = plans.iter().map(generate::only_generation).collect();
        let builds: Vec<(&BuildSession, &BuildPlan)> = self.sessions.iter().zip(&alone).collect();
        let generating: Vec<(&BuildSession, &BuildPlan)> = self
            .sessions
            .iter()
            .zip(&plans)
            .zip(&alone)
            .filter(|(_, alone)| !alone.actions.is_empty())
            .map(|(build, _)| build)
            .collect();
        let tools = tool_plans(&generating);
        execute(context, &with_tools(&tools, &builds))
    }
}

/// The plans of the tools that the steps of `builds` run, for each build
/// in the order they are built; a tool of the tests only if a plan has tests.
fn tool_plans<'s>(builds: &[(&'s BuildSession, &BuildPlan)]) -> Vec<(&'s BuildSession, BuildPlan)> {
    let tools = builds.iter().flat_map(|(build, plan)| build.tool_builds(!plan.tests.is_empty()));
    tools.map(|tool| (tool, tool.plan(false))).collect()
}

fn with_tools<'a>(
    tools: &'a [(&'a BuildSession, BuildPlan)],
    builds: &[(&'a BuildSession, &'a BuildPlan)],
) -> Vec<(&'a BuildSession, &'a BuildPlan)> {
    tools.iter().map(|(tool, plan)| (*tool, plan)).chain(builds.iter().copied()).collect()
}

/// The actions of `parts` as one graph, each once, with what each part's
/// actions are made with.
fn combine(parts: &[(&BuildSession, &BuildPlan)]) -> crate::Result<(Combined, Vec<String>)> {
    let identities: Vec<String> =
        parts.iter().map(|(build, _)| build.toolchain.identity()).collect();
    let joined: Vec<Part<'_>> = parts
        .iter()
        .zip(&identities)
        .map(|((build, plan), identity)| Part {
            plan,
            build: identity,
            generate: &build.tools.fingerprint,
        })
        .collect();
    let combined = combine::combine(&joined)?;
    Ok((combined, identities))
}

/// Runs what of `parts`, the plans of builds, is not up to date, as one
/// graph under the one limit of jobs; the caller holds the lock. What
/// `[[generate]]` steps no longer write goes first.
fn execute(context: &Context, parts: &[(&BuildSession, &BuildPlan)]) -> crate::Result<()> {
    let Some((first, _)) = parts.first() else { return Ok(()) };
    let (combined, identities) = combine(parts)?;
    let mut generated_dirs: Vec<PathBuf> =
        parts.iter().flat_map(|(build, _)| build.generated_dirs()).collect();
    generated_dirs.sort();
    generated_dirs.dedup();
    generators::remove_stale(&combined.plan, &generated_dirs)?;
    let shell = &context.shell;
    let salts = combined.part.iter().filter_map(|&part| {
        let (build, _) = parts.get(part)?;
        Some(Salt { build: identities.get(part)?, tools: &build.tools })
    });
    let options = Options { jobs: first.jobs, salts: salts.collect() };
    let actions = &combined.plan.actions;
    let progress = Watching { shell, actions, cmake_builds: Mutex::new(Vec::new()) };
    let executed = execute::execute(&combined.plan, &options, &progress);
    if let Err(error) = &executed {
        for failure in error.failures() {
            let Some(action) = actions.get(failure.action) else { continue };
            shell.step_output(action, &failure.output);
            // A generator is the package's choice: what ran is not as plain as a compiler's call.
            if let Step::Generate { .. } = action.step {
                shell.note(format!(
                    "{} ran `{}` in {}",
                    action.title(),
                    shell::display(&failure.command),
                    failure.command.cwd.display()
                ));
            }
        }
    }
    // Also after a failure, which a library nothing links can be the cause of.
    let cmake_builds = progress.cmake_builds.into_inner().unwrap_or_else(PoisonError::into_inner);
    for index in cmake_builds {
        let Some(action) = actions.get(index) else { continue };
        let Step::CMakeBuild { prefix, libs, shared, pkg_config } = &action.step else { continue };
        let build = combined.part.get(index).and_then(|&part| parts.get(part));
        let Some((build, _)) = build else { continue };
        let family = build.toolchain.family();
        let os = build.toolchain.target.target().os;
        let package = &action.subject;
        // Modules name the libraries, which the other libraries of the install are not asked about.
        if *pkg_config {
            continue;
        }
        let installed = fsx::files_below(&prefix.join("lib"))?;
        if *shared && let Some(error) = cmake::static_instead(family, package, &installed, libs, os)
        {
            return Err(Box::new(error));
        }
        let named = fsx::without_aliases(&prefix.join("lib"), installed.clone());
        let unnamed = cmake::unnamed_libraries(family, &named, libs);
        if !unnamed.is_empty() {
            // A name that no installed file matches is a typo; the advice does not keep it.
            let present: Vec<String> = libs
                .iter()
                .filter(|lib| *shared || installed.contains(&family.static_library(lib)))
                .cloned()
                .collect();
            shell.warn(cmake::unnamed_warning(family, package, &unnamed, &present));
        }
    }
    executed?;
    Ok(())
}

/// The machines of a build as its compilers report them, asked only once
/// the graph has a conditional dependency.
struct Detected<'t, 'e> {
    target: RefCell<&'t mut Toolchains<'e>>,
    /// In a cross build; otherwise the target is the machine that builds.
    host: Option<RefCell<&'t mut Toolchains<'e>>>,
    level: Option<CxxStd>,
}

impl std::fmt::Debug for Detected<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Detected").field("level", &self.level).finish_non_exhaustive()
    }
}

impl Detected<'_, '_> {
    fn platform(&self, toolchains: &RefCell<&mut Toolchains<'_>>) -> Result<Platform, GraphError> {
        let mut toolchains = toolchains.borrow_mut();
        let (toolchain, _) = toolchains.for_level(self.level).map_err(GraphError::Machine)?;
        let target = toolchain.target.target();
        Ok(Platform { target, compiler: CompilerKind::from(toolchain.id.vendor) })
    }
}

impl Machines for Detected<'_, '_> {
    fn target(&self) -> Result<Platform, GraphError> {
        self.platform(&self.target)
    }

    fn host(&self) -> Result<Platform, GraphError> {
        self.platform(self.host.as_ref().unwrap_or(&self.target))
    }
}

/// What places the units of a graph besides the graph and the toolchain.
struct Placing<'a> {
    scope: &'a Scope,
    target: Option<&'a TargetName>,
    profile_kind: ProfileKind,
    profile: &'a Profile,
    /// The key of each member, by its directory, as it is built on its own.
    homes: &'a BTreeMap<PathBuf, Option<Key>>,
    /// For the build of a tool: where the build of the root of the command
    /// has each package, with its key, if that build is for the same machine
    /// and in no workspace.
    beside: Option<&'a BTreeMap<PackageName, (PathBuf, Key)>>,
}

/// The units of a graph, with their directories, apart from those of the
/// members of the workspace other than the root, which [`Placing::place_members`]
/// gives them once it is known what each unit is built as.
struct Laid {
    units: graph::Units,
    libraries: Libraries,
    out_dir: PathBuf,
    /// The profile's directory, which every member shares.
    shared_dir: PathBuf,
    identity: String,
}

impl Placing<'_> {
    fn lay_out(&self, graph: &Graph, toolchain: &Toolchain, tool: bool) -> crate::Result<Laid> {
        let identity = toolchain.identity();
        let configuration = self.profile.fingerprint();
        let (out_dir, shared_dir) = if tool {
            // Placed with the others below; until then, where its key leads.
            let shared = layout::out_dir(&self.scope.dir, None, self.profile_kind);
            (shared.join(plan::DEPENDENCIES_DIR), shared)
        } else {
            self.scope.out_dirs(graph.root(), self.target, self.profile_kind)
        };
        // The identity names the target and the compiler, so a dependency's
        // directory also stands for the target tables that applied to it.
        let target = toolchain.target.target();
        let compiler = CompilerKind::from(toolchain.id.vendor);
        let test_dir = out_dir.join(layout::TEST_VARIANT_DIR);
        let libraries = crate::libraries::of(graph, self.scope);
        let pic = libraries.position_independent().then_some("position-independent");
        let units = graph.units(&target, compiler, &test_dir, |node, fixed_inputs| {
            let package = &node.package.manifest.package;
            let id = package_id(&package.name, &package.version);
            let mut built_from = vec![identity.as_str(), &configuration, fixed_inputs];
            built_from.extend(pic);
            plan::dependency_out_dir(&shared_dir, &id, &built_from)
        })?;
        Ok(Laid { units, libraries, out_dir, shared_dir, identity })
    }

    /// In a workspace, gives the units of the other members, and those of
    /// the other packages whose source can change, their directories, which
    /// depend on what each is built as. In the build of a tool, every unit
    /// whose source can change, the tool's included, gets one so. Returns
    /// the key of each unit.
    fn place_members(&self, graph: &Graph, laid: &mut Laid, tool: bool) -> Vec<Key> {
        let test_dir = laid.out_dir.join(layout::TEST_VARIANT_DIR);
        let placeable: Vec<Option<Placeable<'_>>> = laid
            .units
            .nodes
            .iter()
            .zip(&laid.units.units)
            .map(|(&node, unit)| {
                let package = &graph.nodes.get(node)?.package;
                Some(Placeable {
                    is_root: node == 0,
                    fixed: unit.out_dir.as_ref().is_some_and(|dir| *dir != test_dir),
                    root: &package.root,
                    name: &package.manifest.package.name,
                    version: &package.manifest.package.version,
                })
            })
            .collect();
        let members: Vec<(&Path, &PackageName)> = self
            .scope
            .members
            .iter()
            .map(|member| (member.root.as_path(), &member.manifest.package.name))
            .collect();
        let placing = placement::Placing {
            workspace: self.scope.workspace.as_ref().map(|_| self.scope.dir.as_path()),
            members: &members,
            target: self.target,
            profile: self.profile_kind,
            homes: self.homes,
            beside: self.beside,
            tool,
            shared_dir: &laid.shared_dir,
        };
        let places = placement::places(&placeable, &placing);
        let units = &mut laid.units.units;
        let pic = plan::position_independent(units);
        let common = format!("{}\0{}\0pic={pic}", laid.identity, self.profile.fingerprint());
        let keys = placement::place(units, &laid.units.described, &common, &laid.out_dir, &places);
        if tool && let Some(dir) = units.first().and_then(|unit| unit.out_dir.clone()) {
            laid.out_dir = dir;
        }
        keys
    }
}

/// The key of each member that the graphs reach, as `homes`, its graphs on
/// its own, have it; `None` where it cannot be known, so that the member is
/// built for the others apart from its own build.
fn home_keys(
    homes: &[Graph],
    placing: &Placing<'_>,
    toolchains: &mut Toolchains<'_>,
) -> BTreeMap<PathBuf, Option<Key>> {
    let is_member = |root: &Path| placing.scope.members.iter().any(|m| m.root == root);
    let reached: Vec<(&Path, Vec<&Path>)> = homes
        .iter()
        .map(|graph| {
            let members = graph.nodes.iter().skip(1).map(|node| node.package.root.as_path());
            (graph.root().root.as_path(), members.filter(|root| is_member(root)).collect())
        })
        .collect();
    let mut keys: BTreeMap<PathBuf, Option<Key>> = BTreeMap::new();
    for at in placement::home_order(&reached) {
        let Some(graph) = homes.get(at) else { continue };
        let key = home_key(graph, &Placing { homes: &keys, ..*placing }, toolchains);
        keys.insert(graph.root().root.clone(), key);
    }
    keys
}

/// The packages whose programs the steps of `units` run.
fn tools_run_by(units: &[Unit]) -> BTreeSet<PackageName> {
    let steps = units.iter().flat_map(|unit| &unit.generate);
    steps.flat_map(|step| step.bin_refs()).map(|bin| bin.package.clone()).collect()
}

fn home_key(graph: &Graph, placing: &Placing<'_>, toolchains: &mut Toolchains<'_>) -> Option<Key> {
    let level = graph.root().manifest.package.cxx_std.map(|std| std.level);
    let (toolchain, _) = toolchains.for_level(level).ok()?;
    let mut laid = placing.lay_out(graph, &toolchain, false).ok()?;
    laid.libraries.mark(&mut laid.units.units);
    placing.place_members(graph, &mut laid, false).into_iter().next()
}

impl BuildSession {
    /// The build of `graph`, with the builds of the tools its steps run.
    fn new(
        context: &Context,
        mut graph: Graph,
        placing: &Placing<'_>,
        compilers: &mut Compilers<'_, '_>,
        (generated, conan): (&[PathBuf], Rc<ConanEnvironments>),
        options: &BuildOptions,
    ) -> crate::Result<Self> {
        let tool_graphs = std::mem::take(&mut graph.tools);
        let shared = (generated, Rc::clone(&conan));
        let (mut session, keys) =
            Self::lay_down(context, graph, placing, compilers.target, shared, options, false)?;
        // Outside a workspace a path dependency that a tool shares with the
        // build has its directory there, which the tool's build reuses where
        // it builds the package alike.
        let beside = (placing.scope.workspace.is_none() && options.target.is_none())
            .then(|| session.directories(&keys));
        let tool_placing = Placing { target: None, beside: beside.as_ref(), ..*placing };
        // A tool is built where a step that exists on this target runs it: a
        // step of a table whose condition does not hold needs none. The
        // tools come needed-first, so the dependents are seen first here.
        let mut needed = tools_run_by(&session.units);
        let mut laid = Vec::new();
        for tool in tool_graphs.into_iter().rev() {
            if !needed.contains(&tool.graph.root().manifest.package.name) {
                continue;
            }
            let shared = (generated, Rc::clone(&conan));
            let host = compilers.host();
            let (build, _) =
                Self::lay_down(context, tool.graph, &tool_placing, host, shared, options, true)?;
            needed.extend(tools_run_by(&build.units));
            laid.push((build, tool.for_build));
        }
        laid.reverse();
        let mut built = BTreeMap::new();
        let mut tool_builds = Vec::new();
        for (mut build, for_build) in laid {
            generate::assign_built(&mut build.units, &built)?;
            let package = &build.root().manifest.package;
            let programs = build.plan(false).programs;
            let programs = programs.into_iter().map(|program| (program.name, program.path));
            let made = generate::BuiltTool {
                version: package.version.to_string(),
                programs: programs.collect(),
            };
            built.insert(package.name.clone(), made);
            tool_builds.push(ToolSession { session: build, for_build });
        }
        generate::assign_built(&mut session.units, &built)?;
        session.tool_builds = tool_builds;
        Ok(session)
    }

    /// The build of `graph` alone, with the key of each of its units; with
    /// `tool`, as a tool for the machine that builds.
    fn lay_down(
        context: &Context,
        graph: Graph,
        placing: &Placing<'_>,
        toolchains: &mut Toolchains<'_>,
        (generated, conan): (&[PathBuf], Rc<ConanEnvironments>),
        options: &BuildOptions,
        tool: bool,
    ) -> crate::Result<(Self, Vec<Key>)> {
        let env = toolchains.env;
        let manifest = &graph.root().manifest;
        let level = manifest.package.cxx_std.map(|std| std.level);
        let (mut toolchain, missing_cxx) = toolchains.for_level(level)?;
        let (profile_kind, profile) = (placing.profile_kind, placing.profile.clone());
        let target = toolchain.target.target();
        profile.check_target(&target, profile_kind)?;
        let mut laid = placing.lay_out(&graph, &toolchain, tool)?;
        let test_root = laid.units.test_root;
        let triple = toolchain.target.as_str().to_owned();
        let kind = (&profile, profile_kind);
        let units = &mut laid.units.units;
        for name in laid.libraries.mark(units) {
            context.shell.warn(build_libraries::headers_only_warning(&name));
        }
        laid.libraries.check(units, test_root, kind, (&triple, target.os))?;
        let link_static = profile.link == LinkMode::Static;
        let mut finder = pkg_config::finder(&target, generated);
        pkg_config::resolve_units(&mut finder, units, link_static)?;
        let generates = units.iter().any(|unit| !unit.generate.is_empty());
        let tools = if generates { conan.get()?.tools.clone() } else { ToolEnvironment::default() };
        let path = tools.path(env.path.clone());
        // A build installs what [conan] names before it gets here.
        let without_install = false;
        let mut search = ToolSearch { finder: &mut finder, path: path.as_deref(), without_install };
        generators::locate_tools(&mut search, units)?;
        let keys = placing.place_members(&graph, &mut laid, tool);
        let out_dir = laid.out_dir;
        let units = laid.units.units;
        language::check(&units, 0)?;
        let compiles_cxx =
            units.iter().enumerate().any(|(index, unit)| language::compiles_cxx(unit, index == 0));
        if let Some(missing) = missing_cxx.filter(|_| compiles_cxx) {
            return Err(Box::new(missing));
        }
        add_cxx_dialects(context, &mut toolchain, &units, level)?;
        add_c_standards(context, &mut toolchain, &units)?;
        let cmake = fracht_ops::cmake::find(&graph, env)?;
        let cpus = || std::thread::available_parallelism().ok().map(usize::from);
        let jobs = options.jobs.or_else(cpus).unwrap_or(1).max(1);
        let target = if tool { None } else { options.target.clone() };
        let session = Self {
            graph,
            toolchain,
            units,
            test_root,
            cmake,
            profile_kind,
            profile,
            target,
            out_dir,
            conan,
            tools,
            jobs,
            tool_builds: Vec::new(),
        };
        Ok((session, keys))
    }

    /// Where the build has each package it builds, with the key it builds it as.
    fn directories(&self, keys: &[Key]) -> BTreeMap<PackageName, (PathBuf, Key)> {
        let mut directories = BTreeMap::new();
        for (unit, key) in self.units.iter().zip(keys) {
            let Some(name) = &unit.name else { continue };
            let dir = unit.out_dir.clone().unwrap_or_else(|| self.out_dir.clone());
            directories.entry(name.clone()).or_insert((dir, key.clone()));
        }
        directories
    }

    fn has_unread_exports(&self, with_tests: bool) -> bool {
        !plan::pending_exports(&self.units, &self.plan(with_tests)).is_empty()
            || self.tool_builds(with_tests).any(|tool| tool.has_unread_exports(false))
    }

    /// The packages whose `pkg-config` modules are not read, so that what
    /// they export is not known, in the order of the units.
    fn unread_exports(&self, with_tests: bool) -> Vec<String> {
        let pending = plan::pending_exports(&self.units, &self.plan(with_tests));
        let names = pending.into_iter().filter_map(|index| self.units[index].name.as_ref());
        let mut names: Vec<String> = names.map(ToString::to_string).collect();
        for tool in self.tool_builds(with_tests) {
            names.extend(tool.unread_exports(false));
        }
        names.sort();
        names.dedup();
        names
    }

    /// Installs the CMake packages whose `[exports]` have `pkg-config`, each
    /// after those of its dependencies that have it, and reads what their
    /// modules say. See [`Builds::resolve_exports`].
    fn resolve_exports(
        &mut self,
        context: &Context,
        with_tests: bool,
        install: bool,
    ) -> crate::Result<()> {
        // The tools are built first: a step of this build may run one.
        for tool in &mut self.tool_builds {
            if tool.for_build || with_tests {
                tool.session.resolve_exports(context, false, install)?;
            }
        }
        loop {
            let plan = self.plan(with_tests);
            let ready = plan::installable_now(&self.units, &plan);
            if ready.is_empty() {
                return Ok(());
            }
            if install {
                let names: Vec<String> = ready
                    .iter()
                    .filter_map(|&index| self.units[index].name.as_ref())
                    .map(ToString::to_string)
                    .collect();
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                let part = plan::only_installing(&plan, &names);
                let builds = [(&*self, &part)];
                let tools = tool_plans(&builds);
                execute(context, &with_tools(&tools, &builds))?;
            }
            let mut read_any = false;
            for index in ready {
                read_any |= self.read_exports(context, index, &plan)?;
            }
            if !read_any {
                return Ok(());
            }
        }
    }

    /// Reads the modules of the install of the unit at `index`. False if there is no install.
    fn read_exports(
        &mut self,
        context: &Context,
        index: usize,
        plan: &BuildPlan,
    ) -> crate::Result<bool> {
        let unit = &self.units[index];
        let (Some(name), Some(build)) = (&unit.name, &unit.cmake) else { return Ok(false) };
        let Some(prefix) = plan::cmake_prefix(plan, name.as_str()).filter(|dir| dir.is_dir())
        else {
            return Ok(false);
        };
        let (name, modules) = (name.to_string(), build.pkg_config.clone());
        let shared = unit.shared.is_some();
        let mut provided = BTreeSet::new();
        for other in
            plan::dependency_closure(&self.units, index).into_iter().map(|other| &self.units[other])
        {
            match &other.cmake {
                Some(cmake) => provided.extend(cmake.libs.iter().cloned()),
                None => provided.extend(other.name.iter().map(ToString::to_string)),
            }
        }
        let family = self.toolchain.family();
        let os = self.toolchain.target.target().os;
        let file_name = |lib: &str| match shared {
            true => family.linker_name(lib, os),
            false => family.static_library(lib),
        };
        let exports =
            pkg_config::installed_exports(&name, prefix, &modules, &file_name, &provided, shared)?;
        if shared {
            let installed = fsx::files_below(&prefix.join("lib"))?;
            if let Some(error) =
                cmake::static_instead(family, &name, &installed, &exports.asked_for, os)
            {
                return Err(Box::new(error));
            }
        }
        let warnings = self.unexported_requirements(index, plan, &exports)?;
        for warning in &warnings {
            context.shell.warn(format!("package `{name}`: {}", warning.text));
        }
        for note in &exports.notes {
            let text = format!("package `{name}`: {}", note.text);
            if !note.verbose {
                context.shell.note(text);
            } else {
                context.shell.detail(text);
            }
        }
        plan::take_installed_exports(&mut self.units[index], &exports);
        Ok(true)
    }

    /// Warns of the modules that `exports` read which require a module that a
    /// CMake dependency installs without exporting its libraries.
    fn unexported_requirements(
        &self,
        index: usize,
        plan: &BuildPlan,
        exports: &InstalledExports,
    ) -> crate::Result<Vec<Note>> {
        if exports.foreign.is_empty() {
            return Ok(Vec::new());
        }
        let family = self.toolchain.family();
        let os = self.toolchain.target.target().os;
        struct Installed {
            package: String,
            files: BTreeMap<String, ModuleFile>,
            held: Vec<String>,
            shared: bool,
            exported: Vec<String>,
        }
        let mut installs = Vec::new();
        for other in plan::dependency_closure(&self.units, index) {
            let unit = &self.units[other];
            let (Some(name), Some(build)) = (&unit.name, &unit.cmake) else { continue };
            if !build.pkg_config.is_empty() && !build.resolved {
                continue;
            }
            let Some(prefix) = plan::cmake_prefix(plan, name.as_str()).filter(|dir| dir.is_dir())
            else {
                continue;
            };
            installs.push(Installed {
                package: name.to_string(),
                files: pkg_config::installed_modules(prefix)?,
                held: fsx::files_below(&prefix.join("lib"))?,
                shared: unit.shared.is_some(),
                exported: build.libs.clone(),
            });
        }
        type Holds<'a> = Box<dyn Fn(&str) -> bool + 'a>;
        let holds: Vec<Holds<'_>> = installs
            .iter()
            .map(|install| {
                let held = &install.held;
                let shared = install.shared;
                Box::new(move |lib: &str| {
                    let file = match shared {
                        true => family.linker_name(lib, os),
                        false => family.static_library(lib),
                    };
                    held.contains(&file)
                }) as Holds<'_>
            })
            .collect();
        let dependencies: Vec<DependencyInstall<'_>> = installs
            .iter()
            .zip(&holds)
            .map(|(install, holds)| DependencyInstall {
                package: &install.package,
                files: &install.files,
                holds_library: holds.as_ref(),
                exported: &install.exported,
                shared: install.shared,
            })
            .collect();
        Ok(unexported_requirements(&exports.foreign, &dependencies))
    }

    /// The builds of the tools whose programs the steps run, in the order
    /// they are built; without `tests`, only those the build needs.
    pub fn tool_builds(&self, tests: bool) -> impl Iterator<Item = &BuildSession> {
        let needed = self.tool_builds.iter().filter(move |tool| tests || tool.for_build);
        needed.map(|tool| &tool.session)
    }

    pub fn root(&self) -> &Package {
        self.graph.root()
    }

    pub fn jobs(&self) -> usize {
        self.jobs
    }

    /// The target of `--target`, if the command was given one.
    pub fn target(&self) -> Option<&TargetName> {
        self.target.as_ref()
    }

    pub fn plan(&self, with_tests: bool) -> BuildPlan {
        plan::plan(&self.plan_input(with_tests))
    }

    /// The plan that links each program for a bundle, naming `libraries`
    /// of it, by the program's file name.
    pub fn bundle_plan(&self, libraries: &BTreeMap<String, Vec<PathBuf>>) -> BuildPlan {
        plan::bundle(&self.plan_input(false), libraries)
    }

    fn plan_input(&self, with_tests: bool) -> PlanInput<'_> {
        PlanInput {
            units: &self.units,
            root: 0,
            test_root: self.test_root,
            toolchain: &self.toolchain,
            cxx_std: self.root().manifest.package.cxx_std.map(|std| std.level),
            cmake: &self.cmake,
            profile: &self.profile,
            out_dir: &self.out_dir,
            with_tests,
        }
    }

    pub fn out_dir(&self) -> &Path {
        &self.out_dir
    }

    /// The variables that programs, or with `tests` test programs, of the
    /// package are started with besides fracht's own: `[run.env]` of the
    /// packages they are built from over the run environment that Conan
    /// generated for `[conan]`, which applies to fracht's environment as a
    /// shell would apply it. A variable of `[run.env]` already set in
    /// fracht's own environment keeps its value.
    pub fn run_environment(&self, tests: bool) -> crate::Result<Vec<(OsString, OsString)>> {
        let declared = self.declared_run_env(tests)?;
        let generated = &self.conan_environments()?.run;
        Ok(run_env::of_program(&declared, generated))
    }

    /// `[run.env]` of the packages the programs, or with `tests` the test
    /// programs, are built from, merged.
    pub fn declared_run_env(
        &self,
        tests: bool,
    ) -> Result<BTreeMap<VariableName, Merged<String>>, MergeError> {
        run_env::declared(&self.graph, tests, self.on(&self.toolchain.target.target()))
    }

    /// What Conan generated for `[conan]` of the root manifest.
    pub fn conan_environments(&self) -> crate::Result<&Environments> {
        Ok(self.conan.get()?)
    }

    /// `[bundle.env]` of the packages the programs are built from, merged.
    pub fn bundle_env(&self) -> Result<BTreeMap<VariableName, Merged<BundleValue>>, MergeError> {
        run_env::bundle(&self.graph, self.on(&self.toolchain.target.target()))
    }

    fn on<'a>(&self, target: &'a Target) -> run_env::On<'a> {
        run_env::On { target, compiler: CompilerKind::from(self.toolchain.id.vendor) }
    }

    /// `[bundle.copy]` of the packages the programs are built from, as it
    /// reads for the target of the build, each package with its entries.
    pub fn bundle_copies(&self) -> Vec<(&Package, Vec<fracht_core::bundle::CopyEntry>)> {
        let target = self.toolchain.target.target();
        let on = self.on(&target);
        let set = &self.graph.build;
        let members = set.members.iter().zip(&self.graph.nodes);
        let reached = members.filter_map(|(member, node)| Some((member.as_ref()?, &node.package)));
        reached
            .map(|(member, package)| {
                (package, package.manifest.bundle_on(&on.facts(&member.features)).copy)
            })
            .collect()
    }

    /// Where each package's steps write, whether it has any or not.
    fn generated_dirs(&self) -> Vec<PathBuf> {
        let units = self.units.iter().filter_map(|unit| Some((unit.name.as_ref()?, unit)));
        let dirs = units.map(|(name, unit)| {
            let out_dir = unit.out_dir.as_deref().unwrap_or(&self.out_dir);
            out_dir.join(generate::GENERATED_DIR).join(name.as_str())
        });
        let mut dirs: Vec<PathBuf> = dirs.collect();
        dirs.sort();
        dirs.dedup();
        dirs
    }

    /// Says that the build of the profile is done, after `started`.
    pub fn finished(&self, context: &Context, started: Instant) {
        let seconds = started.elapsed().as_secs_f64();
        let profile = self.profile_kind.dir_name();
        let target = self.target.as_ref().map(|target| format!(" for {target}"));
        let target = target.unwrap_or_default();
        context.shell.status("Finished", format!("{profile} profile{target} in {seconds:.2}s"));
    }

    /// Builds `plan` with the tools its steps run; the caller holds the lock.
    pub fn build(&self, context: &Context, plan: &BuildPlan) -> crate::Result<()> {
        let builds = [(self, plan)];
        let tools = tool_plans(&builds);
        execute(context, &with_tools(&tools, &builds))
    }

    /// Runs what of `plan` is not up to date, without the tools; the caller
    /// holds the lock.
    pub fn execute(&self, context: &Context, plan: &BuildPlan) -> crate::Result<()> {
        execute(context, &[(self, plan)])
    }
}

/// Passes the progress on to the shell and notes which CMake builds ran.
struct Watching<'a> {
    shell: &'a Shell,
    /// The actions of the plan that runs.
    actions: &'a [Action],
    /// Their places.
    cmake_builds: Mutex<Vec<usize>>,
}

impl Progress for Watching<'_> {
    fn started(&self, action: &Action) {
        if let Step::CMakeBuild { .. } = &action.step
            && let Some(index) = self.actions.iter().position(|known| std::ptr::eq(known, action))
        {
            let mut builds = self.cmake_builds.lock().unwrap_or_else(PoisonError::into_inner);
            builds.push(index);
        }
        self.shell.started(action);
    }

    fn diagnostics(&self, action: &Action, output: &str) {
        self.shell.diagnostics(action, output);
    }

    fn repeated(&self, action: &Action, output: &str) {
        self.shell.repeated(action, output);
    }
}

pub fn check_build_dir(dir: &Path) -> crate::Result<()> {
    if dir.exists() && !dir.is_dir() {
        return Err(Box::new(CliError::BuildDirNotADir(dir.to_owned())));
    }
    Ok(())
}

/// Has Conan install what `[conan]` of the root manifest names, unless it
/// already did from what is there now, and returns the directory of the
/// files it generated, none without `[conan]`. The install is the one of
/// `target`, or the native one.
pub fn install_conan(
    context: &Context,
    scope: &Scope,
    target: Option<&TargetName>,
    table: Option<&ConanTable>,
    env: &Env,
    offline: bool,
) -> crate::Result<Vec<PathBuf>> {
    let Some(table) = table else { return Ok(Vec::new()) };
    let root = &scope.dir;
    let (owner, tools) = match (&scope.workspace, scope.members.first()) {
        (None, Some(package)) => (
            conan::Owner::Package(package.manifest.package.name.to_string()),
            &package.manifest.tools,
        ),
        _ => {
            let top = scope.members.iter().find(|member| member.root == scope.dir);
            let tools = top.map(|top| &top.manifest.tools);
            (conan::Owner::Workspace(scope.dir.clone()), tools.unwrap_or(&NO_TOOLS))
        }
    };
    let program = conan::locate(&owner, env)?;
    if !conan::is_current(root, target, table, &program)? {
        if offline {
            let dir = layout::conan_dir(root, target);
            return Err(Box::new(match conan::recorded(&dir) {
                Some(_) => ConanError::OfflineOutOfDate { dir },
                None => ConanError::OfflineNothingInstalled { dir },
            }));
        }
        let conan = conan::require(&owner, env, tools)?;
        let install = conan::Install::new(&conan, root, target, table)?;
        let build_dir = root.join(layout::BUILD_DIR);
        fsx::create_dir_all(&build_dir)?;
        let _lock = execute::lock_build_dir(&build_dir, || waiting(context))?;
        let command = install.command();
        context.shell.status("Installing", format!("{table} (Conan {})", install.version()));
        context.shell.command(&command);
        install.run(&shell::display(&command))?;
    }
    Ok(conan::generators_dir(&layout::conan_dir(root, target)).into_iter().collect())
}

/// `[conan]` of the root manifest as it reads for the target of the command:
/// the profiles of the `[target.'cfg(…)'.conan]` tables that hold replace
/// those of `[conan]`. The compiler is asked only if such a table exists.
pub fn conan_table(
    scope: &Scope,
    graphs: &[Graph],
    toolchains: &mut Toolchains<'_>,
) -> crate::Result<Option<ConanTable>> {
    let tables = &scope.root_tables;
    if !tables.conan_depends_on_target() {
        return Ok(tables.conan.clone());
    }
    let top = graphs.iter().find(|graph| graph.root().root == scope.dir);
    let level = top
        .or(graphs.first())
        .and_then(|graph| graph.root().manifest.package.cxx_std)
        .map(|std| std.level);
    let (toolchain, _) = toolchains.for_level(level)?;
    let target = toolchain.target.target();
    let features = match top {
        Some(graph) => graph.build.members.first().cloned().flatten().unwrap_or_default().features,
        None => {
            let own = scope.members.iter().find(|member| member.root == scope.dir);
            own.map(|own| own.manifest.features.defaults()).unwrap_or_default()
        }
    };
    let facts = CfgFacts {
        target: &target,
        compiler: CompilerKind::from(toolchain.id.vendor),
        features: &features,
    };
    Ok(tables.conan_on(&facts))
}

static NO_TOOLS: BTreeMap<String, fracht_core::version::VersionReq> = BTreeMap::new();

/// Only the root manifest's `[conan]` installs anything. A path dependency
/// is the user's own, so the user can act on the note; a member of the
/// workspace was warned about already.
fn note_unused_conan(context: &Context, graphs: &[Graph], scope: &Scope) {
    let is_member =
        |package: &Package| scope.members.iter().any(|member| member.root == package.root);
    let mut noted = BTreeSet::new();
    for graph in graphs {
        let with_conan = graph.nodes.iter().skip(1).filter(|node| node.origin == Origin::Path);
        let with_conan = with_conan.filter(|node| !is_member(&node.package));
        for node in with_conan.filter(|node| node.package.manifest.conan.is_some()) {
            let name = &node.package.manifest.package.name;
            if !noted.insert(name.clone()) {
                continue;
            }
            let (decides, root) = match &scope.workspace {
                Some(workspace) => (
                    "at the top of the workspace".to_owned(),
                    workspace.manifest_path().display().to_string(),
                ),
                None => (
                    "of the package that a command runs in".to_owned(),
                    format!("`{}`", graph.root().manifest.package.name),
                ),
            };
            context.shell.note(format!(
                "[conan] of package `{name}` is not used: only the [conan] {decides} installs \
                 anything\n  have the [conan] of {root} install what `{name}` needs under \
                 [system-dependencies]"
            ));
        }
    }
}

/// Only for the packages of the user, whose links the user can change.
fn note_links_leading_out(context: &Context, graphs: &[Graph]) {
    let nodes = graphs.iter().flat_map(|graph| &graph.nodes);
    let own = nodes.filter(|node| matches!(node.origin, Origin::Root | Origin::Path));
    for package in own.map(|node| &node.package) {
        let name = &package.manifest.package.name;
        for link in &package.leading_out {
            context.shell.note(format!(
                "`{link}` of package `{name}` is a symbolic link that leads out of the package \
                 and is not followed; the files behind it are not compiled\n  \
                 move them into the package, or make them a package of their own that \
                 `{name}` uses with `{{ path = \"…\" }}`"
            ));
        }
    }
}

pub fn waiting(context: &Context) {
    context.shell.status("Blocking", "waiting for another build of this directory");
}
