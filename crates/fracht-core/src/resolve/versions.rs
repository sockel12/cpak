use std::cmp::Ordering;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use pubgrub::VersionSet;

use crate::version::Version;

/// Every published version of a package, oldest first, and how much work
/// the search has done with sets of them.
#[derive(Debug, Default)]
pub(super) struct Published {
    versions: Vec<Version>,
    work: AtomicU64,
}

impl Published {
    pub(super) fn new(versions: Vec<Version>) -> Arc<Self> {
        Arc::new(Self { versions, work: AtomicU64::new(0) })
    }

    pub(super) fn versions(&self) -> &[Version] {
        &self.versions
    }

    /// One unit per word of a set handled: a set operation costs time and,
    /// as pubgrub keeps many of its results, memory in proportion to it.
    pub(super) fn work(&self) -> u64 {
        self.work.load(AtomicOrdering::Relaxed)
    }

    fn worked(&self, words: usize) {
        self.work.fetch_add(words as u64 + 1, AtomicOrdering::Relaxed);
    }
}

/// A published version of a package, as pubgrub handles it: with the list of
/// every published version of the package, so that the sets pubgrub builds
/// from it know that list too.
#[derive(Clone, Debug)]
pub(super) struct Pick {
    pub(super) version: Version,
    published: Arc<Published>,
    at: usize,
}

impl Pick {
    /// The version at `at` of `published`; `None` past its end.
    pub(super) fn new(published: &Arc<Published>, at: usize) -> Option<Self> {
        let version = published.versions.get(at)?.clone();
        Some(Self { version, published: Arc::clone(published), at })
    }
}

impl PartialEq for Pick {
    fn eq(&self, other: &Self) -> bool {
        self.version == other.version
    }
}

impl Eq for Pick {}

impl PartialOrd for Pick {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Pick {
    fn cmp(&self, other: &Self) -> Ordering {
        self.version.cmp(&other.version)
    }
}

impl fmt::Display for Pick {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.version.fmt(f)
    }
}

/// A set of versions of one package, in the form pubgrub computes with.
///
/// A requirement becomes the published versions it matches rather than a
/// range, so membership is decided by `VersionReq::matches` alone and its
/// pre-release rule needs no second implementation. The set is one bit per
/// published version, so that each of pubgrub's many set operations costs a
/// few machine words however many versions a package has.
#[derive(Clone, Debug)]
pub(super) struct Versions {
    /// `None` only in the empty and the full set, which pubgrub builds
    /// without a package.
    published: Option<Arc<Published>>,
    /// Bits past the end of `published` are 0.
    bits: Vec<u64>,
    /// Whether the set holds the versions that are not published.
    others: bool,
}

const BITS: usize = u64::BITS as usize;

impl Versions {
    /// Of `published`, oldest first, those `member` accepts by position.
    pub(super) fn of(published: &Arc<Published>, member: impl Fn(usize) -> bool) -> Self {
        let len = published.versions.len();
        published.worked(len.div_ceil(BITS));
        let mut bits = vec![0; len.div_ceil(BITS)];
        for at in (0..len).filter(|at| member(*at)) {
            bits[at / BITS] |= 1 << (at % BITS);
        }
        Self { published: Some(Arc::clone(published)), bits, others: false }
    }

    /// Whether the version at `at` of the package's published versions is in
    /// the set.
    pub(super) fn has(&self, at: usize) -> bool {
        match self.bits.get(at / BITS) {
            Some(word) if self.published.is_some() => word & (1 << (at % BITS)) != 0,
            _ => self.others,
        }
    }

    pub(super) fn holds(&self, version: &Version) -> bool {
        match self.published.as_deref().map(|published| published.versions.binary_search(version)) {
            Some(Ok(at)) => self.has(at),
            _ => self.others,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        !self.others && self.bits.iter().all(|word| *word == 0)
    }

    /// The bits of the set over `published`.
    fn over(&self, published: &Published) -> Vec<u64> {
        if self.published.is_some() {
            return self.bits.clone();
        }
        let len = published.versions.len();
        let mut bits = vec![if self.others { u64::MAX } else { 0 }; len.div_ceil(BITS)];
        clear_tail(&mut bits, len);
        bits
    }

    /// The set of the versions for which `flag` holds of their membership in
    /// both; `word` is `flag` on 64 published versions at once.
    fn combine(
        &self,
        other: &Self,
        word: fn(u64, u64) -> u64,
        flag: fn(bool, bool) -> bool,
    ) -> Self {
        let others = flag(self.others, other.others);
        let Some(published) = self.published.as_ref().or(other.published.as_ref()) else {
            return Self { published: None, bits: Vec::new(), others };
        };
        let mut bits = self.over(published);
        published.worked(bits.len());
        for (mine, theirs) in bits.iter_mut().zip(other.over(published)) {
            *mine = word(*mine, theirs);
        }
        clear_tail(&mut bits, published.versions.len());
        Self { published: Some(Arc::clone(published)), bits, others }
    }
}

fn clear_tail(bits: &mut [u64], len: usize) {
    if let Some(last) = bits.last_mut()
        && !len.is_multiple_of(BITS)
    {
        *last &= (1 << (len % BITS)) - 1;
    }
}

impl PartialEq for Versions {
    fn eq(&self, other: &Self) -> bool {
        match self.published.as_ref().or(other.published.as_ref()) {
            Some(published) => {
                published.worked(self.bits.len().max(other.bits.len()));
                self.others == other.others && self.over(published) == other.over(published)
            }
            None => self.others == other.others,
        }
    }
}

impl Eq for Versions {}

impl VersionSet for Versions {
    type V = Pick;

    fn empty() -> Self {
        Self { published: None, bits: Vec::new(), others: false }
    }

    fn full() -> Self {
        Self { published: None, bits: Vec::new(), others: true }
    }

    fn singleton(pick: Pick) -> Self {
        Self::of(&pick.published, |at| at == pick.at)
    }

    fn complement(&self) -> Self {
        let mut bits: Vec<u64> = self.bits.iter().map(|word| !word).collect();
        if let Some(published) = &self.published {
            published.worked(bits.len());
            clear_tail(&mut bits, published.versions.len());
        }
        Self { published: self.published.clone(), bits, others: !self.others }
    }

    fn intersection(&self, other: &Self) -> Self {
        self.combine(other, |a, b| a & b, |a, b| a && b)
    }

    fn union(&self, other: &Self) -> Self {
        self.combine(other, |a, b| a | b, |a, b| a || b)
    }

    fn contains(&self, pick: &Pick) -> bool {
        self.has(pick.at)
    }
}

impl fmt::Display for Versions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let published = self.published.as_deref().map(Published::versions).unwrap_or_default();
        let listed = published
            .iter()
            .enumerate()
            .filter(|(at, _)| self.has(*at) != self.others)
            .map(|(_, version)| version.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        match (self.others, listed.is_empty()) {
            (false, true) => f.write_str("no version"),
            (false, false) => f.write_str(&listed),
            (true, true) => f.write_str("any version"),
            (true, false) => write!(f, "any version except {listed}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn published() -> Arc<Published> {
        Published::new((0..70).map(|minor| Version::new(1, minor, 0)).collect())
    }

    fn set(published: &Arc<Published>, minors: &[u64]) -> Versions {
        Versions::of(published, |at| minors.contains(&published.versions[at].minor))
    }

    #[test]
    fn set_operations_agree_with_membership() {
        let published = published();
        let pick = |minor: usize| Pick::new(&published, minor).unwrap();
        let sets = [
            Versions::empty(),
            Versions::full(),
            set(&published, &[]),
            set(&published, &[0]),
            set(&published, &[0, 63, 64, 69]),
            set(&published, &[1, 2, 65]).complement(),
            Versions::singleton(pick(64)),
            Versions::singleton(pick(3)).complement(),
        ];
        let probes: Vec<Version> = [0, 1, 3, 63, 64, 65, 69, 70, 99]
            .iter()
            .map(|minor| Version::new(1, *minor, 0))
            .collect();

        for a in &sets {
            for b in &sets {
                for probe in &probes {
                    let (in_a, in_b) = (a.holds(probe), b.holds(probe));
                    assert_eq!(a.intersection(b).holds(probe), in_a && in_b, "{a} ∩ {b}");
                    assert_eq!(a.union(b).holds(probe), in_a || in_b, "{a} ∪ {b}");
                }
                let members =
                    |set: &Versions| probes.iter().map(|p| set.holds(p)).collect::<Vec<_>>();
                assert_eq!(a == b, members(a) == members(b), "{a} = {b}");
                assert_eq!(a.is_disjoint(b), a.intersection(b).is_empty(), "{a} ∩ {b}");
                let subset = probes.iter().all(|p| !a.holds(p) || b.holds(p));
                assert_eq!(a.subset_of(b), subset, "{a} ⊆ {b}");
            }
            assert_eq!(a.complement().complement(), *a);
            assert_eq!(a.is_empty(), *a == Versions::empty());
        }
        assert!(Versions::singleton(pick(5)).contains(&pick(5)));
        assert!(!Versions::singleton(pick(5)).contains(&pick(6)));
    }
}
