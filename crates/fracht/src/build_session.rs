//! The steps most commands share: load the package and its dependencies,
//! find the compiler, plan, write the compilation database, build.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use fracht_core::c_std::CStd;
use fracht_core::combine::{self, Combined, Part};
use fracht_core::compiler::CompilerFamily;
use fracht_core::cxx_std::{CxxStandard, CxxStd};
use fracht_core::diagnostic::Place;
use fracht_core::environment::ToolEnvironment;
use fracht_core::feature::Selection;
use fracht_core::manifest::{LinkMode, ManifestError, Profile, ProfileKind};
use fracht_core::message;
use fracht_core::name::{PackageName, package_id};
use fracht_core::placement::{self, Key};
use fracht_core::plan::{self, Action, BuildPlan, PlanInput, Step, Unit};
use fracht_core::run_env::{self, BundleValue, Declared, Merged, VariableName};
use fracht_core::target::{CompilerKind, TargetName};
use fracht_core::toolchain::Toolchain;
use fracht_core::tools::CMAKE;
use fracht_core::workspace::RootTables;
use fracht_core::{brand, cmake, compdb, generate, language, layout};
use fracht_ops::conan::{self, ConanError, Environments};
use fracht_ops::detect::{self, DetectError, Env};
use fracht_ops::execute::{self, BuildLock, Options, Progress, Salt};
use fracht_ops::generate::{self as generators, ToolSearch};
use fracht_ops::graph::{self, Graph, GraphError, Loaded, Locking, Need, Origin};
use fracht_ops::home::Home;
use fracht_ops::package::{Package, PackageError, VENDOR_DIR};
use fracht_ops::session::Session;
use fracht_ops::vendor::{self, Stale};
use fracht_ops::workspace::{self as workspaces, Found, Workspace, WorkspaceError};
use fracht_ops::{fsx, pkg_config, tools};

use crate::Context;
use crate::libraries::Libraries;
use crate::shell::{self, Shell};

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

/// Which members of a workspace a command acts on.
#[derive(clap::Args, Default)]
pub struct PackageSelection {
    /// Act on this member of the workspace; may be given more than once
    #[arg(short = 'p', long = "package", value_name = "NAME")]
    pub packages: Vec<PackageName>,
    /// Act on every member of the workspace
    #[arg(long)]
    pub workspace: bool,
}

#[derive(clap::Args)]
pub struct FeatureOptions {
    /// Features of the package to switch on, separated by commas or spaces
    #[arg(long, value_name = "FEATURES")]
    features: Vec<String>,
    /// Switch on every feature of the package
    #[arg(long)]
    all_features: bool,
    /// Leave the package's `default` feature off
    #[arg(long)]
    no_default_features: bool,
}

impl FeatureOptions {
    pub fn selection(&self) -> Selection {
        let values = self.features.iter().map(String::as_str);
        Selection::new(values, self.all_features, self.no_default_features)
    }
}

#[derive(clap::Args)]
pub struct NetworkOptions {
    /// Use only what is already on this machine; never touch the network
    #[arg(long)]
    offline: bool,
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
    pub fn new(scope: &Scope) -> Self {
        let dir = scope.root_tables.conan.as_ref().map(|_| scope.dir.clone());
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

/// The packages a command acts on, and where what they share is.
pub struct Scope {
    /// Where `Fracht.lock`, `build/`, `vendor/` and `.fracht/` are: the
    /// workspace's top, or the package's own directory.
    pub dir: PathBuf,
    pub workspace: Option<Workspace>,
    /// The package, or every member of the workspace.
    pub members: Vec<Package>,
    /// The members the command acts on, by their place in `members`.
    pub selected: Vec<usize>,
    /// The tables only the root manifest has a say in: the top's in a
    /// workspace, else the package's own.
    pub root_tables: RootTables,
}

impl Scope {
    /// The package or workspace the command was started in, and the
    /// members `selection` chooses. Warns about tables of members that only
    /// the top manifest has a say in.
    pub fn find(context: &Context, selection: &PackageSelection) -> crate::Result<Self> {
        let scope = Self::load(context, selection)?;
        let _ = context.top.set(scope.dir.clone());
        Ok(scope)
    }

    fn load(context: &Context, selection: &PackageSelection) -> crate::Result<Self> {
        match workspaces::find(&context.cwd)? {
            Found::Package(dir) => {
                let package = Package::load(&dir)?;
                package.check_layout()?;
                let own = &package.manifest.package.name;
                if let Some(name) = selection.packages.iter().find(|name| *name != own) {
                    return Err(format!(
                        "`-p {name}` names no package here: {} holds the package `{own}`, which is \
                         in no workspace\n  leave `-p` out, or run the command in the package `{name}`",
                        dir.display()
                    )
                    .into());
                }
                let root_tables = RootTables::from(&package.manifest);
                Ok(Self {
                    dir,
                    workspace: None,
                    members: vec![package],
                    selected: vec![0],
                    root_tables,
                })
            }
            Found::Workspace { workspace, started_in } => {
                let members: Vec<Package> = workspace
                    .members
                    .iter()
                    .map(|dir| Package::load(dir))
                    .collect::<Result<_, _>>()?;
                for (at, member) in members.iter().enumerate() {
                    let name = &member.manifest.package.name;
                    if let Some(first) =
                        members[..at].iter().find(|other| other.manifest.package.name == *name)
                    {
                        return Err(Box::new(WorkspaceError::SameName {
                            name: name.to_string(),
                            first: first.root.clone(),
                            second: member.root.clone(),
                        }));
                    }
                }
                let names: Vec<PackageName> =
                    members.iter().map(|member| member.manifest.package.name.clone()).collect();
                let started = started_in
                    .and_then(|dir| members.iter().position(|member| member.root == dir))
                    .map(|at| &names[at]);
                let chosen = fracht_core::workspace::select(
                    &names,
                    started,
                    &selection.packages,
                    selection.workspace,
                )?;
                let selected: Vec<usize> = chosen
                    .iter()
                    .filter_map(|name| names.iter().position(|known| known == *name))
                    .collect();
                for &at in &selected {
                    members[at].check_layout()?;
                }
                warn_about_root_only_tables(context, &workspace, &members);
                Ok(Self {
                    dir: workspace.root.clone(),
                    root_tables: workspace.root_tables.clone(),
                    workspace: Some(*workspace),
                    members,
                    selected,
                })
            }
        }
    }

    pub fn selected(&self) -> impl Iterator<Item = &Package> {
        self.selected.iter().filter_map(|&at| self.members.get(at))
    }

    /// The one package a command that acts on one acts on.
    pub fn one(&self, command: &str) -> crate::Result<&Package> {
        match (self.selected().collect::<Vec<_>>().as_slice(), &self.workspace) {
            ([one], _) => Ok(one),
            (several, Some(workspace)) => Err(format!(
                "`{} {command}` acts on one package, but {} members of the workspace in {} are selected\n  \
                 choose one with `-p <name>`, or run the command in its directory; the members are {}",
                brand::TOOL_NAME,
                several.len(),
                workspace.root.display(),
                fracht_core::feature::listed(
                    self.members.iter().map(|member| member.manifest.package.name.as_str())
                )
            )
            .into()),
            _ => Err(format!("`{} {command}` found no package to act on", brand::TOOL_NAME).into()),
        }
    }

    /// The output directory of a build of `package`: in a workspace, one per
    /// member below the profile's directory, which the members share for
    /// their dependencies.
    pub fn out_dirs(
        &self,
        package: &Package,
        target: Option<&TargetName>,
        profile: ProfileKind,
    ) -> (PathBuf, PathBuf) {
        let shared = layout::out_dir(&self.dir, target, profile);
        match &self.workspace {
            None => (shared.clone(), shared),
            Some(_) => {
                let name = &package.manifest.package.name;
                (layout::member_out_dir(&self.dir, target, profile, name), shared)
            }
        }
    }
}

/// `[profile]` and `[conan]` of a member are ignored: the top's apply.
fn warn_about_root_only_tables(context: &Context, workspace: &Workspace, members: &[Package]) {
    for member in members.iter().filter(|member| member.root != workspace.root) {
        for table in fracht_core::workspace::root_only_tables_in(&member.manifest) {
            context.shell.warn(format!(
                "[{table}] of member `{}` is ignored: in a workspace only the {} at its top sets [{table}]\n  \
                 move it to {}, where it applies to every member",
                member.manifest.package.name,
                brand::MANIFEST_FILE,
                workspace.manifest_path().display()
            ));
        }
    }
}

/// Loads the package the command was started in, or the one member of a
/// workspace that `member` or the directory names, without its
/// dependencies, together with the directory of the shared settings.
pub fn root_package(
    context: &Context,
    member: Option<&PackageName>,
    command: &str,
) -> crate::Result<(PathBuf, Package)> {
    let packages = member.into_iter().cloned().collect();
    let scope = Scope::find(context, &PackageSelection { packages, workspace: false })?;
    let package = scope.one(command)?.clone();
    Ok((scope.dir, package))
}

/// `project` is the root of the package whose settings apply, if the command runs in one.
pub fn open_session(
    context: &Context,
    project: Option<&Path>,
    network: &NetworkOptions,
) -> crate::Result<Session> {
    let session = Session::open(Home::from_env()?, project, network.offline)?;
    for ignored in session.ignored_settings() {
        context.shell.warn(ignored);
    }
    Ok(session)
}

/// Reading goes on without them; `publish` and `yank` fail with the same message instead.
pub fn warn_about_withheld_credentials(context: &Context, session: &Session) {
    for withheld in session.withheld_credentials() {
        context.shell.warn(withheld);
    }
}

/// The graph of each selected member, in the order of the selection.
/// `features` chooses the features of the selected packages and has only
/// what their builds and tests reach downloaded; without, every package in
/// the lockfile is.
pub fn load_graphs(
    context: &Context,
    scope: &Scope,
    network: &NetworkOptions,
    locking: &Locking,
    features: Option<&FeatureOptions>,
) -> crate::Result<(Vec<Graph>, Session)> {
    let (loaded, session) =
        load_checking_vendor(context, scope, network, locking, features, false)?;
    Ok((loaded.graphs, session))
}

/// Like [`load_graphs`], with `with_homes` also the graphs of the members
/// that the selected ones reach, as they are built on their own.
fn load_checking_vendor(
    context: &Context,
    scope: &Scope,
    network: &NetworkOptions,
    locking: &Locking,
    features: Option<&FeatureOptions>,
    with_homes: bool,
) -> crate::Result<(Loaded, Session)> {
    let (graphs, session) = load(context, scope, network, locking, features, with_homes)?;
    let stale = vendor::stale(&scope.dir, session.vendor_checks())?;
    if !stale.is_empty() {
        context.shell.warn(format!(
            "{VENDOR_DIR}/ is out of date, so these packages were taken from their sources:\n{}  \
             run `{} vendor` to bring {VENDOR_DIR}/ up to date, and commit it together with {}",
            listed(&stale),
            brand::TOOL_NAME,
            brand::LOCK_FILE
        ));
    }
    Ok((graphs, session))
}

/// The graphs as Fracht.lock and the sources already on this machine have
/// them, without touching the network or changing Fracht.lock.
pub fn load_graphs_offline(
    context: &Context,
    scope: &Scope,
    features: &FeatureOptions,
) -> crate::Result<Vec<Graph>> {
    let network = NetworkOptions { offline: true };
    let (graphs, _) = load_graphs_ignoring_vendor_state(
        context,
        scope,
        &network,
        &Locking::Frozen,
        Some(features),
    )?;
    Ok(graphs)
}

/// Like [`load_graphs`], but says nothing about a `vendor/` that is out of
/// date, for the command that brings it up to date.
pub fn load_graphs_ignoring_vendor_state(
    context: &Context,
    scope: &Scope,
    network: &NetworkOptions,
    locking: &Locking,
    features: Option<&FeatureOptions>,
) -> crate::Result<(Vec<Graph>, Session)> {
    let (loaded, session) = load(context, scope, network, locking, features, false)?;
    Ok((loaded.graphs, session))
}

fn load(
    context: &Context,
    scope: &Scope,
    network: &NetworkOptions,
    locking: &Locking,
    features: Option<&FeatureOptions>,
    with_homes: bool,
) -> crate::Result<(Loaded, Session)> {
    if let Some(options) = features
        && !options.features.is_empty()
        && scope.selected.len() > 1
    {
        return Err(format!(
            "`--features` names features of one package, but {} members of the workspace are selected\n  \
             choose the member with `-p <name>`",
            scope.selected.len()
        )
        .into());
    }
    // Before anything is downloaded, so that a mistyped name is not hidden
    // behind a missing download.
    let mut chosen = Vec::new();
    for package in scope.selected() {
        let manifest = &package.manifest;
        chosen.push(match features {
            Some(options) => {
                manifest.features.select(&manifest.package.name, &options.selection())?
            }
            None => manifest.features.defaults(),
        });
    }
    let everything = features.is_none();
    let needs: Vec<(usize, Need)> = scope
        .selected
        .iter()
        .zip(&chosen)
        .map(|(&at, on)| (at, Need { features: on, everything }))
        .collect();
    let project = scope.dir.clone();
    let session = open_session(context, Some(&project), network)?;
    warn_about_withheld_credentials(context, &session);
    let loaded = match &scope.workspace {
        None => {
            let root = scope.members.first().cloned().ok_or("no package to load")?;
            let need = needs.first().map(|(_, need)| *need).ok_or("no package to load")?;
            graph::load(root, &session, locking, need)
                .map(|graph| Loaded { graphs: vec![graph], homes: Vec::new() })
        }
        Some(_) => {
            let members = scope.members.clone();
            graph::load_workspace(&scope.dir, members, &session, locking, &needs, with_homes)
        }
    };
    let graphs = loaded.map_err(|error| -> crate::Error {
        match vendor::stale(&project, session.vendor_checks()) {
            Ok(stale) if !stale.is_empty() => Box::new(VendorHint { error, stale }),
            _ => Box::new(error),
        }
    })?;
    Ok((graphs, session))
}

fn listed(stale: &[Stale]) -> String {
    stale.iter().map(|package| format!("  {package}\n")).collect()
}

/// A failed load in a project whose `vendor/` might have prevented it.
#[derive(Debug)]
struct VendorHint {
    error: GraphError,
    stale: Vec<Stale>,
}

impl std::fmt::Display for VendorHint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}\n  {VENDOR_DIR}/ cannot stand in for these packages, which {} records:\n{}  \
             run `{} vendor` where the network is available, and commit {VENDOR_DIR}/ together with {}",
            self.error,
            brand::LOCK_FILE,
            listed(&self.stale),
            brand::TOOL_NAME,
            brand::LOCK_FILE
        )
    }
}

impl std::error::Error for VendorHint {}

/// Where in a manifest the error is, if it is a TOML syntax error, the only
/// kind whose position is known.
pub fn place_of(error: &(dyn std::error::Error + 'static)) -> Option<Place> {
    let graph = error
        .downcast_ref::<VendorHint>()
        .map(|hint| &hint.error)
        .or_else(|| error.downcast_ref::<GraphError>());
    let package = match graph {
        Some(GraphError::Package(package)) => package,
        Some(_) => return None,
        None => error.downcast_ref::<PackageError>()?,
    };
    let PackageError::Manifest { path, source: ManifestError::Syntax(syntax) } = package else {
        return None;
    };
    let offset = syntax.span()?.start;
    let (line, column) =
        message::position(&fsx::read_small_text(path, fsx::Small::MANIFEST).ok()?, offset);
    Some(Place { file: path.to_string_lossy().into_owned(), line, column: Some(column) })
}

/// The builds of the members a command acts on: of the package, or of
/// the selected members of a workspace, which share `build/`.
pub struct Builds {
    pub scope: Scope,
    pub sessions: Vec<BuildSession>,
}

impl Builds {
    pub fn open(context: &Context, options: &BuildOptions) -> crate::Result<Self> {
        let scope = Scope::find(context, &options.selection)?;
        let locking = if options.locked { Locking::Frozen } else { Locking::Keep };
        let features = Some(&options.features);
        let (loaded, session) =
            load_checking_vendor(context, &scope, &options.network, &locking, features, true)?;
        let Loaded { graphs, homes } = loaded;
        check_build_dir(&scope.dir.join(layout::BUILD_DIR))?;
        let env = Env::from_process().with_target(options.target.clone());
        note_unused_conan(context, &graphs, &scope);
        note_links_leading_out(context, &graphs);
        crate::libraries::warn(context, &graphs, &scope);
        let generated = install_conan(context, &scope, &env, session.http.offline())?;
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
        let mut toolchains = Toolchains::new(&env);
        let homes = home_keys(&homes, &placing, &mut toolchains);
        let placing = Placing { homes: &homes, ..placing };
        let conan = Rc::new(ConanEnvironments::new(&scope));
        // Tools run on the machine that builds: its compiler, which CXX, CC
        // and AR do not name in a cross build, since there they name the target's.
        let host_env = match &options.target {
            Some(_) => Env { cxx: None, cc: None, ar: None, target: None, path: env.path.clone() },
            None => env.clone(),
        };
        let mut host_toolchains = Toolchains::new(&host_env);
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
        Ok(Self { scope, sessions })
    }

    /// The one build of a command that acts on one package.
    pub fn one(&self, command: &str) -> crate::Result<&BuildSession> {
        self.scope.one(command)?;
        self.sessions.first().ok_or_else(|| "no package to build".into())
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
        let started = Instant::now();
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
        let Step::CMakeBuild { prefix, libs, shared } = &action.step else { continue };
        let build = combined.part.get(index).and_then(|&part| parts.get(part));
        let Some((build, _)) = build else { continue };
        let family = build.toolchain.family();
        let os = build.toolchain.target.target().os;
        let package = &action.subject;
        let installed = fsx::files_below(&prefix.join("lib"))?;
        if *shared && let Some(error) = static_instead(family, package, &installed, libs, os) {
            return Err(error.into());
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
            shell.warn(unnamed_libraries(family, package, &unnamed, &present));
        }
    }
    executed?;
    Ok(())
}

/// The toolchain for each C++ standard a graph's root names, found once
/// for all the graphs of a command.
struct Toolchains<'a> {
    env: &'a Env,
    /// With the message to give if the graph turns out to compile C++
    /// without a C++ compiler.
    found: BTreeMap<Option<CxxStd>, (Toolchain, Option<String>)>,
}

impl<'a> Toolchains<'a> {
    fn new(env: &'a Env) -> Self {
        Self { env, found: BTreeMap::new() }
    }

    fn for_level(&mut self, level: Option<CxxStd>) -> crate::Result<(Toolchain, Option<String>)> {
        if let Some(found) = self.found.get(&level) {
            return Ok(found.clone());
        }
        let env = self.env;
        // Which languages are compiled is known only once the target is, so a
        // missing C++ compiler is an error only if the graph turns out to need one.
        let found = match detect::detect(env, level) {
            Err(error @ (DetectError::NoCompiler | DetectError::NoCrossCompiler { .. })) => {
                let message = error.to_string();
                (detect::detect_c_only(env, error)?, Some(message))
            }
            detected => (detected?, None),
        };
        self.found.insert(level, found.clone());
        Ok(found)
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

/// The compilers of a command: for the target, and for the machine that
/// builds where that is another.
struct Compilers<'t, 'e> {
    target: &'t mut Toolchains<'e>,
    host: Option<&'t mut Toolchains<'e>>,
}

impl<'e> Compilers<'_, 'e> {
    fn host(&mut self) -> &mut Toolchains<'e> {
        match &mut self.host {
            Some(host) => host,
            None => self.target,
        }
    }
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
        let libraries = Libraries::new(graph, self.scope);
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
        let places: Vec<Option<placement::Place>> = laid
            .units
            .nodes
            .iter()
            .zip(&laid.units.units)
            .map(|(&node, unit)| {
                let package = &graph.nodes.get(node)?.package;
                let fixed = unit.out_dir.as_ref().is_some_and(|dir| *dir != test_dir);
                if fixed || (!tool && (node == 0 || self.scope.workspace.is_none())) {
                    return None;
                }
                let name = &package.manifest.package.name;
                let deps_dir = laid.shared_dir.join(plan::DEPENDENCIES_DIR);
                let id = package_id(name, &package.manifest.package.version);
                let member = self.scope.members.iter().find(|m| m.root == package.root);
                if let (Some(member), Some(_)) = (member, &self.scope.workspace) {
                    let name = &member.manifest.package.name;
                    let target = if tool { None } else { self.target };
                    let dir =
                        layout::member_out_dir(&self.scope.dir, target, self.profile_kind, name);
                    let key = self.homes.get(&member.root).cloned().flatten();
                    return Some(placement::Place::Member(placement::Home { dir, key }));
                }
                // The tool itself keeps a directory of its own for its programs.
                let beside = self.beside.filter(|_| node != 0).and_then(|beside| beside.get(name));
                Some(match beside {
                    Some((dir, key)) => {
                        let home = placement::Home { dir: dir.clone(), key: Some(key.clone()) };
                        placement::Place::Beside { home, deps_dir, id }
                    }
                    None => placement::Place::Shared { deps_dir, id },
                })
            })
            .collect();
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
    let mut keys: BTreeMap<PathBuf, Option<Key>> = BTreeMap::new();
    let is_member = |root: &Path| placing.scope.members.iter().any(|m| m.root == root);
    let mut pending: Vec<&Graph> = homes.iter().collect();
    // A member's key takes those of the members it reaches; they form no cycle.
    while !pending.is_empty() {
        let ready =
            |graph: &&Graph| {
                graph.nodes.iter().skip(1).all(|node| {
                    !is_member(&node.package.root) || keys.contains_key(&node.package.root)
                })
            };
        let (now, later): (Vec<&Graph>, Vec<&Graph>) = pending.into_iter().partition(ready);
        if now.is_empty() {
            break;
        }
        for graph in now {
            let key = home_key(graph, &Placing { homes: &keys, ..*placing }, toolchains);
            keys.insert(graph.root().root.clone(), key);
        }
        pending = later;
    }
    keys
}

fn home_key(graph: &Graph, placing: &Placing<'_>, toolchains: &mut Toolchains<'_>) -> Option<Key> {
    let level = graph.root().manifest.package.cxx_std.map(|std| std.level);
    let (toolchain, _) = toolchains.for_level(level).ok()?;
    let mut laid = placing.lay_out(graph, &toolchain, false).ok()?;
    laid.libraries.mark(graph, &mut laid.units.units);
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
        let mut built = BTreeMap::new();
        let mut tool_builds = Vec::new();
        for tool in tool_graphs {
            let shared = (generated, Rc::clone(&conan));
            let host = compilers.host();
            let (mut build, _) =
                Self::lay_down(context, tool.graph, &tool_placing, host, shared, options, true)?;
            generate::assign_built(&mut build.units, &built)?;
            let package = &build.root().manifest.package;
            let programs = build.plan(false).programs;
            let programs = programs.into_iter().map(|program| (program.name, program.path));
            let made = generate::BuiltTool {
                version: package.version.to_string(),
                programs: programs.collect(),
            };
            built.insert(package.name.clone(), made);
            tool_builds.push(ToolSession { session: build, for_build: tool.for_build });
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
        laid.libraries.apply(context, &graph, units, test_root, kind, (&triple, target.os))?;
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
        if let Some(message) = missing_cxx.filter(|_| compiles_cxx) {
            return Err(message.into());
        }
        add_cxx_dialects(context, &mut toolchain, &units, level)?;
        add_c_standards(context, &mut toolchain, &units)?;
        let cmake = find_cmake(&graph, env)?;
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
        let is_set = |name: &str| std::env::var_os(name).is_some();
        Ok(run_env::program_environment(&declared, generated, is_set))
    }

    /// `[run.env]` of the packages the programs, or with `tests` the test
    /// programs, are built from, merged.
    pub fn declared_run_env(
        &self,
        tests: bool,
    ) -> crate::Result<BTreeMap<VariableName, Merged<String>>> {
        declared_run_env(&self.graph, tests)
    }

    /// What Conan generated for `[conan]` of the root manifest.
    pub fn conan_environments(&self) -> crate::Result<&Environments> {
        Ok(self.conan.get()?)
    }

    /// `[bundle.env]` of the packages the programs are built from, merged.
    pub fn bundle_env(&self) -> crate::Result<BTreeMap<VariableName, Merged<BundleValue>>> {
        let declared = declared(&self.graph, false, |package| package.manifest.bundle.env.clone());
        Ok(run_env::merge(&declared, "[bundle.env]", |value| value.as_str().to_owned())?)
    }

    /// The packages the programs, or with `tests` the test programs, are
    /// built from, in the order of the graph's nodes.
    pub fn packages(&self, tests: bool) -> impl Iterator<Item = &Package> {
        let set = if tests { &self.graph.test } else { &self.graph.build };
        let members = set.members.iter().zip(&self.graph.nodes);
        members.filter(|(member, _)| member.is_some()).map(|(_, node)| &node.package)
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

/// Asks for the GNU dialect of the graph's C++ standard if a package that
/// compiles C++ wants it, and warns about a dialect in use that the
/// compiler knows only as a draft.
fn add_cxx_dialects(
    context: &Context,
    toolchain: &mut Toolchain,
    units: &[Unit],
    level: Option<CxxStd>,
) -> crate::Result<()> {
    let Some(level) = level else { return Ok(()) };
    let compiling =
        units.iter().enumerate().filter(|(index, unit)| language::compiles_cxx(unit, *index == 0));
    let is_gnu = |unit: &Unit| unit.cxx_std.is_some_and(|std| std.gnu);
    let gnu = compiling.clone().any(|(_, unit)| is_gnu(unit));
    let strict = !gnu || compiling.clone().any(|(_, unit)| !is_gnu(unit));
    if gnu {
        detect::add_cxx_gnu(toolchain, level)?;
    }
    let dialects = [
        (strict, &toolchain.cxx_std, CxxStandard::strict(level)),
        (gnu, &toolchain.cxx_std_gnu, CxxStandard { level, gnu: true }),
    ];
    for (used, std, standard) in dialects {
        if let Some(std) = std.as_ref().filter(|std| used && !std.complete) {
            context.shell.warn(format!(
                "{} knows {standard} only as a draft ({}); parts of the standard may be missing\n  \
                 a dependency written for the finished standard may not compile; \
                 an older release of it can be chosen with a range such as \"~1.8\"",
                toolchain.id, std.flag
            ));
        }
    }
    Ok(())
}

/// Asks the C compiler for the standards that the packages compiling C
/// name, and warns about those it knows only as a draft.
fn add_c_standards(
    context: &Context,
    toolchain: &mut Toolchain,
    units: &[Unit],
) -> crate::Result<()> {
    let needed: Vec<(CStd, &str)> = units
        .iter()
        .enumerate()
        .filter(|(index, unit)| language::compiles_c(unit, *index == 0))
        .filter_map(|(_, unit)| Some((unit.c_std?, unit.name.as_ref()?.as_str())))
        .collect();
    detect::add_c_standards(toolchain, needed.iter().copied())?;
    let mut warned = BTreeSet::new();
    for (standard, package) in needed {
        let Some(std) = toolchain.c_stds.get(&standard).filter(|std| !std.complete) else {
            continue;
        };
        if !warned.insert(standard) {
            continue;
        }
        let compiler = detect::identify_c(&toolchain.cc)
            .map_or_else(|_| toolchain.cc.to_string(), |id| id.to_string());
        context.shell.warn(format!(
            "{compiler} knows {standard} only as a draft ({}); parts of the standard may be missing\n  \
             package `{package}` asks for it with `c-std`; an older standard avoids the draft",
            std.flag
        ));
    }
    Ok(())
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

fn unnamed_libraries(
    family: &dyn CompilerFamily,
    package: &str,
    unnamed: &[String],
    libs: &[String],
) -> String {
    let files: Vec<String> = unnamed.iter().map(|name| family.static_library(name)).collect();
    let all: Vec<String> = libs.iter().chain(unnamed).map(|name| format!("{name:?}")).collect();
    let order = if unnamed.len() > 1 {
        "\n  the new names are sorted, which is not link order: a library goes before the \
         libraries it needs"
    } else {
        ""
    };
    format!(
        "package `{package}` installed {}, which `libs` under [exports] does not name, \
         so nothing links it\n  \
         add it to its {}: libs = [{}], in link order{order}",
        files.join(", "),
        brand::MANIFEST_FILE,
        all.join(", ")
    )
}

/// The error for a CMake project built as shared libraries that installed
/// an archive instead of one of them, as a project does that ignores
/// `BUILD_SHARED_LIBS`. `installed` are the files below the prefix's `lib/`.
fn static_instead(
    family: &dyn CompilerFamily,
    package: &str,
    installed: &[String],
    libs: &[String],
    os: Option<fracht_core::target::Os>,
) -> Option<String> {
    let lib = libs.iter().find(|lib| {
        let shared = family.linker_name(lib, os);
        !installed.contains(&shared) && installed.contains(&family.static_library(lib))
    })?;
    Some(format!(
        "package `{package}` is built as a shared library, but its CMake project installed {} \
         and no {}: it builds a static library even with BUILD_SHARED_LIBS on\n  \
         add `{package}` to `static` under [libraries], or have its CMakeLists.txt build \
         `{lib}` with add_library({lib} SHARED …) or without a type",
        family.static_library(lib),
        family.linker_name(lib, os)
    ))
}

pub fn check_build_dir(dir: &Path) -> crate::Result<()> {
    if dir.exists() && !dir.is_dir() {
        return Err(format!(
            "{} is not a directory, but fracht keeps its build output in a directory of that name\n  \
             move or rename it",
            dir.display()
        )
        .into());
    }
    Ok(())
}

/// CMake is only looked for, and only has to be new enough, if a package needs it.
fn find_cmake(graph: &Graph, env: &Env) -> crate::Result<PathBuf> {
    let mut built_by_cmake =
        graph.nodes.iter().map(|node| &node.package).filter(|package| package.is_built_by_cmake());
    let Some(first) = built_by_cmake.clone().next() else {
        return Ok(PathBuf::from(cmake::PROGRAM));
    };
    let needing = |package: &Package| {
        let package = &package.manifest.package;
        format!("package `{}` is built with CMake", package.name)
    };
    let required = &graph.root().manifest.tools;
    let program = tools::require(&CMAKE, env, required)
        .map_err(|error| format!("{}, but {error}", needing(first)))?;
    let version = tools::version(&program)?;
    let lists = |package: &Package| package.cmake_source_dir().join(cmake::LISTS_FILE);
    if let Some(package) = built_by_cmake.clone().find(|package| !lists(package).is_file()) {
        let advice = match package.manifest.build.cmake.source_dir.as_ref() {
            Some(dir) => format!("`source-dir` under [build.cmake] is `{}`", dir.as_str()),
            None => {
                "name a subdirectory that has one with `source-dir` under [build.cmake]".to_owned()
            }
        };
        return Err(format!(
            "{}, but it has no {}\n  looked in {}; {advice}",
            needing(package),
            cmake::LISTS_FILE,
            package.cmake_source_dir().display()
        )
        .into());
    }
    let too_old = |package: &&Package| {
        let minimum = package.manifest.build.cmake.minimum.as_ref();
        minimum.is_some_and(|minimum| !version.as_ref().is_some_and(|v| minimum.is_met_by(v)))
    };
    if let Some(package) = built_by_cmake.find(too_old) {
        return Err(format!(
            "{} and needs version {} or newer, but {} is {}\n  \
             put a newer cmake first in PATH",
            needing(package),
            package
                .manifest
                .build
                .cmake
                .minimum
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default(),
            program.display(),
            version.map_or_else(|| "of an unknown version".to_owned(), |v| v.to_string()),
        )
        .into());
    }
    Ok(program)
}

/// Has Conan install what `[conan]` of the root manifest names, unless it
/// already did from what is there now, and returns the directory of the
/// files it generated, none without `[conan]`.
pub fn install_conan(
    context: &Context,
    scope: &Scope,
    env: &Env,
    offline: bool,
) -> crate::Result<Vec<PathBuf>> {
    let Some(table) = &scope.root_tables.conan else { return Ok(Vec::new()) };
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
    if !conan::is_current(root, table, &program)? {
        if offline {
            let dir = conan::output_dir(root);
            return Err(Box::new(match conan::recorded(root) {
                Some(_) => ConanError::OfflineOutOfDate { dir },
                None => ConanError::OfflineNothingInstalled { dir },
            }));
        }
        let conan = conan::require(&owner, env, tools)?;
        let install = conan::Install::new(&conan, root, table)?;
        let build_dir = root.join(layout::BUILD_DIR);
        fsx::create_dir_all(&build_dir)?;
        let _lock = execute::lock_build_dir(&build_dir, || waiting(context))?;
        let command = install.command();
        context.shell.status("Installing", format!("{table} (Conan {})", install.version()));
        context.shell.command(&command);
        install.run(&shell::display(&command))?;
    }
    Ok(conan::generators_dir(root).into_iter().collect())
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

pub fn missing_target(package: &Package, what: &str, file: &str) -> String {
    format!(
        "package `{}` has no {what}\n  add {file} to get one; {} needs no change",
        package.manifest.package.name,
        brand::MANIFEST_FILE
    )
}

/// `[run.env]` of the packages of `graph` that the programs, or with `tests`
/// the test programs, are built from, merged.
pub fn declared_run_env(
    graph: &Graph,
    tests: bool,
) -> crate::Result<BTreeMap<VariableName, Merged<String>>> {
    let declared = declared(graph, tests, |package| {
        let dir = package.root.to_string_lossy();
        let env = &package.manifest.run.env;
        env.iter().map(|(name, value)| (name.clone(), value.expand(&dir))).collect()
    });
    Ok(run_env::merge(&declared, "[run.env]", Clone::clone)?)
}

fn declared<T>(
    graph: &Graph,
    tests: bool,
    values: impl Fn(&Package) -> BTreeMap<VariableName, T>,
) -> Vec<Declared<'_, T>> {
    let set = if tests { &graph.test } else { &graph.build };
    let nodes = set.members.iter().zip(&graph.nodes);
    nodes
        .map(|(member, node)| {
            let package = &node.package;
            let Some(member) = member else {
                let name = package.manifest.package.name.as_str();
                return Declared {
                    package: name,
                    values: BTreeMap::new(),
                    dependencies: Vec::new(),
                };
            };
            let dev = if tests { member.dev_dependencies.as_slice() } else { &[] };
            Declared {
                package: package.manifest.package.name.as_str(),
                values: values(package),
                dependencies: member.dependencies.iter().chain(dev).copied().collect(),
            }
        })
        .collect()
}
