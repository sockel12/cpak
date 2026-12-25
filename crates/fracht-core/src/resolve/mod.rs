//! Picks one version of every package a project needs.
//!
//! A C++ program cannot link two versions of one library, so unlike Cargo the
//! whole graph shares a single version per package. The search is pubgrub's;
//! this module supplies the rules (yanked versions, C++ standards, the
//! lockfile) and words the explanation when no selection exists.
//!
//! Features take part as packages of their own: `a` with the feature `tls`
//! is a node that exists in the version of `a` that is chosen and depends on
//! what `tls` switches on, so that an optional dependency is chosen only if
//! a feature that somebody asks for switches it on. A version that does not
//! declare a feature that a dependent asks for cannot be chosen for that
//! dependent. Every version counts as declaring `default`, as in Cargo: one
//! without it switches nothing on by default.

mod explain;
#[cfg(test)]
mod tests;
mod versions;

use std::cell::{Cell, RefCell};
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

use pubgrub::{
    Dependencies, DependencyProvider, PackageResolutionStatistics, PubGrubError, VersionSet,
};

use self::versions::{Pick, Published, Versions};
use crate::brand;
use crate::cxx_std::CxxStd;
use crate::feature::{self, FeatureEntry, FeatureName, FeatureSet, Features};
use crate::manifest::Dependency;
use crate::name::PackageName;
use crate::target::{DependencyCfg, Platform};
use crate::version::{Version, VersionReq};

/// What the resolver may ask about the world. Callers implement it over
/// registries, path dependencies and built-in packages.
pub trait PackageSource {
    /// Why the source could not answer, in the caller's terms.
    type Error: std::error::Error + 'static;

    /// Every known version of a package. Empty if the package is unknown.
    fn candidates(&self, name: &PackageName) -> Result<Vec<Candidate>, Self::Error>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub version: Version,
    /// The oldest C++ standard this version compiles with, if it asks for one.
    pub cxx_std: Option<CxxStd>,
    pub dependencies: Vec<Requirement>,
    /// The packages whose programs its `[[generate]]` steps run. They are
    /// chosen with everything else, one version for the whole graph.
    pub build_dependencies: Vec<Requirement>,
    pub features: Features,
    pub yanked: bool,
}

/// One dependency as its dependent declares it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Requirement {
    pub name: PackageName,
    pub req: VersionReq,
    pub optional: bool,
    pub features: FeatureSet,
    pub default_features: bool,
    /// The condition of its `[target.'cfg(…)']` table. Resolution takes
    /// the dependency in whatever it says, so that the lockfile is the
    /// same on every system; a build takes it in only where it holds.
    pub condition: Option<DependencyCfg>,
}

impl Requirement {
    /// A required dependency with its default features.
    pub fn new(name: PackageName, req: VersionReq) -> Self {
        Self {
            name,
            req,
            optional: false,
            features: FeatureSet::new(),
            default_features: true,
            condition: None,
        }
    }

    /// Whether a build on `platform` takes the dependency in; with `None`,
    /// on every platform at once, as resolution and `fracht fetch` do.
    pub fn holds_on(&self, platform: Option<&Platform>) -> bool {
        match (&self.condition, platform) {
            (Some(condition), Some(platform)) => condition.holds(platform),
            _ => true,
        }
    }

    /// The dependency `name` as a manifest declares it.
    pub fn of(name: &PackageName, dependency: &Dependency) -> Self {
        Self {
            name: name.clone(),
            req: dependency.requirement(),
            optional: dependency.optional,
            features: dependency.features.clone(),
            default_features: dependency.default_features,
            condition: None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub root: &'a PackageName,
    pub root_version: &'a Version,
    /// The standard the project is compiled with, if it names one.
    pub cxx_std: Option<CxxStd>,
    /// Those of the dependencies, dev-dependencies and build-dependencies
    /// alike. Every feature of the root counts as switched on.
    pub dependencies: &'a [Requirement],
    pub features: &'a Features,
    /// Versions from the lockfile. Each is tried before newer versions when
    /// the search comes to its package, and so is kept while it satisfies
    /// every requirement of what is chosen. Packages the search decides
    /// earlier still take their newest versions, though: a locked version
    /// that only an older version of its dependent allows gives way.
    pub locked: &'a BTreeMap<PackageName, Version>,
    /// From `[override]`: the requirement that replaces every requirement on
    /// a package, those of the root included.
    pub overrides: &'a BTreeMap<PackageName, VersionReq>,
    /// From `[patch]`: the versions a patched package may have, those its
    /// patch brings. The source offers only those.
    pub patched: &'a BTreeMap<PackageName, VersionReq>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resolution {
    /// Every package the root needs, directly or not. The root is not listed.
    pub packages: BTreeMap<PackageName, Version>,
    /// What the source said of each chosen version.
    pub candidates: BTreeMap<PackageName, Candidate>,
}

/// Whether a resolution chose, for every package of it that `held` names,
/// the version `locked` records. A package that `locked` does not record
/// was not kept.
pub fn keeps_locked(
    resolution: &Resolution,
    locked: &BTreeMap<PackageName, Version>,
    held: impl Fn(&PackageName) -> bool,
) -> bool {
    let mut chosen = resolution.packages.iter().filter(|(name, _)| held(name));
    chosen.all(|(name, version)| locked.get(name) == Some(version))
}

/// What the search may cost, in the units of [`Published::work`]. Measured
/// with release builds: synthetic registries of up to 1000 packages with 100
/// versions each that need backtracking took at most 0.5 million units, and
/// 100 million take about two seconds and 450 MB in the costliest shape found.
const MAX_WORK: u64 = 100_000_000;

/// `E` is the error of the [`PackageSource`].
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ResolveError<E: std::error::Error + 'static> {
    #[error("no combination of versions satisfies every requirement\n{explanation}")]
    NoSolution { explanation: String },
    #[error(
        "gave up looking for a combination of versions after {steps} steps\n  \
         the versions on offer leave more combinations than fracht tries; require narrower versions \
         in {manifest} (for example `=1.2.3`), update one package at a time with `fracht update <package>`, \
         or report the packages that make the search this long to the registry's operators",
        manifest = brand::MANIFEST_FILE
    )]
    GaveUp { steps: u64 },
    #[error("cannot look up the versions of `{package}`: {source}")]
    Source { package: PackageName, source: E },
    #[error(transparent)]
    Patch(#[from] PatchMismatch),
}

/// A patched package whose version does not satisfy what is asked of it.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{}", self.describe())]
pub struct PatchMismatch {
    pub package: PackageName,
    pub version: Version,
    /// Sorted, the root first.
    pub askers: Vec<Asker>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asker {
    /// A package of the graph, as `` `spdlog 1.12.0` ``, or the root.
    Package {
        by: String,
        req: VersionReq,
    },
    Override(VersionReq),
}

impl PatchMismatch {
    fn describe(&self) -> String {
        let Self { package, version, askers } = self;
        let mut text = format!("the patch for `{package}` is {version}, but");
        let mut overridden = false;
        for asker in askers {
            let (by, req) = match asker {
                Asker::Package { by, req } => (by.as_str(), req),
                Asker::Override(req) => {
                    overridden = true;
                    ("[override]", req)
                }
            };
            text.push_str(&format!("\n  {by} asks for {package} {req}"));
        }
        if overridden {
            text.push_str(&format!(
                "\n  change {package} under [override] to \"{version}\" to use the patch"
            ));
        } else {
            text.push_str(&format!(
                "\n  add {package} = \"{version}\" under [override] to force it"
            ));
        }
        text
    }
}

/// Whether a version that asks for the C++ standard `needed` may be used in a
/// project compiled with `project`. A project that names no C++ standard
/// takes any; whether it can build what it chose is decided when it builds.
pub fn fits(needed: Option<CxxStd>, project: Option<CxxStd>) -> bool {
    match (needed, project) {
        (Some(needed), Some(project)) => needed <= project,
        _ => true,
    }
}

/// A package, or one of its features.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Node {
    name: PackageName,
    feature: Option<FeatureName>,
}

impl Node {
    fn package(name: PackageName) -> Self {
        Self { name, feature: None }
    }

    fn feature(name: PackageName, feature: FeatureName) -> Self {
        Self { name, feature: Some(feature) }
    }
}

impl fmt::Display for Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.feature {
            None => write!(f, "{}", self.name),
            Some(feature) => write!(f, "{}/{feature}", self.name),
        }
    }
}

/// Whether `candidate` has `feature`, which every version has of `default`.
fn declares(candidate: &Candidate, feature: &FeatureName) -> bool {
    feature.as_str() == feature::DEFAULT || candidate.features.contains(feature.as_str())
}

/// The versions one node allows of another.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Constraint {
    Req(VersionReq),
    /// The versions that match and declare the feature of the node it
    /// constrains.
    Declaring(VersionReq),
    /// A feature exists only in the version of its package.
    Exactly(Version),
    /// A version that excludes itself.
    Nothing,
}

impl Constraint {
    fn allows(&self, version: &Version) -> bool {
        match self {
            Self::Req(req) | Self::Declaring(req) => req.matches(version),
            Self::Exactly(exact) => exact == version,
            Self::Nothing => false,
        }
    }
}

pub fn resolve<E: std::error::Error + 'static>(
    request: &Request<'_>,
    source: &dyn PackageSource<Error = E>,
) -> Result<Resolution, ResolveError<E>> {
    resolve_within(request, source, MAX_WORK)
}

fn resolve_within<E: std::error::Error + 'static>(
    request: &Request<'_>,
    source: &dyn PackageSource<Error = E>,
    budget: u64,
) -> Result<Resolution, ResolveError<E>> {
    let outcome = search(request, source, budget);
    if let (Err(ResolveError::NoSolution { .. }), false) = (&outcome, request.patched.is_empty())
        && let Some(mismatch) = patch_mismatch(request, source, budget)
    {
        return Err(mismatch.into());
    }
    outcome
}

/// Why no selection exists, if it is because a patched package does not
/// have a version that is asked for: what the graph would be if every
/// requirement on the patched packages took what their patches bring, and
/// which of the requirements as written that version does not satisfy.
fn patch_mismatch<E: std::error::Error + 'static>(
    request: &Request<'_>,
    source: &dyn PackageSource<Error = E>,
    budget: u64,
) -> Option<PatchMismatch> {
    let mut overrides = request.overrides.clone();
    overrides.extend(request.patched.iter().map(|(name, req)| (name.clone(), req.clone())));
    let relaxed = Request { overrides: &overrides, ..*request };
    let resolution = search(&relaxed, source, budget).ok()?;
    let root = request.root;
    let root_label =
        if *root == PackageName::workspace_root() { root.to_string() } else { format!("`{root}`") };
    for (name, version) in
        resolution.packages.iter().filter(|(name, _)| request.patched.contains_key(*name))
    {
        let mut askers = Vec::new();
        if let Some(req) = request.overrides.get(name) {
            if !req.matches(version) {
                askers.push(Asker::Override(req.clone()));
            }
        } else {
            let unmet = |requirement: &&Requirement| {
                requirement.name == *name && !requirement.req.matches(version)
            };
            for requirement in request.dependencies.iter().filter(unmet) {
                askers
                    .push(Asker::Package { by: root_label.clone(), req: requirement.req.clone() });
            }
            for (dependent, at) in resolution.packages.iter().filter(|(other, _)| *other != name) {
                let candidates = source.candidates(dependent).ok()?;
                let Some(candidate) = candidates.iter().find(|candidate| candidate.version == *at)
                else {
                    continue;
                };
                let all = candidate.dependencies.iter().chain(&candidate.build_dependencies);
                for requirement in all.filter(unmet) {
                    let by = format!("`{dependent} {at}`");
                    askers.push(Asker::Package { by, req: requirement.req.clone() });
                }
            }
        }
        if !askers.is_empty() {
            askers.dedup();
            return Some(PatchMismatch { package: name.clone(), version: version.clone(), askers });
        }
    }
    None
}

fn search<E: std::error::Error + 'static>(
    request: &Request<'_>,
    source: &dyn PackageSource<Error = E>,
    budget: u64,
) -> Result<Resolution, ResolveError<E>> {
    let catalog = Catalog {
        request,
        source,
        listings: RefCell::new(BTreeMap::new()),
        steps: Cell::new(0),
        budget,
    };
    let root = Node::package(request.root.clone());
    let root_version = catalog.listing(request.root)?.pick(request.root_version);
    let Some(root_version) = root_version else { return Ok(Resolution::default()) };
    let outcome = pubgrub::resolve(&catalog, root, root_version);
    match outcome {
        Ok(selected) => {
            let packages: BTreeMap<PackageName, Version> = selected
                .into_iter()
                .filter(|(node, _)| node.feature.is_none() && node.name != *request.root)
                .map(|(node, pick)| (node.name, pick.version))
                .collect();
            let chosen = |(name, version): (&PackageName, &Version)| {
                let listing = catalog.fetched(name)?;
                Some((name.clone(), listing.candidate(version)?.clone()))
            };
            let candidates = packages.iter().filter_map(chosen).collect();
            Ok(Resolution { packages, candidates })
        }
        Err(PubGrubError::NoSolution(tree)) => {
            Err(ResolveError::NoSolution { explanation: explain::explain(tree, &catalog) })
        }
        Err(
            PubGrubError::ErrorRetrievingDependencies { source, .. }
            | PubGrubError::ErrorChoosingVersion { source, .. }
            | PubGrubError::ErrorInShouldCancel(source),
        ) => Err(source),
    }
}

/// The answers of the source, fetched once per package and sorted into what
/// this request may use and what it may not.
struct Catalog<'a, E> {
    request: &'a Request<'a>,
    source: &'a dyn PackageSource<Error = E>,
    listings: RefCell<BTreeMap<PackageName, Rc<Listing>>>,
    /// How often the search has asked whether to go on.
    steps: Cell<u64>,
    budget: u64,
}

struct Listing {
    /// Newest first.
    usable: Vec<Candidate>,
    /// Newest first.
    rejected: Vec<(Version, Rejection)>,
    /// Every version, oldest first.
    published: Arc<Published>,
    /// The place in `published` of each of `usable`.
    usable_at: Vec<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rejection {
    Yanked,
    NeedsStd(CxxStd),
}

impl<E: std::error::Error + 'static> Catalog<'_, E> {
    fn listing(&self, name: &PackageName) -> Result<Rc<Listing>, ResolveError<E>> {
        if let Some(listing) = self.fetched(name) {
            return Ok(listing);
        }
        let mut candidates = if name == self.request.root {
            vec![Candidate {
                version: self.request.root_version.clone(),
                cxx_std: self.request.cxx_std,
                dependencies: self.request.dependencies.to_vec(),
                build_dependencies: Vec::new(),
                features: self.request.features.clone(),
                yanked: false,
            }]
        } else {
            self.source
                .candidates(name)
                .map_err(|source| ResolveError::Source { package: name.clone(), source })?
        };
        if let Some(patched) = self.request.patched.get(name) {
            candidates.retain(|candidate| patched.matches(&candidate.version));
        }
        for candidate in &mut candidates {
            let requirements =
                candidate.dependencies.iter_mut().chain(&mut candidate.build_dependencies);
            for requirement in requirements {
                if let Some(req) = self.request.overrides.get(&requirement.name) {
                    requirement.req = req.clone();
                }
            }
        }
        // The sort is stable, so of a version listed twice the first entry wins.
        candidates.sort_by(|a, b| b.version.cmp(&a.version));
        candidates.dedup_by(|later, earlier| later.version == earlier.version);

        let locked = self.request.locked.get(name);
        let mut listing = Listing {
            usable: Vec::new(),
            rejected: Vec::new(),
            published: Arc::default(),
            usable_at: Vec::new(),
        };
        for candidate in candidates {
            if candidate.yanked && locked != Some(&candidate.version) {
                listing.rejected.push((candidate.version, Rejection::Yanked));
            } else if let Some(needed) =
                candidate.cxx_std.filter(|needed| !fits(Some(*needed), self.request.cxx_std))
            {
                listing.rejected.push((candidate.version, Rejection::NeedsStd(needed)));
            } else {
                listing.usable.push(candidate);
            }
        }
        let mut published: Vec<Version> =
            listing.usable.iter().map(|c| c.version.clone()).collect();
        published.extend(listing.rejected.iter().map(|(version, _)| version.clone()));
        published.sort();
        let at = |version: &Version| published.binary_search(version).unwrap_or_default();
        listing.usable_at = listing.usable.iter().map(|candidate| at(&candidate.version)).collect();
        listing.published = Published::new(published);

        let listing = Rc::new(listing);
        self.listings.borrow_mut().insert(name.clone(), Rc::clone(&listing));
        Ok(listing)
    }

    fn work(&self) -> u64 {
        self.listings.borrow().values().map(|listing| listing.published.work()).sum()
    }

    fn fetched(&self, name: &PackageName) -> Option<Rc<Listing>> {
        self.listings.borrow().get(name).cloned()
    }

    /// What `node` in `candidate`, a version of its package, depends on.
    fn requirements_of(
        &self,
        node: &Node,
        candidate: &Candidate,
    ) -> Result<Vec<(Node, Constraint)>, ResolveError<E>> {
        let mut requirements = Vec::new();
        let Some(feature) = &node.feature else {
            let required = candidate.dependencies.iter().filter(|r| !r.optional);
            for requirement in required.chain(&candidate.build_dependencies) {
                self.switch_on(node, candidate, requirement, None, &mut requirements)?;
            }
            if node.name == *self.request.root {
                let version = Constraint::Exactly(candidate.version.clone());
                for name in candidate.features.names() {
                    let feature = Node::feature(node.name.clone(), name.clone());
                    requirements.push((feature, version.clone()));
                }
            }
            return Ok(requirements);
        };
        let itself = Constraint::Exactly(candidate.version.clone());
        requirements.push((Node::package(node.name.clone()), itself.clone()));
        for entry in candidate.features.get(feature.as_str()).unwrap_or_default() {
            let (name, wanted) = match entry {
                FeatureEntry::Feature(other) => {
                    let other = Node::feature(node.name.clone(), other.clone());
                    requirements.push((other, itself.clone()));
                    continue;
                }
                FeatureEntry::Dependency(name) => (name, None),
                FeatureEntry::DependencyFeature(name, wanted) => (name, Some(wanted)),
            };
            let declared = candidate.dependencies.iter().filter(|r| r.name == *name);
            for requirement in declared {
                self.switch_on(node, candidate, requirement, wanted, &mut requirements)?;
            }
        }
        Ok(requirements)
    }

    /// The dependency `requirement` of `candidate`, with the features it asks
    /// for, its defaults and `wanted`.
    fn switch_on(
        &self,
        node: &Node,
        candidate: &Candidate,
        requirement: &Requirement,
        wanted: Option<&FeatureName>,
        requirements: &mut Vec<(Node, Constraint)>,
    ) -> Result<(), ResolveError<E>> {
        let name = &requirement.name;
        let default = requirement.default_features.then(|| self.default_of(name)).transpose()?;
        let default = default.flatten();
        let asked = requirement.features.iter().chain(wanted);
        if *name == node.name {
            // A version either satisfies a requirement on its own package or
            // can never be used. Deciding that here keeps self-references out
            // of pubgrub, whose incompatibilities hold one term per package.
            if !requirement.req.matches(&candidate.version) {
                requirements.push((Node::package(name.clone()), Constraint::Nothing));
                return Ok(());
            }
            if asked.clone().any(|feature| !declares(candidate, feature)) {
                requirements.push((Node::package(name.clone()), Constraint::Nothing));
                return Ok(());
            }
            let itself = Constraint::Exactly(candidate.version.clone());
            for feature in asked.chain(&default) {
                let feature = Node::feature(name.clone(), feature.clone());
                if feature != *node {
                    requirements.push((feature, itself.clone()));
                }
            }
            return Ok(());
        }
        let req = &requirement.req;
        requirements.push((Node::package(name.clone()), Constraint::Req(req.clone())));
        for feature in asked {
            let feature = Node::feature(name.clone(), feature.clone());
            requirements.push((feature, Constraint::Declaring(req.clone())));
        }
        if let Some(default) = default {
            requirements.push((Node::feature(name.clone(), default), Constraint::Req(req.clone())));
        }
        Ok(())
    }

    /// `default`, if any version of the package declares it.
    fn default_of(&self, name: &PackageName) -> Result<Option<FeatureName>, ResolveError<E>> {
        let listing = self.listing(name)?;
        let declares = listing.usable.iter().any(|c| c.features.contains(feature::DEFAULT));
        Ok(declares.then(|| feature::DEFAULT.parse().ok()).flatten())
    }

    fn matching(&self, node: &Node, constraint: &Constraint) -> Result<Versions, ResolveError<E>> {
        let listing = self.listing(&node.name)?;
        let mut member = vec![false; listing.published.versions().len()];
        for (candidate, at) in listing.usable.iter().zip(&listing.usable_at) {
            member[*at] = constraint.allows(&candidate.version)
                && match (constraint, &node.feature) {
                    (Constraint::Declaring(_), Some(feature)) => declares(candidate, feature),
                    _ => true,
                };
        }
        Ok(Versions::of(&listing.published, |at| member[at]))
    }
}

impl Listing {
    /// pubgrub only asks about versions that `choose_version` returned, which
    /// are all usable.
    fn candidate(&self, version: &Version) -> Option<&Candidate> {
        self.usable.iter().find(|candidate| candidate.version == *version)
    }

    fn pick(&self, version: &Version) -> Option<Pick> {
        Pick::new(&self.published, self.published.versions().binary_search(version).ok()?)
    }
}

impl<E: std::error::Error + 'static> DependencyProvider for Catalog<'_, E> {
    type P = Node;
    type V = Pick;
    type VS = Versions;
    /// No version is ever reported as unavailable to pubgrub. The type is the
    /// wording `explain` attaches to the proof afterwards.
    type M = String;
    type Err = ResolveError<E>;
    type Priority = (u32, Reverse<usize>);

    /// Packages that caused conflicts go first, then those with the fewest
    /// versions left: both find a dead end before much work is built on it.
    fn prioritize(
        &self,
        package: &Node,
        range: &Versions,
        statistics: &PackageResolutionStatistics,
    ) -> Self::Priority {
        let choices = self
            .fetched(&package.name)
            .map_or(0, |listing| listing.usable_at.iter().filter(|at| range.has(**at)).count());
        (statistics.conflict_count(), Reverse(choices))
    }

    fn should_cancel(&self) -> Result<(), ResolveError<E>> {
        let steps = self.steps.get() + 1;
        self.steps.set(steps);
        if self.work() > self.budget {
            return Err(ResolveError::GaveUp { steps });
        }
        Ok(())
    }

    fn choose_version(
        &self,
        package: &Node,
        range: &Versions,
    ) -> Result<Option<Pick>, ResolveError<E>> {
        let listing = self.listing(&package.name)?;
        let mut allowed =
            listing.usable.iter().zip(&listing.usable_at).filter(|(_, at)| range.has(**at));
        let locked = self.request.locked.get(&package.name);
        let kept = allowed.clone().find(|(candidate, _)| Some(&candidate.version) == locked);
        let chosen = kept.or_else(|| allowed.next());
        Ok(chosen.and_then(|(_, at)| Pick::new(&listing.published, *at)))
    }

    fn get_dependencies(
        &self,
        package: &Node,
        pick: &Pick,
    ) -> Result<Dependencies<Node, Versions, String>, ResolveError<E>> {
        let listing = self.listing(&package.name)?;
        let Some(candidate) = listing.candidate(&pick.version) else {
            return Ok(Dependencies::Available(Default::default()));
        };
        let mut constraints: BTreeMap<Node, Versions> = BTreeMap::new();
        for (node, constraint) in self.requirements_of(package, candidate)? {
            let matching = match constraint {
                Constraint::Nothing => Versions::empty(),
                _ => self.matching(&node, &constraint)?,
            };
            constraints
                .entry(node)
                .and_modify(|allowed| *allowed = allowed.intersection(&matching))
                .or_insert(matching);
        }
        Ok(Dependencies::Available(constraints.into_iter().collect()))
    }
}
