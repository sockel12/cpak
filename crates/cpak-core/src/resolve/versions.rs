use std::collections::BTreeSet;
use std::fmt;

use pubgrub::VersionSet;

use crate::version::Version;

/// A set of versions of one package, in the form pubgrub computes with.
///
/// A requirement becomes the list of published versions it matches rather
/// than a range, so membership is decided by `VersionReq::matches` alone and
/// its pre-release rule needs no second implementation. pubgrub also needs
/// complements, hence `inverted`: the set is then every version not listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Versions {
    listed: BTreeSet<Version>,
    inverted: bool,
}

impl FromIterator<Version> for Versions {
    fn from_iter<I: IntoIterator<Item = Version>>(versions: I) -> Self {
        Self { listed: versions.into_iter().collect(), inverted: false }
    }
}

impl VersionSet for Versions {
    type V = Version;

    fn empty() -> Self {
        Self { listed: BTreeSet::new(), inverted: false }
    }

    fn singleton(version: Version) -> Self {
        Self { listed: BTreeSet::from([version]), inverted: false }
    }

    fn complement(&self) -> Self {
        Self { listed: self.listed.clone(), inverted: !self.inverted }
    }

    fn intersection(&self, other: &Self) -> Self {
        let (listed, inverted) = match (self.inverted, other.inverted) {
            (false, false) => (self.listed.intersection(&other.listed).cloned().collect(), false),
            (false, true) => (self.listed.difference(&other.listed).cloned().collect(), false),
            (true, false) => (other.listed.difference(&self.listed).cloned().collect(), false),
            (true, true) => (self.listed.union(&other.listed).cloned().collect(), true),
        };
        Self { listed, inverted }
    }

    fn contains(&self, version: &Version) -> bool {
        self.listed.contains(version) != self.inverted
    }
}

impl fmt::Display for Versions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let listed = self.listed.iter().map(Version::to_string).collect::<Vec<_>>().join(", ");
        match (self.inverted, self.listed.is_empty()) {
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

    fn set(versions: &[&str]) -> Versions {
        versions.iter().map(|version| version.parse().unwrap()).collect()
    }

    #[test]
    fn set_operations_agree_with_membership() {
        let sets = [
            Versions::empty(),
            Versions::full(),
            set(&["1.0.0"]),
            set(&["1.0.0", "2.0.0"]),
            set(&["2.0.0", "3.0.0-rc.1"]).complement(),
            set(&["1.0.0"]).complement(),
        ];
        let probes: Vec<Version> =
            ["1.0.0", "2.0.0", "3.0.0-rc.1", "4.0.0"].iter().map(|v| v.parse().unwrap()).collect();

        for a in &sets {
            for b in &sets {
                for probe in &probes {
                    let (in_a, in_b) = (a.contains(probe), b.contains(probe));
                    assert_eq!(a.intersection(b).contains(probe), in_a && in_b, "{a} ∩ {b}");
                    assert_eq!(a.union(b).contains(probe), in_a || in_b, "{a} ∪ {b}");
                }
                assert_eq!(a.is_disjoint(b), probes.iter().all(|p| !a.intersection(b).contains(p)));
            }
            assert_eq!(a.complement().complement(), *a);
        }
    }
}
