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
    pub dependencies: Vec<(PackageName, VersionReq)>,
    pub yanked: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub root: &'a PackageName,
    pub root_version: &'a Version,
    /// The standard the project is compiled with, if it names one.
    pub cxx_std: Option<CxxStd>,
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

/// `E` is the error of the [`PackageSource`].
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ResolveError<E: std::error::Error + 'static> {
    #[error("no combination of versions satisfies every requirement\n{explanation}")]
    NoSolution { explanation: String },
    #[error("cannot look up the versions of `{package}`: {source}")]
    Source { package: PackageName, source: E },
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

pub fn resolve<E: std::error::Error + 'static>(
    request: &Request<'_>,
    source: &dyn PackageSource<Error = E>,
) -> Result<Resolution, ResolveError<E>> {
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
struct Catalog<'a, E> {
    request: &'a Request<'a>,
    source: &'a dyn PackageSource<Error = E>,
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
            } else if let Some(needed) =
                candidate.cxx_std.filter(|needed| !fits(Some(*needed), self.request.cxx_std))
            {
                listing.rejected.push((candidate.version, Rejection::NeedsStd(needed)));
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

impl<E: std::error::Error + 'static> DependencyProvider for Catalog<'_, E> {
    type P = PackageName;
    type V = Version;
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
    ) -> Result<Option<Version>, ResolveError<E>> {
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
    ) -> Result<Dependencies<PackageName, Versions, String>, ResolveError<E>> {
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
