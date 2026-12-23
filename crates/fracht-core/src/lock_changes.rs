//! What differs between two resolutions, as `update`, `add` and `remove`
//! report it.

use crate::lockfile::{LockedPackage, LockedSource, Lockfile};
use crate::name::PackageName;
use crate::version::Version;

/// A package as a resolution is compared by: name, version, and where it
/// came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locked {
    pub name: String,
    pub version: String,
    /// The commit for git, `path` for a path dependency, else the
    /// lockfile's source.
    pub source: String,
}

impl Locked {
    pub fn new(name: &PackageName, version: &Version, source: Option<&LockedSource>) -> Self {
        let source = match source {
            Some(LockedSource::Git(git)) => git.commit.abbreviated(7).to_owned(),
            Some(source) => source.to_string(),
            None => "path".to_owned(),
        };
        Self { name: name.to_string(), version: version.to_string(), source }
    }
}

/// The packages `lockfile` records.
pub fn of_lockfile(lockfile: &Lockfile) -> Vec<Locked> {
    let package = |package: &LockedPackage| {
        Locked::new(&package.name, &package.version, package.source.as_ref())
    };
    lockfile.packages.iter().map(package).collect()
}

/// One line of the report: its status word and what follows it.
#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    pub status: &'static str,
    pub text: String,
}

/// What changed from `before` to `after`: the packages of `after` in their
/// order, then those only `before` has.
pub fn changes(before: &[Locked], after: &[Locked]) -> Vec<Change> {
    let mut changes = Vec::new();
    for new in after {
        let name = &new.name;
        let change = match before.iter().find(|old| old.name == new.name) {
            Some(old) => {
                let moved = format!("{} -> {}", old.source, new.source);
                let text = match (old.version == new.version, old.source == new.source) {
                    (true, true) => continue,
                    (true, false) => format!("{name}: {moved}"),
                    (false, true) => format!("{name} {} -> {}", old.version, new.version),
                    (false, false) => {
                        format!("{name} {} -> {} ({moved})", old.version, new.version)
                    }
                };
                Change { status: "Updating", text }
            }
            None => Change { status: "Adding", text: format!("{name} {}", new.version) },
        };
        changes.push(change);
    }
    for old in before.iter().filter(|old| after.iter().all(|kept| kept.name != old.name)) {
        changes.push(Change { status: "Removing", text: format!("{} {}", old.name, old.version) });
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn locked(name: &str, version: &str, source: &str) -> Locked {
        Locked { name: name.to_owned(), version: version.to_owned(), source: source.to_owned() }
    }

    fn change(status: &'static str, text: &str) -> Change {
        Change { status, text: text.to_owned() }
    }

    #[test]
    fn a_package_without_a_source_is_a_path_dependency() {
        let name: PackageName = "fmt".parse().unwrap();
        let version: Version = "1.2.3".parse().unwrap();
        assert_eq!(Locked::new(&name, &version, None), locked("fmt", "1.2.3", "path"));
    }

    #[test]
    fn nothing_changed_is_no_change() {
        let same = [locked("fmt", "1.0.0", "registry")];
        assert!(changes(&same, &same).is_empty());
    }

    #[test]
    fn versions_and_sources_that_moved_are_updates() {
        let before = [
            locked("a", "1.0.0", "r"),
            locked("b", "1.0.0", "r"),
            locked("c", "1.0.0", "abc1234"),
            locked("gone", "0.1.0", "r"),
        ];
        let after = [
            locked("new", "2.0.0", "r"),
            locked("a", "1.1.0", "r"),
            locked("b", "1.0.0", "path"),
            locked("c", "1.1.0", "def5678"),
        ];
        assert_eq!(
            changes(&before, &after),
            [
                change("Adding", "new 2.0.0"),
                change("Updating", "a 1.0.0 -> 1.1.0"),
                change("Updating", "b: r -> path"),
                change("Updating", "c 1.0.0 -> 1.1.0 (abc1234 -> def5678)"),
                change("Removing", "gone 0.1.0"),
            ]
        );
    }
}
