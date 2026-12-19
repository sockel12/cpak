//! Picks one version of every package a project needs.
//!
//! A C++ program cannot link two versions of one library, so unlike Cargo the
//! whole graph shares a single version per package. The search is pubgrub's;
//! this module supplies the rules (yanked versions, C++ standards, the
//! lockfile) and words the explanation when no selection exists.

mod explain;
#[cfg(test)]
mod tests;
mod versions;

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::rc::Rc;

use pubgrub::{
    Dependencies, DependencyProvider, PackageResolutionStatistics, PubGrubError, VersionSet,
};

use self::versions::Versions;
use crate::cxx_std::CxxStd;
use crate::name::PackageName;
use crate::version::{Version, VersionReq};

/// What the resolver may ask about the world. Callers implement it over
/// registries, path dependencies and built-in packages.
pub trait PackageSource {
    /// Every known version of a package. Empty if the package is unknown.
    fn candidates(&self, name: &PackageName) -> Result<Vec<Candidate>, SourceError>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub version: Version,
    /// The oldest C++ standard this version compiles with.
    pub cxx_std: CxxStd,
    pub dependencies: Vec<(PackageName, VersionReq)>,
    pub yanked: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub root: &'a PackageName,
    pub root_version: &'a Version,
    /// The standard the project is compiled with.
    pub cxx_std: CxxStd,
    pub dependencies: &'a [(PackageName, VersionReq)],
    /// Versions from the lockfile. Each is kept as long as it still satisfies
    /// every requirement.
    pub locked: &'a BTreeMap<PackageName, Version>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resolution {
    /// Every package the root needs, directly or not. The root is not listed.
    pub packages: BTreeMap<PackageName, Version>,
}

/// Why a [`PackageSource`] could not answer, in the caller's words.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct SourceError {
    pub message: String,
}

impl SourceError {
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into() }
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ResolveError {
    #[error("no combination of versions satisfies every requirement\n{explanation}")]
    NoSolution { explanation: String },
    #[error("cannot look up the versions of `{package}`: {source}")]
    Source { package: PackageName, source: SourceError },
}

pub fn resolve(
    request: &Request<'_>,
    source: &dyn PackageSource,
) -> Result<Resolution, ResolveError> {
    let catalog = Catalog { request, source, listings: RefCell::new(BTreeMap::new()) };
    match pubgrub::resolve(&catalog, request.root.clone(), request.root_version.clone()) {
        Ok(selected) => Ok(Resolution {
            packages: selected.into_iter().filter(|(name, _)| name != request.root).collect(),
        }),
        Err(PubGrubError::NoSolution(tree)) => {
            Err(ResolveError::NoSolution { explanation: explain::explain(&tree, &catalog) })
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
struct Catalog<'a> {
    request: &'a Request<'a>,
    source: &'a dyn PackageSource,
    listings: RefCell<BTreeMap<PackageName, Rc<Listing>>>,
}

struct Listing {
    /// Newest first.
    usable: Vec<Candidate>,
    /// Newest first.
    rejected: Vec<(Version, Rejection)>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rejection {
    Yanked,
    NeedsStd(CxxStd),
}

impl Catalog<'_> {
    fn listing(&self, name: &PackageName) -> Result<Rc<Listing>, ResolveError> {
        if let Some(listing) = self.fetched(name) {
            return Ok(listing);
        }
        let mut candidates = if name == self.request.root {
            vec![Candidate {
                version: self.request.root_version.clone(),
                cxx_std: self.request.cxx_std,
                dependencies: self.request.dependencies.to_vec(),
                yanked: false,
            }]
        } else {
            self.source
                .candidates(name)
                .map_err(|source| ResolveError::Source { package: name.clone(), source })?
        };
        // The sort is stable, so of a version listed twice the first entry wins.
        candidates.sort_by(|a, b| b.version.cmp(&a.version));
        candidates.dedup_by(|later, earlier| later.version == earlier.version);

        let locked = self.request.locked.get(name);
        let mut listing = Listing { usable: Vec::new(), rejected: Vec::new() };
        for candidate in candidates {
            if candidate.yanked && locked != Some(&candidate.version) {
                listing.rejected.push((candidate.version, Rejection::Yanked));
            } else if candidate.cxx_std > self.request.cxx_std {
                listing.rejected.push((candidate.version, Rejection::NeedsStd(candidate.cxx_std)));
            } else {
                listing.usable.push(candidate);
            }
        }

        let listing = Rc::new(listing);
        self.listings.borrow_mut().insert(name.clone(), Rc::clone(&listing));
        Ok(listing)
    }

    fn fetched(&self, name: &PackageName) -> Option<Rc<Listing>> {
        self.listings.borrow().get(name).cloned()
    }
}

impl Listing {
    fn matching(&self, requirement: &VersionReq) -> Versions {
        self.usable
            .iter()
            .filter(|candidate| requirement.matches(&candidate.version))
            .map(|candidate| candidate.version.clone())
            .collect()
    }

    /// pubgrub only asks about versions that `choose_version` returned, which
    /// are all usable.
    fn dependencies_of(&self, version: &Version) -> &[(PackageName, VersionReq)] {
        self.usable
            .iter()
            .find(|candidate| candidate.version == *version)
            .map(|candidate| candidate.dependencies.as_slice())
            .unwrap_or_default()
    }
}

impl DependencyProvider for Catalog<'_> {
    type P = PackageName;
    type V = Version;
    type VS = Versions;
    /// No version is ever reported as unavailable to pubgrub. The type is the
    /// wording `explain` attaches to the proof afterwards.
    type M = String;
    type Err = ResolveError;
    type Priority = (u32, Reverse<usize>);

    /// Packages that caused conflicts go first, then those with the fewest
    /// versions left: both find a dead end before much work is built on it.
    fn prioritize(
        &self,
        package: &PackageName,
        range: &Versions,
        statistics: &PackageResolutionStatistics,
    ) -> Self::Priority {
        let choices = self.fetched(package).map_or(0, |listing| {
            listing.usable.iter().filter(|candidate| range.contains(&candidate.version)).count()
        });
        (statistics.conflict_count(), Reverse(choices))
    }

    fn choose_version(
        &self,
        package: &PackageName,
        range: &Versions,
    ) -> Result<Option<Version>, ResolveError> {
        let listing = self.listing(package)?;
        let mut allowed =
            listing.usable.iter().map(|candidate| &candidate.version).filter(|v| range.contains(v));
        let locked = self.request.locked.get(package);
        let kept = allowed.clone().find(|version| Some(*version) == locked);
        Ok(kept.or_else(|| allowed.next()).cloned())
    }

    fn get_dependencies(
        &self,
        package: &PackageName,
        version: &Version,
    ) -> Result<Dependencies<PackageName, Versions, String>, ResolveError> {
        let listing = self.listing(package)?;
        let mut constraints: BTreeMap<PackageName, Versions> = BTreeMap::new();
        for (name, requirement) in listing.dependencies_of(version) {
            // A version either satisfies a requirement on its own package or
            // can never be used. Deciding that here keeps self-references out
            // of pubgrub, whose incompatibilities hold one term per package.
            let matching = if name != package {
                self.listing(name)?.matching(requirement)
            } else if requirement.matches(version) {
                continue;
            } else {
                Versions::empty()
            };
            constraints
                .entry(name.clone())
                .and_modify(|allowed| *allowed = allowed.intersection(&matching))
                .or_insert(matching);
        }
        Ok(Dependencies::Available(constraints.into_iter().collect()))
    }
}
