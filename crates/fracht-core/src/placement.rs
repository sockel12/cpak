//! Where the dependencies whose source can change are built in a
//! workspace. A member that another member depends on is built in its own
//! directory if it is built there exactly as it is on its own, so that it
//! is compiled once, else in a directory of that other configuration below
//! its own, so that neither overwrites the other. A path dependency that is
//! no member is built in a directory of its configuration that all members
//! share.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::checksum::Sha256;
use crate::layout;
use crate::manifest::ProfileKind;
use crate::name::{PackageName, package_id};
use crate::plan::{DEPENDENCIES_DIR, Unit};
use crate::target::TargetName;
use crate::version::Version;

/// Below a member's directory: the prefix of a directory of a configuration
/// other than the member's own, followed by the start of its key.
pub const OTHER_CONFIGURATION_PREFIX: &str = "as-";
const KEY_DIGITS: usize = 16;

/// Everything that decides how a unit is built: what all units of the
/// build share, the unit's package, source and features, and the key and
/// directory of each of its dependencies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key(Sha256);

impl Key {
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

/// The directory of a member of the workspace and the key of the member as
/// it is built on its own, if that is known.
#[derive(Clone, Debug)]
pub struct Home {
    pub dir: PathBuf,
    pub key: Option<Key>,
}

/// Where a unit whose directory depends on its key goes.
#[derive(Clone, Debug)]
pub enum Place {
    /// A member of the workspace other than the root.
    Member(Home),
    /// Any other package whose source can change: below `deps_dir`, named
    /// after `id`, its name and version, and the key.
    Shared { deps_dir: PathBuf, id: String },
    /// A package that the build of the root of the command builds in the
    /// directory of `home`: there too where it is built alike, else as [`Place::Shared`].
    Beside { home: Home, deps_dir: PathBuf, id: String },
}

/// The directory of a member whose key is `key`: its own if that is the
/// key of its own build, else one for `key` below it.
pub fn member_dir(home: &Home, key: &Key) -> PathBuf {
    if home.key.as_ref() == Some(key) {
        return home.dir.clone();
    }
    home.dir.join(format!("{OTHER_CONFIGURATION_PREFIX}{}", key.0.abbreviated(KEY_DIGITS)))
}

/// Gives each unit that `places` names, by unit, its directory: a member
/// the one [`member_dir`] chooses, and warnings as the root has; another
/// package one named after its key. Returns the key of every unit.
/// `common` is what every unit is compiled with: compiler, standard,
/// profile and whether the code is position-independent. `described` says,
/// by unit, what [`Key`] takes of the unit itself; a unit without a
/// directory of its own is built in `out_dir`.
pub fn place(
    units: &mut [Unit],
    described: &[String],
    common: &str,
    out_dir: &Path,
    places: &[Option<Place>],
) -> Vec<Key> {
    let mut keys: Vec<Option<Key>> = vec![None; units.len()];
    for unit in dependencies_first(units) {
        let mut text = format!("{common}\0{}\0", described.get(unit).map_or("", String::as_str));
        for &dependency in &units[unit].dependencies {
            let key = keys.get(dependency).cloned().flatten();
            let dir = units[dependency].out_dir.as_deref().unwrap_or(out_dir);
            let key = key.as_ref().map_or("", Key::as_str);
            text.push_str(&format!("{key} {}\0", dir.display()));
        }
        let key = Key(Sha256::of(text.as_bytes()));
        match places.get(unit).and_then(Option::as_ref) {
            Some(Place::Member(home)) => {
                units[unit].out_dir = Some(member_dir(home, &key));
                units[unit].warnings = true;
            }
            Some(Place::Shared { deps_dir, id }) => {
                units[unit].out_dir = Some(shared_dir(deps_dir, id, &key));
            }
            Some(Place::Beside { home, deps_dir, id }) => {
                let alike = home.key.as_ref() == Some(&key);
                let dir = if alike { home.dir.clone() } else { shared_dir(deps_dir, id, &key) };
                units[unit].out_dir = Some(dir);
            }
            None => {}
        }
        keys[unit] = Some(key);
    }
    keys.into_iter().map(|key| key.unwrap_or_else(|| Key(Sha256::of(&[])))).collect()
}

/// A unit of a graph as [`places`] sees it.
#[derive(Clone, Copy, Debug)]
pub struct Placeable<'a> {
    /// It is built from the graph's root.
    pub is_root: bool,
    /// It has a directory of its own already: its source cannot change.
    pub fixed: bool,
    /// The directory of its package.
    pub root: &'a Path,
    pub name: &'a PackageName,
    pub version: &'a Version,
}

/// What decides where the units of a graph go besides the units.
#[derive(Clone, Copy, Debug)]
pub struct Placing<'a> {
    /// The top of the workspace, if the build is in one.
    pub workspace: Option<&'a Path>,
    /// The members of the workspace, or the package, by directory.
    pub members: &'a [(&'a Path, &'a PackageName)],
    pub target: Option<&'a TargetName>,
    pub profile: ProfileKind,
    /// The key of each member, by its directory, as it is built on its own.
    pub homes: &'a BTreeMap<PathBuf, Option<Key>>,
    /// For the build of a tool: where the build of the root of the command
    /// has each package, with its key, if that build is for the same machine
    /// and in no workspace.
    pub beside: Option<&'a BTreeMap<PackageName, (PathBuf, Key)>>,
    /// The build is of a tool, for the machine that builds.
    pub tool: bool,
    /// The profile's directory, which every member shares.
    pub shared_dir: &'a Path,
}

/// Where each unit whose directory depends on its key goes, by unit, for
/// [`place`]: in a workspace the units of the other members, and those of
/// the other packages whose source can change. In the build of a tool,
/// every unit whose source can change, the tool's included.
pub fn places(units: &[Option<Placeable<'_>>], placing: &Placing<'_>) -> Vec<Option<Place>> {
    let place = |unit: &Placeable<'_>| {
        if unit.fixed || (!placing.tool && (unit.is_root || placing.workspace.is_none())) {
            return None;
        }
        let deps_dir = placing.shared_dir.join(DEPENDENCIES_DIR);
        let id = package_id(unit.name, unit.version);
        let member = placing.members.iter().find(|(root, _)| *root == unit.root);
        if let (Some((root, name)), Some(top)) = (member, placing.workspace) {
            let target = if placing.tool { None } else { placing.target };
            let dir = layout::member_out_dir(top, target, placing.profile, name);
            let key = placing.homes.get(*root).cloned().flatten();
            return Some(Place::Member(Home { dir, key }));
        }
        // The tool itself keeps a directory of its own for its programs.
        let beside =
            placing.beside.filter(|_| !unit.is_root).and_then(|beside| beside.get(unit.name));
        Some(match beside {
            Some((dir, key)) => {
                let home = Home { dir: dir.clone(), key: Some(key.clone()) };
                Place::Beside { home, deps_dir, id }
            }
            None => Place::Shared { deps_dir, id },
        })
    };
    units.iter().map(|unit| unit.as_ref().and_then(place)).collect()
}

/// The order in which the keys of the members that `homes` holds can be
/// found, by their place there: each after the members it reaches, since
/// its key takes theirs. `homes` has, for each member's build on its own,
/// the member's directory and those of the members its build reaches. A
/// member that reaches one whose key cannot be found is left out.
pub fn home_order(homes: &[(&Path, Vec<&Path>)]) -> Vec<usize> {
    let mut found: BTreeSet<&Path> = BTreeSet::new();
    let mut order = Vec::new();
    let mut pending: Vec<usize> = (0..homes.len()).collect();
    while !pending.is_empty() {
        let ready = |at: &usize| {
            homes.get(*at).is_some_and(|(_, reached)| reached.iter().all(|dir| found.contains(dir)))
        };
        let (now, later): (Vec<usize>, Vec<usize>) = pending.into_iter().partition(ready);
        if now.is_empty() {
            break;
        }
        for at in now {
            if let Some((dir, _)) = homes.get(at) {
                found.insert(dir);
            }
            order.push(at);
        }
        pending = later;
    }
    order
}

fn shared_dir(deps_dir: &Path, id: &str, key: &Key) -> PathBuf {
    deps_dir.join(format!("{id}-{}", key.0.abbreviated(KEY_DIGITS)))
}

/// The units, each after its dependencies.
fn dependencies_first(units: &[Unit]) -> Vec<usize> {
    let mut order = Vec::new();
    let mut seen = vec![false; units.len()];
    for start in 0..units.len() {
        let mut stack = vec![(start, false)];
        while let Some((unit, expanded)) = stack.pop() {
            if expanded {
                order.push(unit);
                continue;
            }
            if seen.get(unit).copied().unwrap_or(true) {
                continue;
            }
            seen[unit] = true;
            stack.push((unit, true));
            let dependencies = units[unit].dependencies.iter().rev();
            stack.extend(dependencies.filter(|&&next| !seen[next]).map(|&next| (next, false)));
        }
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(name: &str, dependencies: &[usize]) -> Unit {
        Unit {
            name: Some(name.parse().unwrap()),
            dependencies: dependencies.to_vec(),
            ..Unit::default()
        }
    }

    fn home(dir: &str, key: Option<&Key>) -> Option<Place> {
        Some(Place::Member(Home { dir: PathBuf::from(dir), key: key.cloned() }))
    }

    /// `app` depends on `core`, which depends on `fmt`, a registry package
    /// with a directory of its own.
    fn app_core_fmt() -> (Vec<Unit>, Vec<String>) {
        let fmt =
            Unit { out_dir: Some("/w/build/dev/deps/fmt-10.2.1-1234".into()), ..unit("fmt", &[]) };
        let units = vec![unit("app", &[1]), unit("core", &[2]), fmt];
        let described =
            ["app 0.1.0 path /w/app", "core 0.1.0 path /w/core", "fmt 10.2.1 registry+x"];
        (units, described.map(str::to_owned).to_vec())
    }

    /// `core` as the root of its own build, with the same `fmt`.
    fn core_alone() -> (Vec<Unit>, Vec<String>) {
        let (units, described) = app_core_fmt();
        let units = vec![unit("core", &[1]), units[2].clone()];
        (units, described[1..].to_vec())
    }

    #[test]
    fn a_member_built_as_on_its_own_goes_to_its_own_directory() {
        let (mut alone, described) = core_alone();
        let own = place(
            &mut alone,
            &described,
            "gcc 13 -std=c++17",
            Path::new("/w/build/dev/core"),
            &[None, None],
        );
        let (mut units, described) = app_core_fmt();
        let homes = [None, home("/w/build/dev/core", Some(&own[0])), None];
        let keys = place(
            &mut units,
            &described,
            "gcc 13 -std=c++17",
            Path::new("/w/build/dev/app"),
            &homes,
        );
        assert_eq!(keys[1], own[0]);
        assert_eq!(units[1].out_dir.as_deref(), Some(Path::new("/w/build/dev/core")));
        assert!(units[1].warnings, "a member is the user's code");
        assert_eq!(units[0].out_dir, None, "the root stays where the plan puts it");
        assert!(!units[2].warnings);
    }

    #[test]
    fn a_member_built_otherwise_goes_to_a_directory_of_that_configuration() {
        let (mut alone, described) = core_alone();
        let own = place(
            &mut alone,
            &described,
            "gcc 13 -std=c++17",
            Path::new("/w/build/dev/core"),
            &[None, None],
        );
        let at = |units: &[Unit]| units[1].out_dir.clone().unwrap();

        let (mut units, described) = app_core_fmt();
        let homes = [None, home("/w/build/dev/core", Some(&own[0])), None];
        place(&mut units, &described, "gcc 13 -std=c++20", Path::new("/w/build/dev/app"), &homes);
        let other_standard = at(&units);
        assert_eq!(other_standard.parent(), Some(Path::new("/w/build/dev/core")));
        let name = other_standard.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("as-") && name.len() == 3 + KEY_DIGITS, "{name}");

        let (mut units, mut described) = app_core_fmt();
        described[1].push_str(" features=fast");
        place(&mut units, &described, "gcc 13 -std=c++17", Path::new("/w/build/dev/app"), &homes);
        assert_ne!(at(&units), other_standard);
        assert_ne!(at(&units), Path::new("/w/build/dev/core"));

        let (mut units, described) = app_core_fmt();
        units[2].out_dir = Some("/w/build/dev/deps/fmt-10.2.1-5678".into());
        place(&mut units, &described, "gcc 13 -std=c++17", Path::new("/w/build/dev/app"), &homes);
        assert_ne!(at(&units), Path::new("/w/build/dev/core"), "a dependency built otherwise");

        let (mut units, described) = app_core_fmt();
        let unknown = [None, home("/w/build/dev/core", None), None];
        place(&mut units, &described, "gcc 13 -std=c++17", Path::new("/w/build/dev/app"), &unknown);
        assert_ne!(at(&units), Path::new("/w/build/dev/core"), "without a known key");
    }

    #[test]
    fn a_path_dependency_that_is_no_member_is_shared_by_its_configuration() {
        let shared = || {
            Some(Place::Shared {
                deps_dir: "/w/build/dev/deps".into(),
                id: "zlib-1.3.1".to_owned(),
            })
        };
        let (mut alone, mut described) = core_alone();
        alone[1].out_dir = None;
        described[1] = "zlib 1.3.1 path /zlib features=".to_owned();
        let own =
            place(&mut alone, &described, "c", Path::new("/w/build/dev/core"), &[None, shared()]);
        let zlib = alone[1].out_dir.clone().unwrap();
        assert_eq!(zlib.parent(), Some(Path::new("/w/build/dev/deps")));
        assert!(zlib.file_name().unwrap().to_string_lossy().starts_with("zlib-1.3.1-"));
        assert!(!alone[1].warnings, "it is no member");

        let (mut units, mut described) = app_core_fmt();
        units[2].out_dir = None;
        described[2] = "zlib 1.3.1 path /zlib features=".to_owned();
        let places = [None, home("/w/build/dev/core", Some(&own[0])), shared()];
        place(&mut units, &described, "c", Path::new("/w/build/dev/app"), &places);
        assert_eq!(units[2].out_dir.as_ref(), Some(&zlib));
        assert_eq!(units[1].out_dir.as_deref(), Some(Path::new("/w/build/dev/core")));

        let (mut units, described) = app_core_fmt();
        units[2].out_dir = None;
        let places = [None, home("/w/build/dev/core", Some(&own[0])), None];
        place(&mut units, &described, "c", Path::new("/w/build/dev/app"), &places);
        assert_ne!(
            units[1].out_dir.as_deref(),
            Some(Path::new("/w/build/dev/core")),
            "what it depends on is in the directory of another member"
        );
    }

    #[test]
    fn a_package_beside_another_build_shares_its_directory_only_where_built_alike() {
        let (mut main, described) = core_alone();
        main[1].out_dir = None;
        let keys = place(&mut main, &described, "c", Path::new("/p/build/dev"), &[None, None]);
        let beside = |key: &Key| {
            Some(Place::Beside {
                home: Home { dir: "/p/build/dev".into(), key: Some(key.clone()) },
                deps_dir: "/p/build/dev/deps".into(),
                id: "fmt-10.2.1".to_owned(),
            })
        };
        let (mut tool, described) = core_alone();
        tool[1].out_dir = None;
        let places = [None, beside(&keys[1])];
        place(&mut tool, &described, "c", Path::new("/p/build/dev/deps/x"), &places);
        assert_eq!(tool[1].out_dir.as_deref(), Some(Path::new("/p/build/dev")));
        assert!(!tool[1].warnings);

        let (mut tool, described) = core_alone();
        tool[1].out_dir = None;
        place(&mut tool, &described, "other compiler", Path::new("/p/build/dev/deps/x"), &places);
        let dir = tool[1].out_dir.clone().unwrap();
        assert_eq!(dir.parent(), Some(Path::new("/p/build/dev/deps")));
        assert!(dir.file_name().unwrap().to_string_lossy().starts_with("fmt-10.2.1-"));
    }

    #[test]
    fn keys_follow_the_dependencies_whatever_the_order_of_the_units() {
        let (mut units, described) = app_core_fmt();
        let keys = place(&mut units, &described, "c", Path::new("/o"), &[None, None, None]);
        let mut reversed = vec![units[2].clone(), unit("core", &[0]), unit("app", &[1])];
        let described_reversed: Vec<String> = described.iter().rev().cloned().collect();
        let reversed_keys =
            place(&mut reversed, &described_reversed, "c", Path::new("/o"), &[None, None, None]);
        assert_eq!(keys[1], reversed_keys[1]);
        assert_eq!(keys[0], reversed_keys[2]);
        assert_eq!(dependencies_first(&reversed), [0, 1, 2]);
        assert_eq!(dependencies_first(&units), [2, 1, 0]);
    }

    fn key(text: &str) -> Key {
        Key(Sha256::of(text.as_bytes()))
    }

    struct Graph {
        names: Vec<PackageName>,
        roots: Vec<PathBuf>,
        version: Version,
    }

    impl Graph {
        /// `app` in a workspace in /w with the member `core`, and `zlib`, a
        /// path dependency, and `fmt`, which has a directory of its own.
        fn new() -> Self {
            let names = ["app", "core", "zlib", "fmt"].map(|name| name.parse().unwrap()).to_vec();
            let roots = ["/w/app", "/w/core", "/z", "/home/fmt"].map(PathBuf::from).to_vec();
            Self { names, roots, version: "1.0.0".parse().unwrap() }
        }

        fn units(&self) -> Vec<Option<Placeable<'_>>> {
            (0..self.names.len())
                .map(|at| {
                    Some(Placeable {
                        is_root: at == 0,
                        fixed: at == 3,
                        root: &self.roots[at],
                        name: &self.names[at],
                        version: &self.version,
                    })
                })
                .collect()
        }
    }

    fn shown(places: &[Option<Place>]) -> Vec<String> {
        let home = |home: &Home| {
            format!("{} {:?}", home.dir.display(), home.key.as_ref().map(|key| &key.as_str()[..4]))
        };
        places
            .iter()
            .map(|place| match place {
                None => "-".to_owned(),
                Some(Place::Member(member)) => format!("member {}", home(member)),
                Some(Place::Shared { deps_dir, id }) => {
                    format!("shared {} {id}", deps_dir.display())
                }
                Some(Place::Beside { home: beside, deps_dir, id }) => {
                    format!("beside {} {} {id}", home(beside), deps_dir.display())
                }
            })
            .collect()
    }

    #[test]
    fn in_a_workspace_members_go_home_and_other_changing_packages_are_shared() {
        let graph = Graph::new();
        let (app, core) = (&graph.names[0], &graph.names[1]);
        let members = [(Path::new("/w/app"), app), (Path::new("/w/core"), core)];
        let core_key = key("core");
        let homes = BTreeMap::from([(PathBuf::from("/w/core"), Some(core_key.clone()))]);
        let placing = Placing {
            workspace: Some(Path::new("/w")),
            members: &members,
            target: None,
            profile: ProfileKind::Dev,
            homes: &homes,
            beside: None,
            tool: false,
            shared_dir: Path::new("/w/build/dev"),
        };
        let core_prefix = &core_key.as_str()[..4];
        assert_eq!(
            shown(&places(&graph.units(), &placing)),
            [
                "-".to_owned(),
                format!("member /w/build/dev/core Some({core_prefix:?})"),
                "shared /w/build/dev/deps zlib-1.0.0".to_owned(),
                "-".to_owned(),
            ]
        );
        let alone = Placing { workspace: None, ..placing };
        assert_eq!(shown(&places(&graph.units(), &alone)), ["-", "-", "-", "-"]);
    }

    #[test]
    fn a_tool_places_its_own_unit_and_reuses_what_the_build_has_beside_it() {
        let graph = Graph::new();
        let app = &graph.names[0];
        let members = [(Path::new("/w/app"), app)];
        let zlib_key = key("zlib");
        let beside = BTreeMap::from([(
            graph.names[2].clone(),
            ("/w/build/dev/deps/zlib-1".into(), zlib_key),
        )]);
        let homes = BTreeMap::new();
        let placing = Placing {
            workspace: None,
            members: &members,
            target: None,
            profile: ProfileKind::Release,
            homes: &homes,
            beside: Some(&beside),
            tool: true,
            shared_dir: Path::new("/w/build/release"),
        };
        let shown = shown(&places(&graph.units(), &placing));
        assert_eq!(shown[0], "shared /w/build/release/deps app-1.0.0");
        assert_eq!(shown[1], "shared /w/build/release/deps core-1.0.0");
        assert!(shown[2].starts_with("beside /w/build/dev/deps/zlib-1 Some("), "{}", shown[2]);
        assert!(shown[2].ends_with(" /w/build/release/deps zlib-1.0.0"), "{}", shown[2]);
        assert_eq!(shown[3], "-");
    }

    #[test]
    fn members_are_found_after_the_members_they_reach() {
        let (a, b, c, d) = (Path::new("/a"), Path::new("/b"), Path::new("/c"), Path::new("/d"));
        let homes = [(a, vec![b, c]), (b, vec![c]), (c, vec![]), (d, vec![Path::new("/gone")])];
        assert_eq!(home_order(&homes), [2, 1, 0]);
        assert_eq!(home_order(&[(a, vec![]), (b, vec![])]), [0, 1]);
        assert!(home_order(&[]).is_empty());
    }
}
