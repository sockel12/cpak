//! Loads a package together with everything it depends on: resolves
//! versions, keeps the lockfile and makes the sources available on disk.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use fracht_core::activate::{self, Activation, ActivationError};
use fracht_core::brand;
use fracht_core::checksum::Sha256;
use fracht_core::commit::CommitId;
use fracht_core::cycle;
use fracht_core::feature::{FeatureName, FeatureSet, Features};
use fracht_core::index::{IndexDependency, IndexEntry};
use fracht_core::language;
use fracht_core::lockfile::{
    self, GitSource, LockedPackage, LockedSource, Lockfile, LockfileError,
};
use fracht_core::manifest::{
    Dependency, DependencyEntry, DependencyKind, DependencySource, GitReference, Replacements,
};
use fracht_core::name::{PackageName, RegistryName, package_id};
use fracht_core::plan::Unit;
use fracht_core::resolve::{self, Candidate, PackageSource, Request, Requirement, ResolveError};
use fracht_core::settings::DEFAULT_REGISTRY;
use fracht_core::target::{CfgFacts, CompilerKind, Platform, Target};
use fracht_core::tool_packages::{self, Machines as Platforms, ToolBuild, ToolError};
use fracht_core::version::{self, Version};

use crate::builtin::{self, Builtin, BuiltinError};
use crate::fsx::{self, IoError};
use crate::git::{self, GitError};
use crate::package::{Package, PackageError, UPSTREAM_DIR, VENDOR_DIR};
use crate::registry::{IndexCopy, RegistryClient, RegistryError};
use crate::session::{Session, UrlSourceError};
use crate::vendor::Status;

/// The root package at index 0, followed by its dependencies by name.
#[derive(Debug)]
pub struct Graph {
    pub nodes: Vec<Node>,
    /// What `fracht build` builds: the closure of the root's dependencies.
    pub build: Set,
    /// What `fracht test` builds: the closure of the root's dependencies and
    /// dev-dependencies.
    pub test: Set,
    /// The builds of the build-dependencies whose programs the steps of
    /// these packages run, each after those it needs. Their packages are
    /// among the nodes too, outside both sets.
    pub tools: Vec<ToolGraph>,
}

/// The build of a build-dependency: a graph with the tool as its root, the
/// same in both sets, and without tools of its own.
#[derive(Debug)]
pub struct ToolGraph {
    pub graph: Graph,
    /// Whether a package of the build set needs it, rather than only the tests.
    pub for_build: bool,
}

#[derive(Debug)]
pub struct Node {
    pub package: Package,
    pub origin: Origin,
    /// Indices into the graph's nodes, as the test set has them, or for a
    /// package that only a tool needs, as the tool's build has them.
    pub dependencies: Vec<usize>,
    pub dev_dependencies: Vec<usize>,
    /// Indices into the graph's nodes.
    pub build_dependencies: Vec<usize>,
}

/// The packages one build reaches, with the root's features as selected.
#[derive(Clone, Debug, Default)]
pub struct Set {
    /// By node; `None` for a node the build does not reach.
    pub members: Vec<Option<Member>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Member {
    pub features: FeatureSet,
    /// Indices into the graph's nodes.
    pub dependencies: Vec<usize>,
    pub dev_dependencies: Vec<usize>,
}

/// What a command needs of the dependencies.
#[derive(Clone, Copy, Debug)]
pub struct Need<'a> {
    /// The features the root starts with. In a workspace the members that
    /// share a package build it with the features all of them ask for, so
    /// these reach the other members' packages too.
    pub features: &'a FeatureSet,
    /// Every package in the lockfile, rather than those the build and test sets reach.
    pub everything: bool,
    /// Where the build runs; `None` takes every conditional dependency in,
    /// as for a command that works for every system at once.
    pub machines: Option<&'a dyn Machines>,
}

/// The units of a build and its tests: the build's first, with the root at
/// index 0, then those that the tests need in another form.
#[derive(Debug)]
pub struct Units {
    pub units: Vec<Unit>,
    /// The root as the tests use it: 0, unless it differs.
    pub test_root: usize,
    /// By unit: the node it is built from.
    pub nodes: Vec<usize>,
    /// By unit: its package, where it comes from and the features that are
    /// on, which together with its dependencies say what it is built from.
    pub described: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    Root,
    Path,
    /// Shipped inside the executable.
    Builtin,
    Registry(RegistryName),
    Url(String),
    Git(GitSource),
    /// Taken from the project's vendor directory; holds what the lockfile says it came from.
    Vendored(Option<LockedSource>),
}

impl Origin {
    /// As recorded in the lockfile.
    pub fn source(&self) -> Option<LockedSource> {
        match self {
            Self::Root | Self::Path => None,
            Self::Builtin => Some(LockedSource::Builtin),
            Self::Registry(registry) => Some(LockedSource::Registry(registry.clone())),
            Self::Url(url) => Some(LockedSource::Url(url.clone())),
            Self::Git(git) => Some(LockedSource::Git(git.clone())),
            Self::Vendored(source) => source.clone(),
        }
    }

    /// True if the source can never change.
    pub fn is_immutable(&self) -> bool {
        matches!(self, Self::Builtin | Self::Registry(_) | Self::Url(_) | Self::Git(_))
    }
}

/// What to do about `Fracht.lock`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Locking {
    /// Keep locked versions that still fit and record new choices.
    Keep,
    /// Fail if the lockfile would have to change.
    Frozen,
    /// Forget the locked versions of these packages, or of all if empty.
    Update(Vec<PackageName>),
}

impl Locking {
    fn refreshes(&self, name: &PackageName) -> bool {
        matches!(self, Self::Update(names) if names.is_empty() || names.contains(name))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum GraphError {
    #[error(transparent)]
    Package(#[from] PackageError),
    #[error("{}: {source}", path.display())]
    Lockfile { path: PathBuf, source: LockfileError },
    #[error("the dependency `{name}` of `{dependent}` points to {}, which holds the package `{found}`", path.display())]
    WrongPackage { dependent: PackageName, name: PackageName, path: PathBuf, found: PackageName },
    #[error("`{name}` is taken from two places: {} and {}", first.display(), second.display())]
    TwoPlaces { name: PackageName, first: PathBuf, second: PathBuf },
    #[error("{}", two_registries(name, first, second))]
    TwoRegistries { name: PackageName, first: Want, second: Want },
    #[error(
        "`{name}` is to come from registry `{registry}`, which is not configured\n  \
         the index line of {by} names it; registry names there are those of the publisher's config.toml\n  \
         add [registries.{registry}] with the index the publisher means to config.toml",
        registry = want.registry,
        by = want.by
    )]
    IndexNamesUnknownRegistry { name: PackageName, want: Want },
    #[error(
        "the dependencies form a cycle: {}\n  \
         a package cannot depend on itself, not even through others; remove one of these dependencies",
        .0.join(" → ")
    )]
    Cycle(Vec<String>),
    #[error("`{0}` depends on itself\n  remove `{0}` from the dependencies in its {file}", file = brand::MANIFEST_FILE)]
    DependsOnItself(PackageName),
    #[error(transparent)]
    Activation(#[from] ActivationError),
    #[error(transparent)]
    Tools(#[from] ToolError),
    #[error(transparent)]
    Resolve(#[from] ResolveError<Box<GraphError>>),
    #[error(
        "{0}\n  `--offline` forbids asking the registry, so only the versions of the index copies kept \
         from earlier lookups were considered\n  run without `--offline` to see the versions published since"
    )]
    OfflineNoSolution(ResolveError<Box<GraphError>>),
    #[error(
        "{} is out of date and `--locked` forbids changing it\n  run without `--locked` to update it",
        brand::LOCK_FILE
    )]
    LockOutOfDate,
    #[error(
        "the git dependency `{name}` asks for {wanted}, but {} records {recorded}, and `--locked` forbids changing it\n  \
         run without `--locked` to check out {wanted} and record it",
        brand::LOCK_FILE
    )]
    GitReferenceChanged { name: PackageName, wanted: String, recorded: String },
    #[error("there is no package `{0}` among the dependencies")]
    NotADependency(PackageName),
    #[error(
        "{name} {version} from registry `{registry}` has the checksum {found}, but {lock} records {recorded}\n  \
         either {lock} was edited or merged by hand: `{tool} update {name}` takes the registry's archive\n  \
         or the registry now serves different contents under the same version: ask its operators why, \
         and keep {lock} until you trust the new contents",
        lock = brand::LOCK_FILE,
        tool = brand::TOOL_NAME
    )]
    ChecksumChanged {
        name: PackageName,
        version: Version,
        registry: RegistryName,
        recorded: Sha256,
        found: Sha256,
    },
    #[error(transparent)]
    Registry(#[from] RegistryError),
    #[error("the dependency `{name}`: {source}")]
    Url { name: PackageName, source: UrlSourceError },
    #[error("the dependency `{name}`: {source}")]
    Git { name: PackageName, source: GitError },
    #[error("the source of `{name}`: {source}")]
    Upstream { name: PackageName, source: UrlSourceError },
    #[error(
        "`{name}` under [{table}] is a member of the workspace\n  \
         a member is always the package in its own directory; remove the entry"
    )]
    ReplacesMember { table: &'static str, name: PackageName },
    #[error(
        "the patch for `{name}` asks for version {req}, but {} holds {name} {found}\n  \
         change `version` of the patch, or remove it to take whatever version is there",
        dir.display()
    )]
    PatchVersion { name: PackageName, req: version::VersionReq, found: Version, dir: PathBuf },
    #[error(transparent)]
    Builtin(#[from] BuiltinError),
    #[error(transparent)]
    Io(#[from] IoError),
    /// The machine a build is for could not be found out.
    #[error(transparent)]
    Machine(Box<dyn std::error::Error>),
}

/// The machines that decide which conditional dependencies a build takes
/// in: the one it is for and the one that builds, which runs the tools.
/// They are asked only once a package of the graph has such a dependency.
pub trait Machines: std::fmt::Debug {
    fn target(&self) -> Result<Platform, GraphError>;
    fn host(&self) -> Result<Platform, GraphError>;
}

/// Machines known without asking a compiler.
#[derive(Clone, Copy, Debug)]
pub struct Known {
    pub target: Platform,
    pub host: Platform,
}

impl Machines for Known {
    fn target(&self) -> Result<Platform, GraphError> {
        Ok(self.target)
    }

    fn host(&self) -> Result<Platform, GraphError> {
        Ok(self.host)
    }
}

/// One request for a package from a registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Want {
    pub registry: RegistryName,
    /// The package that asks, with its version unless it is the root.
    pub by: String,
    pub root: bool,
    /// The registry is spelled out rather than implied.
    pub named: bool,
    /// The request is part of a registry's index line, not of a manifest.
    pub in_index: bool,
}

impl Want {
    fn of(dependency: &Dependency, dependent: &Package, root: bool) -> Option<Self> {
        let DependencySource::Registry { registry, .. } = &dependency.source else { return None };
        let package = &dependent.manifest.package;
        Some(Self {
            registry: registry.clone().unwrap_or_else(RegistryName::default_registry),
            by: if root {
                package.name.to_string()
            } else {
                format!("{} {}", package.name, package.version)
            },
            root,
            named: registry.is_some(),
            in_index: false,
        })
    }
}

/// The one request that decides, or two that disagree. A registry the
/// root's manifest names overrules every request that only implies one.
fn chosen_registry(mut wants: Vec<Want>) -> Result<Option<Want>, (Want, Want)> {
    if wants.iter().any(|want| want.root && want.named) {
        wants.retain(|want| want.named);
    }
    wants.sort_by_key(|want| (!want.root, !want.named, want.registry.clone(), want.by.clone()));
    let Some(first) = wants.first() else { return Ok(None) };
    match wants.iter().find(|want| want.registry != first.registry) {
        Some(second) => Err((first.clone(), second.clone())),
        None => Ok(Some(first.clone())),
    }
}

fn two_registries(name: &PackageName, first: &Want, second: &Want) -> String {
    let advice = if first.named && second.named {
        "both name their registry, so neither gives way; depend on versions of them that agree, or on only one of them".to_owned()
    } else {
        format!(
            "to choose, give `{name}` a registry in {}: {name} = {{ version = \"...\", registry = \"{}\" }}",
            brand::MANIFEST_FILE,
            first.registry
        )
    };
    format!(
        "`{name}` is wanted from two registries: from `{}` by {}, and from `{}` by {}\n  \
         a build takes each name from one registry only, and fracht does not guess which one is meant\n  {advice}",
        first.registry, first.by, second.registry, second.by
    )
}

/// The directory a `path` dependency of the package in `root` names.
pub fn path_dependency_dir(root: &Path, path: &str) -> PathBuf {
    let path = root.join(path);
    path.canonicalize().unwrap_or(path)
}

/// The package in a dependency's directory, read as a build reads it, if
/// it is the one the dependent names. A recipe there is not given its code.
pub fn package_in(
    dependent: &PackageName,
    name: &PackageName,
    dir: PathBuf,
) -> Result<Package, GraphError> {
    let package = Package::load(&dir)?;
    if package.manifest.package.name != *name {
        return Err(GraphError::WrongPackage {
            dependent: dependent.clone(),
            name: name.clone(),
            path: dir,
            found: package.manifest.package.name,
        });
    }
    Ok(package)
}

/// The packages one resolution starts from.
enum Roots {
    Package(Box<Package>),
    /// The members of a workspace whose top is in `dir`.
    Workspace {
        dir: PathBuf,
        members: Vec<Package>,
    },
}

/// The graph of one package, with `[patch]` and `[override]` of its manifest.
pub fn load(
    root: Package,
    session: &Session,
    locking: &Locking,
    need: Need<'_>,
) -> Result<Loaded, GraphError> {
    let replacements = Replacements::of(&root.manifest);
    let roots = Roots::Package(Box::new(root));
    load_all(roots, session, locking, &[(0, need)], false, &replacements)
}

/// The graphs of a workspace's members.
#[derive(Debug, Default)]
pub struct Loaded {
    /// One for each need, in their order.
    pub graphs: Vec<Graph>,
    /// With `with_homes`: the graph of each member that one of `graphs`
    /// reaches, directly or through another member, as that member is
    /// built on its own: with the features the workspace asks for without
    /// the command line's.
    pub homes: Vec<Graph>,
    /// A warning for each entry of `[patch]` and `[override]` that names a
    /// package the graph does not have.
    pub unused: Vec<String>,
}

/// The graphs of the members of a workspace that `needs` names by their
/// place in `members`, each with that member as its root, from one
/// resolution of all members into the one lockfile in `dir`, with
/// `[patch]` and `[override]` of the top manifest.
pub fn load_workspace(
    dir: &Path,
    members: Vec<Package>,
    session: &Session,
    locking: &Locking,
    needs: &[(usize, Need<'_>)],
    with_homes: bool,
    replacements: &Replacements,
) -> Result<Loaded, GraphError> {
    let roots = Roots::Workspace { dir: dir.to_owned(), members };
    load_all(roots, session, locking, needs, with_homes, replacements)
}

fn load_all(
    roots: Roots,
    session: &Session,
    locking: &Locking,
    needs: &[(usize, Need<'_>)],
    with_homes: bool,
    replacements: &Replacements,
) -> Result<Loaded, GraphError> {
    let (dir, members, is_workspace) = match roots {
        Roots::Package(root) => (root.root.clone(), vec![*root], false),
        Roots::Workspace { dir, members } => (dir, members, true),
    };
    let lock_path = dir.join(brand::LOCK_FILE);
    let recorded = read_lockfile(&lock_path)?;
    let recorded_packages: BTreeMap<PackageName, LockedPackage> = recorded
        .iter()
        .flat_map(|lockfile| &lockfile.packages)
        .map(|package| (package.name.clone(), package.clone()))
        .collect();
    if let Locking::Update(names) = locking
        && let Some(unknown) = names.iter().find(|name| !recorded_packages.contains_key(name))
    {
        return Err(GraphError::NotADependency(unknown.clone()));
    }

    let mut loader = Loader {
        session,
        locking,
        vendor_dir: dir.join(VENDOR_DIR),
        recorded: recorded_packages,
        placed: BTreeMap::new(),
        deferred: BTreeMap::new(),
        asked: RefCell::new(BTreeSet::new()),
        pinned: BTreeMap::new(),
        registry_of: RefCell::new(BTreeMap::new()),
        listed_from: RefCell::new(BTreeMap::new()),
        moved: BTreeMap::new(),
        clients: RefCell::new(BTreeMap::new()),
        listings: RefCell::new(BTreeMap::new()),
        copies: RefCell::new(BTreeMap::new()),
        trust_kept: true,
        members: BTreeSet::new(),
        patched: BTreeSet::new(),
    };
    let members: Vec<Package> =
        members.into_iter().map(|member| loader.sourced(member, None)).collect::<Result<_, _>>()?;
    if is_workspace {
        for member in &members {
            let name = &member.manifest.package.name;
            if let Some(known) = loader.placed.get(name) {
                return Err(GraphError::TwoPlaces {
                    name: name.clone(),
                    first: known.package.root.clone(),
                    second: member.root.clone(),
                });
            }
            let placed = Placed { package: member.clone(), origin: Origin::Path, checksum: None };
            loader.placed.insert(name.clone(), placed);
            loader.members.insert(name.clone());
        }
    }
    let patched = loader.place_patches(&dir, &members, replacements)?;
    for member in &members {
        loader.collect_placed(member, true)?;
    }

    let locked: BTreeMap<PackageName, Version> = loader
        .recorded
        .values()
        .filter(|package| !locking.refreshes(&package.name))
        .map(|package| (package.name.clone(), package.version.clone()))
        .collect();
    let workspace_root = PackageName::workspace_root();
    let no_version = Version::new(0, 0, 0);
    let no_features = Features::default();
    let request = match (is_workspace, members.first()) {
        (false, Some(root)) => {
            let manifest = &root.manifest;
            let direct =
                DependencyKind::ALL.into_iter().flat_map(|kind| manifest.requirements(kind));
            let direct = direct.collect();
            (
                &manifest.package.name,
                &manifest.package.version,
                manifest.package.cxx_std.map(|std| std.level),
                direct,
                &manifest.features,
            )
        }
        _ => {
            // Every member with every feature, so that the lockfile does
            // not depend on which members a command builds.
            let mut direct: Vec<Requirement> = members
                .iter()
                .map(|member| {
                    let manifest = &member.manifest;
                    Requirement {
                        features: manifest.features.names().cloned().collect(),
                        ..Requirement::new(
                            manifest.package.name.clone(),
                            version::exactly(&manifest.package.version),
                        )
                    }
                })
                .collect();
            for member in &members {
                direct.extend(member.manifest.requirements(DependencyKind::Dev));
            }
            // Versions are chosen for the oldest standard of the members,
            // which are compiled with their own.
            let oldest = members
                .iter()
                .filter_map(|member| member.manifest.package.cxx_std.map(|std| std.level))
                .min();
            (&workspace_root, &no_version, oldest, direct, &no_features)
        }
    };
    let (root_name, root_version, cxx_std, direct, features) = request;
    let request = Request {
        root: root_name,
        root_version,
        cxx_std,
        dependencies: &direct,
        features,
        locked: &locked,
        overrides: &replacements.overrides,
        patched: &patched,
    };
    let resolution = loop {
        let resolution = resolve::resolve(&request, &loader);
        // Whatever came of it, it saw no versions of a dependency it asked for.
        let asked = loader.asked.take();
        if !asked.is_empty() {
            for name in &asked {
                loader.place_deferred(name)?;
            }
            continue;
        }
        let held = |name: &PackageName| loader.held(name);
        // A kept copy suffices only while the lockfile answers the manifests;
        // else it may lack the versions they now ask for. No other failure
        // comes from a copy, so no other one asks the registry.
        let unanswered = match &resolution {
            Ok(resolution) => !resolve::keeps_locked(resolution, &locked, held),
            Err(error) => matches!(error, ResolveError::NoSolution { .. }),
        };
        if loader.trust_kept && loader.listed(IndexCopy::Kept) && unanswered {
            loader.trust_kept = false;
            continue;
        }
        let resolution = match resolution {
            Err(error @ ResolveError::NoSolution { .. }) if loader.listed(IndexCopy::Offline) => {
                return Err(GraphError::OfflineNoSolution(error));
            }
            resolution => resolution?,
        };
        let moved = loader.settle(&members, &resolution)?;
        if moved.is_empty() {
            break resolution;
        }
        // A version that was not chosen named the registry the listing came from.
        for (name, want) in moved {
            loader.registry_of.get_mut().insert(name.clone(), want.clone());
            loader.moved.insert(name, want);
        }
    };

    let root_candidates: BTreeMap<PackageName, Candidate> = members
        .iter()
        .map(|member| (member.manifest.package.name.clone(), candidate_of(member)))
        .collect();
    // A member is its own candidate, as the root of a package's build is.
    let lookup =
        |name: &PackageName| resolution.candidates.get(name).or_else(|| root_candidates.get(name));
    // A cycle is refused on every system, as the lockfile is the same on all.
    let activate_member = |member: &Package, features: &FeatureSet, dev: bool| {
        let manifest = &member.manifest;
        let candidate = candidate_of(member);
        let dev_dependencies = manifest.requirements(DependencyKind::Dev);
        let lookup = |name: &PackageName| resolution.candidates.get(name);
        let dev = dev.then_some(dev_dependencies.as_slice());
        activate::activate(&manifest.package.name, &candidate, features, dev, None, lookup)
    };
    let names: Vec<&PackageName> = members.iter().map(|m| &m.manifest.package.name).collect();
    let candidates: Vec<&Candidate> =
        names.iter().filter_map(|name| root_candidates.get(*name)).collect();
    let dev_dependencies: Vec<Vec<Requirement>> =
        members.iter().map(|m| m.manifest.requirements(DependencyKind::Dev)).collect();
    let conditional = candidates
        .iter()
        .copied()
        .chain(resolution.candidates.values())
        .flat_map(|candidate| candidate.dependencies.iter().chain(&candidate.build_dependencies))
        .chain(dev_dependencies.iter().flatten())
        .any(|requirement| requirement.condition.is_some());
    let machines = needs.iter().find_map(|(_, need)| need.machines).filter(|_| conditional);
    let target = machines.map(|machines| machines.target()).transpose()?;
    // Only tools are built for the machine that builds.
    let tools = candidates
        .iter()
        .copied()
        .chain(resolution.candidates.values())
        .any(|candidate| !candidate.build_dependencies.is_empty());
    let host = machines.filter(|_| tools).map(|machines| machines.host()).transpose()?;
    let platforms = Platforms { target: target.as_ref(), host: host.as_ref() };
    // Without the command line's features: as each member is built on its own.
    let plain: Vec<FeatureSet> = members.iter().map(|m| m.manifest.features.defaults()).collect();
    let mut chosen = plain.clone();
    for (index, need) in needs {
        if let Some(features) = chosen.get_mut(*index) {
            features.clone_from(need.features);
        }
    }
    let roots = |features: &[FeatureSet]| -> Vec<activate::Root<'_>> {
        let parts = names.iter().zip(&candidates).zip(&dev_dependencies).zip(features);
        parts
            .map(|(((name, candidate), dev), features)| activate::Root {
                name,
                candidate,
                features: features.clone(),
                dev_dependencies: dev,
            })
            .collect()
    };
    let (command_roots, plain_roots) = (roots(&chosen), roots(&plain));
    let unified = |roots: &[activate::Root<'_>], index: usize, tests: bool| {
        activate::unified(roots, index, tests, platforms.target, |name| lookup(name))
    };
    let mut activations = Vec::new();
    for (index, need) in needs {
        let Some(member) = members.get(*index) else { continue };
        let every_feature: FeatureSet = member.manifest.features.names().cloned().collect();
        let full = activate_member(member, &every_feature, true)?;
        refuse_cycles(&full)?;
        let build = unified(&command_roots, *index, false)?;
        let test = unified(&command_roots, *index, true)?;
        let tools = tool_packages::tool_builds(test.packages.keys(), platforms, lookup)?;
        activations.push((*index, need.everything, build, test, tools));
    }
    let selected = activations.len();
    if with_homes {
        let mut homes_tried = BTreeSet::new();
        let mut next = 0;
        while let Some((root, _, _, test, tools)) = activations.get(next) {
            next += 1;
            let in_tools = tools.iter().flat_map(|tool| tool.activation.packages.keys());
            let reached: Vec<usize> = test
                .packages
                .keys()
                .chain(in_tools)
                .filter(|name| loader.members.contains(*name))
                .filter_map(|name| members.iter().position(|m| m.manifest.package.name == *name))
                .filter(|index| index != root)
                .collect();
            for index in reached {
                if !homes_tried.insert(index) {
                    continue;
                }
                let build = unified(&plain_roots, index, false)?;
                let test = unified(&plain_roots, index, true)?;
                // Its own build refuses the cycle; this one is only compared with.
                if refuse_cycles(&test).is_ok() {
                    activations.push((index, false, build, test, Vec::new()));
                }
            }
        }
    }
    let wanted = |name: &PackageName| {
        activations.iter().any(|(_, everything, _, test, tools)| {
            *everything || test.packages.contains_key(name) || in_tools(tools, name)
        })
    };

    let mut fetched: BTreeMap<PackageName, Placed> = BTreeMap::new();
    let mut lock_entries = Vec::new();
    for (name, version) in &resolution.packages {
        if !wanted(name) {
            lock_entries.push(loader.locked_unfetched(name, version)?);
            continue;
        }
        let placed = loader.fetch(name, version)?;
        let (name, version, source) = (name.clone(), version.clone(), placed.origin.source());
        let checksum = placed.checksum.clone();
        lock_entries.push(LockedPackage { name: name.clone(), version, source, checksum });
        fetched.insert(name, placed);
    }

    let mut graphs = Vec::new();
    for (index, everything, build, test, tools) in &activations {
        let Some(root) = members.get(*index) else { continue };
        let root_name = &root.manifest.package.name;
        let mut nodes = vec![Node::new(root.clone(), Origin::Root)];
        for name in resolution.packages.keys() {
            let reached = test.packages.contains_key(name) || in_tools(tools, name);
            if name == root_name || !(*everything || reached) {
                continue;
            }
            let Some(placed) = fetched.get(name) else { continue };
            nodes.push(Node::new(placed.package.clone(), placed.origin.clone()));
        }
        let build_set = set_of(&nodes, build);
        let test_set = set_of(&nodes, test);
        let tool_sets: Vec<Set> =
            tools.iter().map(|tool| set_of(&nodes, &tool.activation)).collect();
        for (at, node) in nodes.iter_mut().enumerate() {
            let in_test = test_set.members.get(at).cloned().flatten();
            let in_tool =
                || tool_sets.iter().find_map(|set| set.members.get(at).cloned().flatten());
            let member = in_test.or_else(in_tool).unwrap_or_default();
            node.dependencies = member.dependencies;
            node.dev_dependencies = member.dev_dependencies;
        }
        link_build_dependencies(&mut nodes, platforms.target, lookup);
        let for_build =
            tool_packages::needed_by(build.packages.keys(), tools, platforms.target, lookup);
        let tool_graphs = tools
            .iter()
            .filter_map(|tool| {
                let graph = tool_graph(tool, &fetched, platforms.host, lookup)?;
                Some(ToolGraph { graph, for_build: for_build.contains(&tool.tool) })
            })
            .collect();
        graphs.push(Graph { nodes, build: build_set, test: test_set, tools: tool_graphs });
    }

    let unused = replacements.unused(|name| resolution.packages.contains_key(name));
    let lockfile = Lockfile::new(lock_entries);
    if recorded.as_ref() != Some(&lockfile) {
        if *locking == Locking::Frozen {
            return Err(GraphError::LockOutOfDate);
        }
        fsx::replace(&lock_path, lockfile.render())?;
    }
    let homes = graphs.split_off(selected.min(graphs.len()));
    Ok(Loaded { graphs, homes, unused })
}

fn in_tools(tools: &[ToolBuild], name: &PackageName) -> bool {
    tools.iter().any(|tool| tool.activation.packages.contains_key(name))
}

/// Gives every node the edges to its build-dependencies that count on `platform`.
fn link_build_dependencies<'a>(
    nodes: &mut [Node],
    platform: Option<&Platform>,
    lookup: impl Fn(&PackageName) -> Option<&'a Candidate>,
) {
    let names: Vec<PackageName> =
        nodes.iter().map(|node| node.package.manifest.package.name.clone()).collect();
    for node in nodes.iter_mut() {
        let Some(candidate) = lookup(&node.package.manifest.package.name) else { continue };
        node.build_dependencies = candidate
            .build_dependencies
            .iter()
            .filter(|requirement| requirement.holds_on(platform))
            .filter_map(|requirement| names.iter().position(|name| *name == requirement.name))
            .collect();
    }
}

/// The graph of a tool's build: the tool and what it reaches, one set for
/// both builds. None if a package of it was not fetched.
fn tool_graph<'a>(
    tool: &ToolBuild,
    fetched: &BTreeMap<PackageName, Placed>,
    host: Option<&Platform>,
    lookup: impl Fn(&PackageName) -> Option<&'a Candidate>,
) -> Option<Graph> {
    let root = fetched.get(&tool.tool)?;
    let mut nodes = vec![Node::new(root.package.clone(), root.origin.clone())];
    for name in tool.activation.packages.keys().filter(|name| **name != tool.tool) {
        let placed = fetched.get(name)?;
        nodes.push(Node::new(placed.package.clone(), placed.origin.clone()));
    }
    let set = set_of(&nodes, &tool.activation);
    for (node, member) in nodes.iter_mut().zip(&set.members) {
        node.dependencies = member.clone().unwrap_or_default().dependencies;
    }
    link_build_dependencies(&mut nodes, host, lookup);
    Some(Graph { nodes, build: set.clone(), test: set, tools: Vec::new() })
}

impl Node {
    fn new(package: Package, origin: Origin) -> Self {
        Self {
            package,
            origin,
            dependencies: Vec::new(),
            dev_dependencies: Vec::new(),
            build_dependencies: Vec::new(),
        }
    }
}

/// An activation in terms of the graph's nodes.
fn set_of(nodes: &[Node], activation: &Activation) -> Set {
    let index_of = |name: &PackageName| {
        nodes.iter().position(|node| node.package.manifest.package.name == *name)
    };
    let members = nodes
        .iter()
        .map(|node| {
            let active = activation.packages.get(&node.package.manifest.package.name)?;
            Some(Member {
                features: active.features.clone(),
                dependencies: active.dependencies.iter().filter_map(index_of).collect(),
                dev_dependencies: active.dev_dependencies.iter().filter_map(index_of).collect(),
            })
        })
        .collect();
    Set { members }
}

/// Development dependencies count too: a static library that the root's
/// tests link cannot itself need the root, whose library comes first. So do
/// the dependencies that some feature switches on.
fn refuse_cycles(full: &Activation) -> Result<(), GraphError> {
    let names: Vec<&PackageName> = full.packages.keys().collect();
    let index_of = |name: &PackageName| names.iter().position(|known| *known == name);
    let successors: Vec<Vec<usize>> = full
        .packages
        .values()
        .map(|active| {
            let edges = active.dependencies.iter().chain(&active.dev_dependencies);
            edges.filter_map(index_of).collect()
        })
        .collect();
    let Some(cycle) = cycle::find(&successors) else { return Ok(()) };
    let names: Vec<&PackageName> = cycle.iter().map(|&index| names[index]).collect();
    match names.as_slice() {
        [name, _] => Err(GraphError::DependsOnItself((*name).clone())),
        _ => Err(GraphError::Cycle(names.iter().map(ToString::to_string).collect())),
    }
}

impl Graph {
    pub fn root(&self) -> &Package {
        &self.nodes[0].package
    }

    /// The packages as the build planner sees them, all with the settings
    /// for one target, since one compiler builds them all, and each with the
    /// features that are on for it. A package that the tests need with other
    /// features, or on top of dependencies in another form, is a unit of its
    /// own. `own_dir` names the output directory of a package that is built
    /// from sources that cannot change; it is given the package and what
    /// [`Graph::fixed_inputs`] says. The others go to the plan's output
    /// directory, or to `test_dir` if the tests need another form of them.
    pub fn units(
        &self,
        target: &Target,
        compiler: CompilerKind,
        test_dir: &Path,
        own_dir: impl Fn(&Node, &str) -> PathBuf,
    ) -> Result<Units, IoError> {
        let count = self.nodes.len();
        let mut separate = vec![None; count];
        for index in 0..count {
            self.differs(index, &mut separate);
        }
        let mut build_unit = vec![None; count];
        let mut next = 0;
        for (index, member) in self.build.members.iter().enumerate() {
            if member.is_some() {
                build_unit[index] = Some(next);
                next += 1;
            }
        }
        let mut test_unit = build_unit.clone();
        for (index, member) in self.test.members.iter().enumerate() {
            if member.is_some() && separate[index] == Some(true) {
                test_unit[index] = Some(next);
                next += 1;
            } else if member.is_none() {
                test_unit[index] = None;
            }
        }
        let root_separate = separate[0] == Some(true);
        let mapped = |indices: &[usize], to: &[Option<usize>]| -> Vec<usize> {
            indices.iter().filter_map(|&index| to[index]).collect()
        };

        let mut units = Vec::new();
        let mut nodes = Vec::new();
        let mut described = Vec::new();
        let variants = [(&self.build, &build_unit, false), (&self.test, &test_unit, true)];
        for (set, numbering, is_test) in variants {
            for (index, member) in set.members.iter().enumerate() {
                let Some(member) = member else { continue };
                if is_test && separate[index] != Some(true) {
                    continue;
                }
                let node = &self.nodes[index];
                let facts = CfgFacts { target, compiler, features: &member.features };
                let fixed = self.fixed_inputs(set, index);
                let out_dir = match &fixed {
                    Some(inputs) => Some(own_dir(node, inputs)),
                    // Only where both forms are built do they need two places.
                    None => (is_test && self.build.members[index].is_some())
                        .then(|| test_dir.to_owned()),
                };
                let dev = match (index, is_test, root_separate) {
                    (0, true, _) | (0, false, false) => {
                        let test_member = self.test.members[0].as_ref();
                        mapped(test_member.map_or(&[], |m| &m.dev_dependencies), &test_unit)
                    }
                    _ => Vec::new(),
                };
                let mut unit = Unit {
                    dependencies: mapped(&member.dependencies, numbering),
                    dev_dependencies: dev,
                    out_dir,
                    ..node.package.for_target(&facts).unit()
                };
                if let (Some(cmake), None) = (&mut unit.cmake, &fixed) {
                    cmake.inputs = node.package.tracked_files()?;
                }
                units.push(unit);
                nodes.push(index);
                described.push(description(node, &member.features));
            }
        }
        Ok(Units { units, test_root: test_unit[0].unwrap_or(0), nodes, described })
    }

    /// Whether the tests need the node in another form than the build:
    /// because the build does not reach it, its features differ, or a
    /// dependency differs. Memoized in `separate`; the graph has no cycles.
    fn differs(&self, index: usize, separate: &mut Vec<Option<bool>>) -> bool {
        if let Some(known) = separate[index] {
            return known;
        }
        let differs = match (&self.build.members[index], &self.test.members[index]) {
            (_, None) => false,
            (None, Some(_)) => true,
            (Some(build), Some(test)) => {
                build
                    != &Member { dev_dependencies: build.dev_dependencies.clone(), ..test.clone() }
                    || test
                        .dependencies
                        .iter()
                        .any(|&dependency| self.differs(dependency, separate))
            }
        };
        separate[index] = Some(differs);
        differs
    }

    /// Names the package and everything it depends on in `set`, a
    /// [`fixed_input`] line each, or is `None` if any of them has a source
    /// that can change.
    fn fixed_inputs(&self, set: &Set, index: usize) -> Option<String> {
        let mut closure = BTreeSet::new();
        let mut pending = vec![index];
        while let Some(next) = pending.pop() {
            if closure.insert(next) {
                let member = set.members.get(next).and_then(Option::as_ref);
                pending.extend(member.into_iter().flat_map(|member| &member.dependencies));
            }
        }
        let mut inputs = String::new();
        for member in closure {
            let node = &self.nodes[member];
            let package = &node.package.manifest.package;
            let features = set.members.get(member).and_then(Option::as_ref);
            let features = features.map(|member| &member.features);
            inputs.push_str(&fixed_input(&package.name, &package.version, &node.origin, features)?);
        }
        Some(inputs)
    }
}

/// `<name> <version> <source>`, with the source as the lockfile records it
/// or the directory of a path dependency, and the features that are on.
fn description(node: &Node, features: &FeatureSet) -> String {
    let package = &node.package.manifest.package;
    let source = match node.origin.source() {
        Some(source) => source.to_string(),
        None => format!("path {}", node.package.root.display()),
    };
    let names: Vec<&str> = features.iter().map(FeatureName::as_str).collect();
    format!("{} {} {source} features={}", package.name, package.version, names.join(","))
}

/// `<name> <version> <source>`, with the source as the lockfile records it,
/// and the features that are on, if any; `None` for a package whose source
/// can change.
fn fixed_input(
    name: &PackageName,
    version: &Version,
    origin: &Origin,
    features: Option<&FeatureSet>,
) -> Option<String> {
    let source = origin.source().filter(|_| origin.is_immutable())?;
    let features = features.filter(|features| !features.is_empty()).map(|features| {
        let names: Vec<&str> = features.iter().map(FeatureName::as_str).collect();
        format!(" features={}", names.join(","))
    });
    Some(format!("{name} {version} {source}{}\n", features.unwrap_or_default()))
}

/// Every version the sources offer for a package that no manifest mentions
/// yet, for choosing a requirement when it is added.
pub fn offered(
    session: &Session,
    name: &PackageName,
    registry: Option<&RegistryName>,
) -> Result<Vec<Candidate>, GraphError> {
    let loader = Loader {
        session,
        locking: &Locking::Update(Vec::new()),
        vendor_dir: PathBuf::new(),
        recorded: BTreeMap::new(),
        placed: BTreeMap::new(),
        deferred: BTreeMap::new(),
        asked: RefCell::new(BTreeSet::new()),
        pinned: registry
            .map(|registry| {
                let want = Want {
                    registry: registry.clone(),
                    by: String::new(),
                    root: true,
                    named: true,
                    in_index: false,
                };
                (name.clone(), want)
            })
            .into_iter()
            .collect(),
        registry_of: RefCell::new(BTreeMap::new()),
        listed_from: RefCell::new(BTreeMap::new()),
        moved: BTreeMap::new(),
        clients: RefCell::new(BTreeMap::new()),
        listings: RefCell::new(BTreeMap::new()),
        copies: RefCell::new(BTreeMap::new()),
        trust_kept: true,
        members: BTreeSet::new(),
        patched: BTreeSet::new(),
    };
    loader.list(name)
}

pub fn read_lockfile(path: &Path) -> Result<Option<Lockfile>, GraphError> {
    if !path.exists() {
        return Ok(None);
    }
    let lockfile = Lockfile::parse(&fsx::read_small_text(path, fsx::Small::LOCKFILE)?)
        .map_err(|source| GraphError::Lockfile { path: path.to_owned(), source })?;
    Ok(Some(lockfile))
}

/// The dependency tables that count for a package: the dev-dependencies
/// only for a root.
fn kinds_of(is_root: bool) -> impl Iterator<Item = DependencyKind> {
    DependencyKind::ALL.into_iter().filter(move |kind| is_root || *kind != DependencyKind::Dev)
}

fn candidate_of(package: &Package) -> Candidate {
    let manifest = &package.manifest;
    Candidate {
        version: manifest.package.version.clone(),
        cxx_std: language::offered_cxx_std(manifest, &package.sources).map(|std| std.level),
        dependencies: manifest.requirements(DependencyKind::Normal),
        build_dependencies: manifest.requirements(DependencyKind::Build),
        features: manifest.features.clone(),
        yanked: false,
    }
}

/// A package whose place is known.
struct Placed {
    package: Package,
    origin: Origin,
    checksum: Option<Sha256>,
}

struct Deferred {
    dependent: PackageName,
    dependent_root: PathBuf,
    dependency: Dependency,
}

/// One version a registry-like source offers.
enum Listed {
    Registry { registry: RegistryName, entry: IndexEntry },
    Builtin(&'static Builtin),
    Vendored { dir: PathBuf },
}

struct Loader<'a> {
    session: &'a Session,
    locking: &'a Locking,
    vendor_dir: PathBuf,
    recorded: BTreeMap<PackageName, LockedPackage>,
    /// Packages that a manifest pins to a place: `path`, `url` and `git` dependencies.
    placed: BTreeMap<PackageName, Placed>,
    /// Optional `git` and `url` dependencies of dependencies, fetched only
    /// once the resolver asks for them.
    deferred: BTreeMap<PackageName, Vec<Deferred>>,
    /// Deferred packages the resolver asked for.
    asked: RefCell<BTreeSet<PackageName>>,
    /// Registries the root's manifest names. They overrule what others imply.
    pinned: BTreeMap<PackageName, Want>,
    /// The registry to list a package from, as the first request for it said.
    registry_of: RefCell<BTreeMap<PackageName, Want>>,
    listed_from: RefCell<BTreeMap<PackageName, RegistryName>>,
    /// Packages listed again from another registry after a resolution.
    moved: BTreeMap<PackageName, Want>,
    clients: RefCell<BTreeMap<RegistryName, Option<Rc<RegistryClient<'a>>>>>,
    listings: RefCell<BTreeMap<PackageName, Vec<(Version, Listed)>>>,
    /// Where the index lines of each package listed from a registry came from.
    copies: RefCell<BTreeMap<PackageName, IndexCopy>>,
    /// Whether a kept index copy that has the locked version may answer
    /// instead of the registry. Otherwise only a copy read in this run may.
    trust_kept: bool,
    /// The members of a workspace, which are compiled with their own C++
    /// standard and so ask for none in the resolution.
    members: BTreeSet<PackageName>,
    /// The packages `[patch]` names. What other manifests say of where
    /// they come from does not count.
    patched: BTreeSet<PackageName>,
}

impl<'a> Loader<'a> {
    fn package(&self, dir: &Path) -> Result<Package, GraphError> {
        self.sourced(Package::load(dir)?, None)
    }

    /// Gives a recipe the code it describes. `remote` is the registry on the
    /// network that the package came from, if it came from one.
    fn sourced(
        &self,
        package: Package,
        remote: Option<&RegistryName>,
    ) -> Result<Package, GraphError> {
        let Some(source) = &package.manifest.source else { return Ok(package) };
        let kept = package.root.join(UPSTREAM_DIR);
        let dir = if kept.is_dir() {
            kept
        } else {
            let name = package.manifest.package.name.clone();
            let label = format!("{name} {}", package.manifest.package.version);
            self.session
                .upstream_source(source, remote, &label)
                .map_err(|source| GraphError::Upstream { name, source })?
        };
        Ok(package.with_source(&dir)?)
    }

    /// The vendored copy of the version the lockfile records, if there is
    /// one and it is what `fracht vendor` copied there.
    fn vendored(&self, name: &PackageName) -> Option<(PathBuf, &LockedPackage)> {
        let locked = self.recorded.get(name).filter(|_| !self.locking.refreshes(name))?;
        let dir = self.vendor_dir.join(package_id(name, &locked.version));
        let status = self.session.vendor_checks().status(&dir, locked);
        let usable = status.is_ok_and(|status| status == Status::Matches);
        usable.then_some((dir, locked))
    }

    /// Places what `[patch]` names, before any other manifest is read, and
    /// pins the registry of a patch that names one. Returns the versions
    /// each patched package may have.
    fn place_patches(
        &mut self,
        top: &Path,
        members: &[Package],
        replacements: &Replacements,
    ) -> Result<BTreeMap<PackageName, version::VersionReq>, GraphError> {
        let tables = [
            ("patch", replacements.patches.keys().collect::<Vec<_>>()),
            ("override", replacements.overrides.keys().collect()),
        ];
        for (table, names) in tables {
            let member = names
                .into_iter()
                .find(|name| members.iter().any(|member| member.manifest.package.name == **name));
            if let Some(name) = member {
                return Err(GraphError::ReplacesMember { table, name: name.clone() });
            }
        }
        let dependent = match members {
            [only] => only.manifest.package.name.clone(),
            _ => PackageName::workspace_root(),
        };
        self.patched = replacements.patches.keys().cloned().collect();
        let mut patched = BTreeMap::new();
        for (name, patch) in &replacements.patches {
            if let Some((registry, req)) = patch.registry() {
                let want = Want {
                    registry: registry.clone(),
                    by: "[patch]".to_owned(),
                    root: true,
                    named: true,
                    in_index: false,
                };
                self.pinned.insert(name.clone(), want);
                patched.insert(name.clone(), req.clone());
                continue;
            }
            self.place_at(&dependent, top, name, &patch.dependency())?;
            let Some(placed) = self.placed.get(name) else { continue };
            let found = &placed.package.manifest.package.version;
            if let DependencySource::Path { req: Some(req), .. }
            | DependencySource::Git { req: Some(req), .. } = patch.source()
                && !req.matches(found)
            {
                return Err(GraphError::PatchVersion {
                    name: name.clone(),
                    req: req.clone(),
                    found: found.clone(),
                    dir: placed.package.root.clone(),
                });
            }
            patched.insert(name.clone(), version::exactly(found));
        }
        Ok(patched)
    }

    fn collect_placed(&mut self, dependent: &Package, is_root: bool) -> Result<(), GraphError> {
        let manifest = &dependent.manifest;
        let entries: Vec<(PackageName, Dependency)> = kinds_of(is_root)
            .flat_map(|kind| manifest.dependency_entries(kind))
            .map(|entry| (entry.name.clone(), entry.dependency.clone()))
            .collect();
        for (name, dependency) in &entries {
            if self.patched.contains(name) {
                continue;
            }
            if let Some(want) = Want::of(dependency, dependent, is_root) {
                if want.root && want.named {
                    self.pinned.entry(name.clone()).or_insert(want);
                } else {
                    self.ask(name, want);
                }
                continue;
            }
            let fetched = matches!(
                dependency.source,
                DependencySource::Git { .. } | DependencySource::Url { .. }
            );
            if fetched && dependency.optional && !is_root {
                self.deferred.entry(name.clone()).or_default().push(Deferred {
                    dependent: manifest.package.name.clone(),
                    dependent_root: dependent.root.clone(),
                    dependency: dependency.clone(),
                });
                continue;
            }
            self.place(&manifest.package.name, &dependent.root, name, dependency)?;
        }
        Ok(())
    }

    fn place_deferred(&mut self, name: &PackageName) -> Result<(), GraphError> {
        for deferred in self.deferred.remove(name).unwrap_or_default() {
            let Deferred { dependent, dependent_root, dependency } = deferred;
            self.place(&dependent, &dependent_root, name, &dependency)?;
        }
        Ok(())
    }

    /// Makes a `path`, `url` or `git` dependency available, and with it
    /// those of its own, unless `[patch]` says where the package comes from.
    fn place(
        &mut self,
        dependent: &PackageName,
        dependent_root: &Path,
        name: &PackageName,
        dependency: &Dependency,
    ) -> Result<(), GraphError> {
        if self.patched.contains(name) {
            return Ok(());
        }
        self.place_at(dependent, dependent_root, name, dependency)
    }

    fn place_at(
        &mut self,
        dependent: &PackageName,
        dependent_root: &Path,
        name: &PackageName,
        dependency: &Dependency,
    ) -> Result<(), GraphError> {
        let locked_commit = match &dependency.source {
            DependencySource::Git { url, reference, .. } => {
                self.locked_commit(name, url, reference)?
            }
            _ => None,
        };
        let vendored = match &dependency.source {
            DependencySource::Git { .. } if locked_commit.is_none() => None,
            _ => self.vendored(name),
        };
        let (dir, origin, checksum) = match (&dependency.source, vendored) {
            (DependencySource::Registry { .. }, _) => return Ok(()),
            (DependencySource::Path { path, .. }, _) => {
                (path_dependency_dir(dependent_root, path), Origin::Path, None)
            }
            (_, Some((dir, locked))) => {
                (dir, Origin::Vendored(locked.source.clone()), locked.checksum.clone())
            }
            (DependencySource::Url { url, sha256 }, None) => {
                let dir = self
                    .session
                    .url_source(url, sha256)
                    .map_err(|source| GraphError::Url { name: name.clone(), source })?;
                (dir, Origin::Url(url.clone()), Some(sha256.clone()))
            }
            (DependencySource::Git { url, reference, .. }, None) => {
                let checkout = git::checkout(self.session, url, reference, locked_commit.as_ref())
                    .map_err(|source| GraphError::Git { name: name.clone(), source })?;
                let (url, reference) = (url.clone(), reference.clone());
                let git = GitSource { url, reference, commit: checkout.commit };
                (checkout.dir, Origin::Git(git), None)
            }
        };
        if let Some(known) = self.placed.get(name) {
            if known.package.root != dir {
                return Err(GraphError::TwoPlaces {
                    name: name.clone(),
                    first: known.package.root.clone(),
                    second: dir,
                });
            }
            return Ok(());
        }
        let package = self.sourced(package_in(dependent, name, dir)?, None)?;
        self.placed.insert(name.clone(), Placed { package: package.clone(), origin, checksum });
        self.collect_placed(&package, false)
    }

    /// The commit that the lockfile records for a git dependency, as long as
    /// it was recorded for the same repository and reference.
    fn locked_commit(
        &self,
        name: &PackageName,
        url: &str,
        reference: &GitReference,
    ) -> Result<Option<CommitId>, GraphError> {
        let recorded = self.recorded.get(name).filter(|_| !self.locking.refreshes(name));
        let Some(LockedSource::Git(source)) = recorded.and_then(|locked| locked.source.clone())
        else {
            return Ok(None);
        };
        if source.url != url {
            Ok(None)
        } else if source.reference == *reference {
            Ok(Some(source.commit))
        } else if *self.locking == Locking::Frozen {
            Err(GraphError::GitReferenceChanged {
                name: name.clone(),
                wanted: lockfile::describe(reference),
                recorded: lockfile::describe(&source.reference),
            })
        } else {
            Ok(None)
        }
    }

    /// Notes a request; a named registry takes the place of an implied one.
    fn ask(&self, name: &PackageName, want: Want) {
        let mut registry_of = self.registry_of.borrow_mut();
        match registry_of.get_mut(name) {
            Some(known) if want.named && !known.named => *known = want,
            Some(_) => {}
            None => {
                registry_of.insert(name.clone(), want);
            }
        }
    }

    fn want(&self, name: &PackageName) -> Want {
        let asked = self.registry_of.borrow().get(name).cloned();
        self.pinned.get(name).cloned().or(asked).unwrap_or_else(|| Want {
            registry: RegistryName::default_registry(),
            by: String::new(),
            root: false,
            named: false,
            in_index: false,
        })
    }

    /// Checks that every package of the resolution is wanted from one
    /// registry and was listed from it. Returns those listed from another.
    fn settle(
        &self,
        roots: &[Package],
        resolution: &resolve::Resolution,
    ) -> Result<Vec<(PackageName, Want)>, GraphError> {
        let mut wants: BTreeMap<PackageName, Vec<Want>> = BTreeMap::new();
        let mut note = |dependent: &Package, is_root: bool| {
            let entries =
                kinds_of(is_root).flat_map(|kind| dependent.manifest.dependency_entries(kind));
            for DependencyEntry { name, dependency, .. } in entries {
                if let Some(want) = Want::of(dependency, dependent, is_root) {
                    wants.entry(name.clone()).or_default().push(want);
                }
            }
        };
        for root in roots {
            note(root, true);
        }
        let others = self.placed.iter().filter(|(name, _)| !self.members.contains(*name));
        for (_, placed) in others {
            note(&placed.package, false);
        }
        let listings = self.listings.borrow();
        for (name, version) in &resolution.packages {
            let listed = listings.get(name).into_iter().flatten().find(|(at, _)| at == version);
            let Some((_, Listed::Registry { registry, entry })) = listed else { continue };
            for dependency in entry.deps.iter().chain(&entry.build_deps) {
                wants.entry(dependency.name.clone()).or_default().push(Want {
                    registry: dependency.registry.clone().unwrap_or_else(|| registry.clone()),
                    by: format!("{name} {version}"),
                    root: false,
                    named: dependency.registry.is_some(),
                    in_index: true,
                });
            }
        }

        let mut moved = Vec::new();
        for (name, wants) in wants {
            let decided = self.placed.contains_key(&name) || self.patched.contains(&name);
            if !resolution.packages.contains_key(&name) || decided {
                continue;
            }
            let first = match chosen_registry(wants) {
                Ok(Some(first)) => first,
                Ok(None) => continue,
                Err((first, second)) => {
                    return Err(GraphError::TwoRegistries { name, first, second });
                }
            };
            let listed = self.listed_from.borrow().get(&name).cloned();
            if listed.is_some_and(|listed| listed != first.registry) {
                if let Some(earlier) = self.moved.get(&name) {
                    let (first, second) = (earlier.clone(), first.clone());
                    return Err(GraphError::TwoRegistries { name, first, second });
                }
                moved.push((name, first.clone()));
            }
        }
        Ok(moved)
    }

    fn client(
        &self,
        registry: &RegistryName,
    ) -> Result<Option<Rc<RegistryClient<'a>>>, RegistryError> {
        if let Some(known) = self.clients.borrow().get(registry) {
            return Ok(known.clone());
        }
        let client = self.session.registry(registry).map(Rc::new);
        self.clients.borrow_mut().insert(registry.to_owned(), client.clone());
        Ok(client)
    }

    fn list(&self, name: &PackageName) -> Result<Vec<Candidate>, GraphError> {
        if let Some((dir, _)) = self.vendored(name) {
            let package = Package::load(&dir)?;
            let candidate = candidate_of(&package);
            self.listings
                .borrow_mut()
                .insert(name.clone(), vec![(candidate.version.clone(), Listed::Vendored { dir })]);
            return Ok(vec![candidate]);
        }

        let want = self.want(name);
        let registry = want.registry.clone();
        let mut candidates = Vec::new();
        let mut listed = Vec::new();
        match self.client(&registry)? {
            Some(client) => {
                let locked = self.recorded.get(name).filter(|_| !self.locking.refreshes(name));
                let read_now =
                    !self.trust_kept && self.copies.borrow().get(name) == Some(&IndexCopy::Read);
                let cache_suffices = |entries: &[IndexEntry]| {
                    read_now
                        || self.trust_kept
                            && locked.is_some_and(|locked| {
                                entries.iter().any(|entry| entry.vers == locked.version)
                            })
                };
                let (entries, copy) = client.entries(name, cache_suffices)?;
                if !read_now {
                    self.copies.borrow_mut().insert(name.clone(), copy);
                }
                for entry in entries {
                    for dependency in entry.deps.iter().chain(&entry.build_deps) {
                        // Without a registry of its own, a dependency comes from where its dependent does.
                        let want = Want {
                            registry: dependency
                                .registry
                                .clone()
                                .unwrap_or_else(|| registry.clone()),
                            by: format!("{name} {}", entry.vers),
                            root: false,
                            named: dependency.registry.is_some(),
                            in_index: true,
                        };
                        self.ask(&dependency.name, want);
                    }
                    let requirement = |dependency: &IndexDependency| Requirement {
                        name: dependency.name.clone(),
                        req: dependency.req.clone(),
                        optional: dependency.optional,
                        features: dependency.features.clone(),
                        default_features: dependency.default_features,
                        condition: dependency.target.clone(),
                    };
                    candidates.push(Candidate {
                        version: entry.vers.clone(),
                        cxx_std: entry.cxx_std.map(|std| std.level),
                        dependencies: entry.deps.iter().map(requirement).collect(),
                        build_dependencies: entry.build_deps.iter().map(requirement).collect(),
                        features: entry.features.clone(),
                        yanked: entry.yanked,
                    });
                    listed.push((
                        entry.vers.clone(),
                        Listed::Registry { registry: registry.clone(), entry },
                    ));
                }
            }
            None if want.in_index && (want.named || registry.as_str() != DEFAULT_REGISTRY) => {
                let unless_builtin = registry == DEFAULT_REGISTRY
                    && builtin::PACKAGES.iter().any(|package| package.name == name.as_str());
                if !unless_builtin {
                    return Err(GraphError::IndexNamesUnknownRegistry { name: name.clone(), want });
                }
            }
            None if registry != DEFAULT_REGISTRY => {
                return Err(RegistryError::NotConfigured {
                    registry: registry.to_string(),
                    package: name.clone(),
                }
                .into());
            }
            None => {}
        }
        if registry == DEFAULT_REGISTRY {
            for package in builtin::PACKAGES.iter().filter(|package| package.name == name.as_str())
            {
                let Ok(version) = package.version.parse::<Version>() else { continue };
                if listed.iter().all(|(known, _)| *known != version) {
                    candidates.push(Candidate {
                        version: version.clone(),
                        cxx_std: Some(package.cxx_std),
                        dependencies: Vec::new(),
                        build_dependencies: Vec::new(),
                        features: Default::default(),
                        yanked: false,
                    });
                    listed.push((version, Listed::Builtin(package)));
                }
            }
        }
        self.listings.borrow_mut().insert(name.clone(), listed);
        self.listed_from.borrow_mut().insert(name.clone(), registry);
        Ok(candidates)
    }

    fn fetch(&mut self, name: &PackageName, version: &Version) -> Result<Placed, GraphError> {
        if let Some(placed) = self.placed.remove(name) {
            return Ok(placed);
        }
        let mut listings = self.listings.borrow_mut();
        let listed = listings
            .remove(name)
            .and_then(|versions| versions.into_iter().find(|(listed, _)| listed == version));
        // The resolver only selects versions that `list` offered.
        let Some((_, listed)) = listed else {
            return Err(GraphError::NotADependency(name.clone()));
        };
        drop(listings);

        let recorded = self
            .recorded
            .get(name)
            .filter(|locked| locked.version == *version && !self.locking.refreshes(name));
        Ok(match listed {
            Listed::Vendored { dir } => Placed {
                package: self.package(&dir)?,
                origin: Origin::Vendored(recorded.and_then(|locked| locked.source.clone())),
                checksum: recorded.and_then(|locked| locked.checksum.clone()),
            },
            Listed::Builtin(builtin) => Placed {
                package: self.package(&builtin.unpack(&self.session.home)?)?,
                origin: Origin::Builtin,
                checksum: None,
            },
            Listed::Registry { registry, entry } => {
                self.check_checksum(name, version, &registry, &entry)?;
                // `list` created the client for every registry it listed from.
                let Some(client) = self.client(&registry)? else {
                    return Err(GraphError::NotADependency(name.clone()));
                };
                let remote = client.is_remote().then_some(&registry);
                Placed {
                    package: self.sourced(Package::load(&client.source(&entry)?)?, remote)?,
                    origin: Origin::Registry(registry),
                    checksum: Some(entry.sha256),
                }
            }
        })
    }
}

impl Loader<'_> {
    /// Whether the lockfile is to decide the version of a package: it was
    /// listed from a registry and is not being updated.
    fn held(&self, name: &PackageName) -> bool {
        let listed = self.listings.borrow();
        let from_registry = listed
            .get(name)
            .into_iter()
            .flatten()
            .any(|(_, listed)| matches!(listed, Listed::Registry { .. }));
        from_registry && !self.locking.refreshes(name)
    }

    fn listed(&self, copy: IndexCopy) -> bool {
        self.copies.borrow().values().any(|known| *known == copy)
    }

    fn check_checksum(
        &self,
        name: &PackageName,
        version: &Version,
        registry: &RegistryName,
        entry: &IndexEntry,
    ) -> Result<(), GraphError> {
        let recorded = self.recorded_at(name, version);
        let unchanged = recorded
            .and_then(|locked| locked.checksum.as_ref())
            .is_none_or(|checksum| *checksum == entry.sha256);
        let from_same = recorded
            .is_none_or(|locked| locked.source == Some(LockedSource::Registry(registry.clone())));
        if let (false, true, Some(locked)) = (unchanged, from_same, recorded) {
            return Err(GraphError::ChecksumChanged {
                name: name.clone(),
                version: version.clone(),
                registry: registry.clone(),
                recorded: locked.checksum.clone().unwrap_or_else(|| entry.sha256.clone()),
                found: entry.sha256.clone(),
            });
        }
        Ok(())
    }

    fn recorded_at(&self, name: &PackageName, version: &Version) -> Option<&LockedPackage> {
        self.recorded
            .get(name)
            .filter(|locked| locked.version == *version && !self.locking.refreshes(name))
    }

    /// The lockfile's entry for a package that this build does not need,
    /// from what its source said without downloading it.
    fn locked_unfetched(
        &self,
        name: &PackageName,
        version: &Version,
    ) -> Result<LockedPackage, GraphError> {
        let entry = |source, checksum| LockedPackage {
            name: name.clone(),
            version: version.clone(),
            source,
            checksum,
        };
        if let Some(placed) = self.placed.get(name) {
            return Ok(entry(placed.origin.source(), placed.checksum.clone()));
        }
        let listings = self.listings.borrow();
        let listed = listings
            .get(name)
            .and_then(|versions| versions.iter().find(|(listed, _)| listed == version));
        let Some((_, listed)) = listed else {
            return Err(GraphError::NotADependency(name.clone()));
        };
        let recorded = self.recorded_at(name, version);
        Ok(match listed {
            Listed::Vendored { .. } => entry(
                recorded.and_then(|locked| locked.source.clone()),
                recorded.and_then(|locked| locked.checksum.clone()),
            ),
            Listed::Builtin(_) => entry(Some(LockedSource::Builtin), None),
            Listed::Registry { registry, entry: line } => {
                self.check_checksum(name, version, registry, line)?;
                entry(Some(LockedSource::Registry(registry.clone())), Some(line.sha256.clone()))
            }
        })
    }
}

impl PackageSource for Loader<'_> {
    // Boxed, since a `GraphError` holds the `ResolveError` that holds this.
    type Error = Box<GraphError>;

    fn candidates(&self, name: &PackageName) -> Result<Vec<Candidate>, Box<GraphError>> {
        // Before the placed ones: a deferred place may contradict another.
        if self.deferred.contains_key(name) {
            self.asked.borrow_mut().insert(name.clone());
            return Ok(Vec::new());
        }
        // A package pinned to a place replaces every other source of its name.
        if let Some(placed) = self.placed.get(name) {
            let mut candidate = candidate_of(&placed.package);
            if self.members.contains(name) {
                candidate.cxx_std = None;
            }
            return Ok(vec![candidate]);
        }
        self.list(name).map_err(Box::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn want(registry: &str, by: &str, root: bool, named: bool) -> Want {
        let in_index = !root;
        Want { registry: registry.parse().unwrap(), by: by.to_owned(), root, named, in_index }
    }

    #[test]
    fn fixed_input_names_the_source_as_the_lockfile_does() {
        let (name, version) = ("fmt".parse().unwrap(), "10.2.1".parse().unwrap());
        let git = GitSource {
            url: "https://example.com/fmt.git".to_owned(),
            reference: GitReference::Tag("10.2.1".to_owned()),
            commit: "ab".repeat(20).parse().unwrap(),
        };
        let input = |origin| fixed_input(&name, &version, &origin, None);
        assert_eq!(
            input(Origin::Registry("default".parse().unwrap())).unwrap(),
            "fmt 10.2.1 default\n"
        );
        let features: FeatureSet = ["std".parse().unwrap(), "fast".parse().unwrap()].into();
        let registry = Origin::Registry("default".parse().unwrap());
        assert_eq!(
            fixed_input(&name, &version, &registry, Some(&features)).unwrap(),
            "fmt 10.2.1 default features=fast,std\n"
        );
        let none = FeatureSet::new();
        assert_eq!(
            fixed_input(&name, &version, &registry, Some(&none)).unwrap(),
            "fmt 10.2.1 default\n"
        );
        assert_eq!(input(Origin::Builtin).unwrap(), "fmt 10.2.1 builtin\n");
        assert_eq!(
            input(Origin::Git(git)).unwrap(),
            format!("fmt 10.2.1 git+https://example.com/fmt.git?tag=10.2.1#{}\n", "ab".repeat(20))
        );
        let vendored = Origin::Vendored(Some(LockedSource::Registry("default".parse().unwrap())));
        assert_eq!(input(vendored), None);
        assert_eq!(input(Origin::Path), None);
    }

    #[test]
    fn one_registry_reached_twice_is_chosen() {
        let wants =
            vec![want("company", "a 1.0.0", false, false), want("company", "b 1.0.0", false, true)];
        assert_eq!(chosen_registry(wants).unwrap().unwrap().by, "b 1.0.0");
        assert_eq!(chosen_registry(Vec::new()).unwrap(), None);
    }

    #[test]
    fn two_registries_disagree_whatever_the_order() {
        let public = want("default", "aaa-pub 1.0.0", false, false);
        let private = want("company", "internal 1.0.0", false, false);
        for wants in [vec![public.clone(), private.clone()], vec![private.clone(), public.clone()]]
        {
            assert_eq!(chosen_registry(wants).unwrap_err(), (private.clone(), public.clone()));
        }
        let named = want("company", "internal 1.1.0", false, true);
        let wants = vec![public.clone(), named.clone()];
        assert_eq!(chosen_registry(wants).unwrap_err(), (named.clone(), public.clone()));

        let text = two_registries(&"secretlib".parse().unwrap(), &named, &public);
        assert!(text.contains("registry = \"company\" }"), "{text}");
    }

    #[test]
    fn root_overrules_implied_registries_but_not_named_ones() {
        let root = want("company", "app", true, true);
        let implied = want("default", "aaa-pub 1.0.0", false, false);
        let wants = vec![implied, root.clone()];
        assert_eq!(chosen_registry(wants).unwrap(), Some(root.clone()));

        let named = want("default", "named-pub 1.0.0", false, true);
        let (first, second) = chosen_registry(vec![named.clone(), root.clone()]).unwrap_err();
        assert_eq!((first, second.clone()), (root, named.clone()));
        assert!(
            two_registries(&"x".parse().unwrap(), &second, &named).contains("neither gives way")
        );
    }
}
