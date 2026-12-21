//! Versions follow SemVer 2.0 and requirements use Cargo's syntax, so the
//! `semver` crate's types are used as they are.

pub use semver::{Version, VersionReq};

/// The requirement that only `version` meets, `=1.4.0`.
pub fn exactly(version: &Version) -> VersionReq {
    VersionReq {
        comparators: vec![semver::Comparator {
            op: semver::Op::Exact,
            major: version.major,
            minor: Some(version.minor),
            patch: Some(version.patch),
            pre: version.pre.clone(),
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exactly_one_version_meets_an_exact_requirement() {
        let version: Version = "1.4.0-beta.1".parse().unwrap();
        let req = exactly(&version);
        assert!(req.matches(&version));
        assert!(!req.matches(&"1.4.0".parse().unwrap()));
        assert_eq!(req.to_string(), "=1.4.0-beta.1");
    }
}
