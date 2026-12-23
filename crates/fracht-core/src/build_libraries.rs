//! Which packages of a build are shared libraries, decided once for the
//! build from `[libraries]` of the root package, or in a workspace of its
//! top, and `library` under `[package]` of each package.

use std::collections::{BTreeMap, BTreeSet};

use crate::libraries::{self, Decision, LibrariesError, LibrariesTable, LibraryKind, Soversion};
use crate::manifest::{Profile, ProfileKind};
use crate::name::PackageName;
use crate::plan::{self, Unit};
use crate::target::Os;
use crate::version::Version;

/// A package of the graph of a build, as the decisions see it.
#[derive(Clone, Copy, Debug)]
pub struct Candidate<'a> {
    pub name: &'a PackageName,
    pub version: &'a Version,
    /// Its own `library` under `[package]`.
    pub own: Option<LibraryKind>,
    /// It comes with fracht.
    pub builtin: bool,
    pub may_have_code: bool,
    /// The build or the tests reach it.
    pub reached: bool,
}

/// The decisions for the packages of one graph.
pub struct Libraries {
    root: Option<PackageName>,
    table: LibrariesTable,
    /// By package, for every package that the build or the tests reach.
    decisions: BTreeMap<PackageName, Decision>,
    /// Of every package of the graph.
    versions: BTreeMap<PackageName, Version>,
    /// Whether some package decided shared may have code to build.
    shared_code: bool,
}

impl Libraries {
    /// `table` is the one `[libraries]` that counts; `packages` are the
    /// graph's, its root first.
    pub fn new(table: LibrariesTable, packages: &[Candidate<'_>]) -> Self {
        let mut decisions = BTreeMap::new();
        let mut versions = BTreeMap::new();
        let mut shared_code = false;
        for package in packages {
            versions.insert(package.name.clone(), package.version.clone());
            if !package.reached {
                continue;
            }
            let decision = table.decide(package.name, package.own, package.builtin);
            shared_code |= decision.is_shared() && package.may_have_code;
            decisions.insert(package.name.clone(), decision);
        }
        let root = packages.first().map(|root| root.name.clone());
        Self { root, table, decisions, versions, shared_code }
    }

    /// How `name` is built, if it is a package of the build.
    pub fn decision(&self, name: &PackageName) -> Option<Decision> {
        self.decisions.get(name).copied()
    }

    /// Whether everything is compiled position-independent: part of the
    /// name of a dependency's build directory, so that a switch does not
    /// overwrite what the other setting built.
    pub fn position_independent(&self) -> bool {
        self.shared_code
    }

    /// The names of `[libraries]` that are no package of this graph.
    pub fn unused(&self) -> BTreeSet<PackageName> {
        let packages: BTreeSet<&PackageName> = self.decisions.keys().collect();
        self.table.unused(&packages).into_iter().cloned().collect()
    }

    /// Marks the units that are built as shared libraries. Returns the
    /// packages that `shared` names but that have no code of their own, so
    /// that they stay packages of headers, each once.
    pub fn mark(&self, units: &mut [Unit]) -> Vec<PackageName> {
        let mut headers_only = Vec::new();
        for unit in units.iter_mut() {
            let Some(name) = unit.name.clone() else { continue };
            let Some(decision) = self.decision(&name).filter(|decision| decision.is_shared())
            else {
                continue;
            };
            if !plan::has_code(unit) {
                let listed = decision.reason == libraries::Reason::Listed;
                if listed && !headers_only.contains(&name) {
                    headers_only.push(name);
                }
                continue;
            }
            let Some(version) = self.versions.get(&name) else { continue };
            unit.shared = Some(Soversion::of(version));
        }
        headers_only
    }

    /// Refuses what cannot be built of `units` once marked: a shared
    /// package with a profile that links the C++ runtime or everything
    /// statically, for a target other than Linux and macOS, or a static
    /// package whose code would be in two images of one program.
    /// `test_root` is the unit of the root as its tests use it.
    pub fn check(
        &self,
        units: &[Unit],
        test_root: usize,
        profile: (&Profile, ProfileKind),
        target: (&str, Option<Os>),
    ) -> Result<(), LibrariesError> {
        let shared: BTreeSet<&PackageName> = units
            .iter()
            .filter(|unit| unit.shared.is_some())
            .filter_map(|unit| unit.name.as_ref())
            .collect();
        let shared: Vec<(&PackageName, Decision)> =
            shared.into_iter().filter_map(|name| Some((name, self.decision(name)?))).collect();
        let (profile, kind) = profile;
        libraries::check_build(&self.table, &shared, profile.link, kind, target)?;

        let nodes = plan::library_nodes(units);
        let root = self.root.as_ref().map_or("", PackageName::as_str);
        if let Some(duplicate) = libraries::duplicated(&nodes, &[0]) {
            return Err(libraries::duplication_error(&self.table, &duplicate, root, false));
        }
        let mut tests = vec![test_root];
        tests.extend(units.get(test_root).iter().flat_map(|unit| unit.dev_dependencies.iter()));
        if let Some(duplicate) = libraries::duplicated(&nodes, &tests) {
            return Err(libraries::duplication_error(&self.table, &duplicate, root, true));
        }
        Ok(())
    }
}

/// The warning about a package that `shared` names but that has only headers.
pub fn headers_only_warning(name: &PackageName) -> String {
    format!(
        "package `{name}` is named in `shared` under [libraries], but it has no code \
         of its own, only headers, so it stays a package of headers\n  \
         remove it from `shared`; what its headers call is linked as its \
         dependencies are"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{LinkMode, Manifest};

    fn name(text: &str) -> PackageName {
        text.parse().unwrap()
    }

    fn table(text: &str) -> LibrariesTable {
        let manifest = format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n[libraries]\n{text}"
        );
        Manifest::parse(&manifest).unwrap().libraries.unwrap()
    }

    fn unit(package: &str, code: bool, dependencies: &[usize]) -> Unit {
        Unit {
            name: Some(name(package)),
            library_sources: if code { vec![format!("src/{package}.cpp")] } else { Vec::new() },
            dependencies: dependencies.to_vec(),
            ..Unit::default()
        }
    }

    struct Graph {
        names: Vec<PackageName>,
        version: Version,
    }

    impl Graph {
        fn of(names: &[&str]) -> Self {
            Self { names: names.iter().map(|text| name(text)).collect(), version: v("1.2.3") }
        }

        fn candidates(&self, reached: usize) -> Vec<Candidate<'_>> {
            let candidate = |(index, name)| Candidate {
                name,
                version: &self.version,
                own: None,
                builtin: false,
                may_have_code: true,
                reached: index < reached,
            };
            self.names.iter().enumerate().map(candidate).collect()
        }
    }

    fn v(text: &str) -> Version {
        text.parse().unwrap()
    }

    fn profile() -> Profile {
        let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n";
        Manifest::parse(manifest).unwrap().profile(ProfileKind::Dev)
    }

    #[test]
    fn packages_the_build_reaches_are_decided_and_the_others_are_unused() {
        let graph = Graph::of(&["app", "zlib", "tool"]);
        let libraries =
            Libraries::new(table("shared = [\"zlib\", \"tool\", \"gone\"]"), &graph.candidates(2));
        assert!(libraries.decision(&name("zlib")).unwrap().is_shared());
        assert!(!libraries.decision(&name("app")).unwrap().is_shared());
        assert_eq!(libraries.decision(&name("tool")), None);
        assert!(libraries.position_independent());
        assert_eq!(libraries.unused(), BTreeSet::from([name("gone"), name("tool")]));
        let none = Libraries::new(LibrariesTable::default(), &graph.candidates(2));
        assert!(!none.position_independent());
    }

    #[test]
    fn a_shared_package_with_code_gets_its_soversion_and_one_with_headers_only_is_named() {
        let graph = Graph::of(&["app", "zlib", "headers"]);
        let libraries =
            Libraries::new(table("shared = [\"zlib\", \"headers\"]"), &graph.candidates(3));
        let mut units = [
            unit("app", true, &[1, 2]),
            unit("zlib", true, &[]),
            unit("headers", false, &[]),
            unit("headers", false, &[]),
        ];
        assert_eq!(libraries.mark(&mut units), [name("headers")]);
        assert_eq!(units[1].shared, Some(Soversion::of(&v("1.2.3"))));
        assert_eq!(units[0].shared, None);
        assert_eq!(units[2].shared, None);
        assert_eq!(
            headers_only_warning(&name("headers")),
            "package `headers` is named in `shared` under [libraries], but it has no code of its \
             own, only headers, so it stays a package of headers\n  \
             remove it from `shared`; what its headers call is linked as its dependencies are"
        );
    }

    #[test]
    fn a_static_package_in_two_images_is_refused() {
        let graph = Graph::of(&["app", "a", "util"]);
        let libraries = Libraries::new(table("shared = [\"a\"]"), &graph.candidates(3));
        let mut units =
            [unit("app", true, &[1, 2]), unit("a", true, &[2]), unit("util", true, &[])];
        libraries.mark(&mut units);
        let error = libraries.check(
            &units,
            0,
            (&profile(), ProfileKind::Dev),
            ("x86_64-linux-gnu", Some(Os::Linux)),
        );
        assert!(
            matches!(error, Err(LibrariesError::Duplicated { ref package, .. }) if package == "util"),
            "{error:?}"
        );
        let mut apart = [unit("app", true, &[1]), unit("a", true, &[2]), unit("util", true, &[])];
        libraries.mark(&mut apart);
        assert_eq!(
            libraries.check(
                &apart,
                0,
                (&profile(), ProfileKind::Dev),
                ("x86_64-linux-gnu", Some(Os::Linux))
            ),
            Ok(())
        );
    }

    #[test]
    fn a_shared_package_is_refused_where_the_profile_or_the_target_cannot_have_one() {
        let graph = Graph::of(&["app", "a"]);
        let libraries = Libraries::new(table("shared = [\"a\"]"), &graph.candidates(2));
        let mut units = [unit("app", true, &[1]), unit("a", true, &[])];
        libraries.mark(&mut units);
        let windows = libraries.check(
            &units,
            0,
            (&profile(), ProfileKind::Dev),
            ("x86_64-w64-mingw32", Some(Os::Windows)),
        );
        assert!(matches!(windows, Err(LibrariesError::Unsupported { .. })), "{windows:?}");
        let mut fully_static = profile();
        fully_static.link = LinkMode::Static;
        let linux = ("x86_64-linux-gnu", Some(Os::Linux));
        let error = libraries.check(&units, 0, (&fully_static, ProfileKind::Release), linux);
        assert!(matches!(error, Err(LibrariesError::FullyStatic { .. })), "{error:?}");
    }
}
