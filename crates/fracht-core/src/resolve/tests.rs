use std::collections::{BTreeMap, BTreeSet};

use proptest::prelude::*;

use super::*;

const ROOT: &str = "myapp";

#[derive(Clone, Debug, Default)]
struct Registry {
    packages: BTreeMap<PackageName, Vec<Candidate>>,
    unreachable: Option<PackageName>,
}

impl Registry {
    fn with(self, name: &str, version: &str, dependencies: &[(&str, &str)]) -> Self {
        self.with_std(name, version, CxxStd::Cxx11, dependencies)
    }

    fn with_std(
        mut self,
        name: &str,
        version: &str,
        cxx_std: CxxStd,
        dependencies: &[(&str, &str)],
    ) -> Self {
        self.packages.entry(name.parse().unwrap()).or_default().push(Candidate {
            version: version.parse().unwrap(),
            cxx_std: Some(cxx_std),
            dependencies: requirements(dependencies),
            yanked: false,
        });
        self
    }

    fn yank(mut self, name: &str, version: &str) -> Self {
        let version: Version = version.parse().unwrap();
        let candidates = self.packages.get_mut(&name.parse::<PackageName>().unwrap()).unwrap();
        candidates.iter_mut().find(|candidate| candidate.version == version).unwrap().yanked = true;
        self
    }

    fn unreachable(mut self, name: &str) -> Self {
        self.unreachable = Some(name.parse().unwrap());
        self
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("connection refused")]
struct Unreachable;

impl PackageSource for Registry {
    type Error = Unreachable;

    fn candidates(&self, name: &PackageName) -> Result<Vec<Candidate>, Unreachable> {
        if self.unreachable.as_ref() == Some(name) {
            return Err(Unreachable);
        }
        Ok(self.packages.get(name).cloned().unwrap_or_default())
    }
}

#[derive(Clone, Debug)]
struct Project {
    cxx_std: Option<CxxStd>,
    dependencies: Vec<(PackageName, VersionReq)>,
    locked: BTreeMap<PackageName, Version>,
}

fn project(dependencies: &[(&str, &str)]) -> Project {
    Project {
        cxx_std: Some(CxxStd::Cxx17),
        dependencies: requirements(dependencies),
        locked: BTreeMap::new(),
    }
}

fn requirements(dependencies: &[(&str, &str)]) -> Vec<(PackageName, VersionReq)> {
    dependencies.iter().map(|(name, req)| (name.parse().unwrap(), req.parse().unwrap())).collect()
}

impl Project {
    fn std(mut self, cxx_std: CxxStd) -> Self {
        self.cxx_std = Some(cxx_std);
        self
    }

    fn locked(mut self, name: &str, version: &str) -> Self {
        self.locked.insert(name.parse().unwrap(), version.parse().unwrap());
        self
    }

    fn resolve(&self, registry: &Registry) -> Result<Resolution, ResolveError<Unreachable>> {
        resolve(
            &Request {
                root: &ROOT.parse().unwrap(),
                root_version: &Version::new(0, 1, 0),
                cxx_std: self.cxx_std,
                dependencies: &self.dependencies,
                locked: &self.locked,
            },
            registry,
        )
    }

    /// The selection as `name version` pairs, or the explanation of why there is none.
    fn outcome(&self, registry: &Registry) -> Result<String, String> {
        match self.resolve(registry) {
            Ok(resolution) => Ok(resolution
                .packages
                .iter()
                .map(|(name, version)| format!("{name} {version}"))
                .collect::<Vec<_>>()
                .join(", ")),
            Err(ResolveError::NoSolution { explanation }) => Err(explanation),
            Err(other) => panic!("unexpected error: {other}"),
        }
    }

    fn explanation(&self, registry: &Registry) -> String {
        let explanation = self.outcome(registry).unwrap_err();
        println!("{explanation}\n");
        explanation
    }
}

fn fmt_releases() -> Registry {
    Registry::default()
        .with("fmt", "9.0.0", &[])
        .with("fmt", "9.1.0", &[])
        .with("fmt", "10.0.0", &[])
        .with_std("fmt", "11.0.0", CxxStd::Cxx20, &[])
}

#[test]
fn selects_one_version_per_package() {
    let diamond = fmt_releases().with("spdlog", "1.0.0", &[("fmt", ">=9, <11")]).with(
        "cli",
        "1.0.0",
        &[("fmt", "^9")],
    );
    let cases = [
        ("no dependencies", Registry::default(), project(&[]), ""),
        (
            "a chain is followed to its end",
            Registry::default()
                .with("a", "1.0.0", &[("b", "^2")])
                .with("b", "2.0.0", &[("c", "*")])
                .with("b", "2.1.0", &[("c", "*")])
                .with("c", "0.3.0", &[]),
            project(&[("a", "^1")]),
            "a 1.0.0, b 2.1.0, c 0.3.0",
        ),
        ("the newest match wins", fmt_releases(), project(&[("fmt", "^9")]), "fmt 9.1.0"),
        (
            "a diamond agrees on the newest version both sides accept",
            diamond.clone(),
            project(&[("spdlog", "^1"), ("cli", "^1")]),
            "cli 1.0.0, fmt 9.1.0, spdlog 1.0.0",
        ),
        (
            "an older release is taken when the newest cannot share a dependency",
            diamond.with("spdlog", "1.1.0", &[("fmt", "^10")]),
            project(&[("spdlog", "^1"), ("cli", "^1")]),
            "cli 1.0.0, fmt 9.1.0, spdlog 1.0.0",
        ),
        (
            "packages may depend on each other",
            Registry::default().with("a", "1.0.0", &[("b", "^1")]).with(
                "b",
                "1.0.0",
                &[("a", "^1")],
            ),
            project(&[("a", "*")]),
            "a 1.0.0, b 1.0.0",
        ),
        (
            "a dependency on the project itself adds nothing",
            Registry::default().with("a", "1.0.0", &[(ROOT, "<1")]),
            project(&[("a", "*")]),
            "a 1.0.0",
        ),
        (
            "a version that rules itself out is skipped",
            Registry::default().with("a", "1.0.0", &[]).with("a", "1.1.0", &[("a", "^2")]),
            project(&[("a", "^1")]),
            "a 1.0.0",
        ),
        (
            "two requirements on one package must both hold",
            fmt_releases().with("a", "1.0.0", &[("fmt", ">=9"), ("fmt", "<10")]),
            project(&[("a", "^1")]),
            "a 1.0.0, fmt 9.1.0",
        ),
    ];

    for (case, registry, project, expected) in cases {
        assert_eq!(project.outcome(&registry).as_deref(), Ok(expected), "{case}");
    }
}

#[test]
fn locked_versions_are_kept_while_they_satisfy() {
    let cases = [
        ("kept although a newer one exists", project(&[("fmt", "^9")]), "9.0.0", "fmt 9.0.0"),
        (
            "dropped when the requirement moved on",
            project(&[("fmt", "^10")]),
            "9.0.0",
            "fmt 10.0.0",
        ),
        ("dropped when it is no longer published", project(&[("fmt", "^9")]), "9.0.5", "fmt 9.1.0"),
    ];

    for (case, project, locked, expected) in cases {
        let project = project.locked("fmt", locked);
        assert_eq!(project.outcome(&fmt_releases()).as_deref(), Ok(expected), "{case}");
    }
}

#[test]
fn locked_version_of_a_transitive_dependency_is_kept() {
    let registry = fmt_releases().with("spdlog", "1.0.0", &[("fmt", ">=9")]);
    let project = project(&[("spdlog", "^1")]).locked("fmt", "9.0.0");

    assert_eq!(project.outcome(&registry).as_deref(), Ok("fmt 9.0.0, spdlog 1.0.0"));
}

#[test]
fn yanked_versions_are_only_chosen_from_the_lockfile() {
    let registry = fmt_releases().yank("fmt", "9.1.0");
    let cases = [
        ("skipped", project(&[("fmt", "^9")]), Ok("fmt 9.0.0")),
        ("kept when locked", project(&[("fmt", "^9")]).locked("fmt", "9.1.0"), Ok("fmt 9.1.0")),
        (
            "not revived by locking a different version",
            project(&[("fmt", "^9")]).locked("fmt", "10.0.0"),
            Ok("fmt 9.0.0"),
        ),
        (
            "never the answer to a requirement only it matches",
            project(&[("fmt", "^9.1")]),
            Err("Because myapp depends on fmt ^9.1 and fmt 9.1.0 was yanked, \
                 the dependencies of myapp cannot be satisfied."),
        ),
    ];

    for (case, project, expected) in cases {
        assert_eq!(
            project.outcome(&registry),
            expected.map(str::to_owned).map_err(str::to_owned),
            "{case}"
        );
    }
}

#[test]
fn pre_releases_match_only_requirements_that_name_one() {
    let registry = Registry::default()
        .with("fmt", "1.0.0", &[])
        .with("fmt", "2.0.0-rc.1", &[])
        .with("fmt", "2.0.0-rc.2", &[]);
    let cases = [
        ("*", Ok("fmt 1.0.0")),
        (">=1", Ok("fmt 1.0.0")),
        (">=2.0.0-rc.1", Ok("fmt 2.0.0-rc.2")),
        ("=2.0.0-rc.1", Ok("fmt 2.0.0-rc.1")),
        (
            "^2",
            Err("Because myapp depends on fmt ^2 and fmt has no matching version \
                 (available: 1.0.0, 2.0.0-rc.1, 2.0.0-rc.2; \
                 a pre-release only matches a requirement that names one), \
                 the dependencies of myapp cannot be satisfied."),
        ),
    ];

    for (requirement, expected) in cases {
        let outcome = project(&[("fmt", requirement)]).outcome(&registry);
        assert_eq!(outcome, expected.map(str::to_owned).map_err(str::to_owned), "{requirement}");
    }
}

#[test]
fn versions_needing_a_newer_standard_are_passed_over_silently() {
    let cases = [
        (CxxStd::Cxx98, None),
        (CxxStd::Cxx11, Some("fmt 10.0.0")),
        (CxxStd::Cxx17, Some("fmt 10.0.0")),
        (CxxStd::Cxx20, Some("fmt 11.0.0")),
        (CxxStd::Cxx23, Some("fmt 11.0.0")),
    ];

    for (standard, expected) in cases {
        let outcome = project(&[("fmt", ">=10")]).std(standard).outcome(&fmt_releases());
        assert_eq!(outcome.ok().as_deref(), expected, "{standard}");
    }
}

#[test]
fn project_without_a_standard_takes_any_and_a_c_library_fits_any() {
    let mut no_standard = project(&[("fmt", ">=10")]);
    no_standard.cxx_std = None;
    assert_eq!(no_standard.outcome(&fmt_releases()).as_deref(), Ok("fmt 11.0.0"));

    let mut registry = Registry::default().with_std("zlib", "1.0.0", CxxStd::Cxx98, &[]);
    registry.packages.values_mut().flatten().for_each(|candidate| candidate.cxx_std = None);
    let c98 = project(&[("zlib", "^1")]).std(CxxStd::Cxx98);
    assert_eq!(c98.outcome(&registry).as_deref(), Ok("zlib 1.0.0"));
    assert!(fits(None, Some(CxxStd::Cxx98)) && fits(Some(CxxStd::Cxx26), None));
    assert!(!fits(Some(CxxStd::Cxx17), Some(CxxStd::Cxx11)));
}

#[test]
fn explains_a_standard_that_is_too_old() {
    let explanation = project(&[("fmt", "^11")]).explanation(&fmt_releases());

    assert_eq!(
        explanation,
        "Because myapp depends on fmt ^11 and fmt 11.0.0 requires C++20, \
         but the project is set to C++17, the dependencies of myapp cannot be satisfied."
    );
}

#[test]
fn explains_a_standard_that_is_too_old_for_a_transitive_dependency() {
    let registry = fmt_releases()
        .with_std("fmt", "11.1.0", CxxStd::Cxx20, &[])
        .with_std("fmt", "12.0.0", CxxStd::Cxx23, &[])
        .with("spdlog", "2.0.0", &[("fmt", ">=11")]);

    let explanation = project(&[("spdlog", "^2")]).explanation(&registry);

    assert!(explanation.contains("spdlog 2.0.0 depends on fmt >=11"), "{explanation}");
    assert!(
        explanation.contains(
            "fmt 11.0.0 and 11.1.0 require C++20 and fmt 12.0.0 requires C++23, \
             but the project is set to C++17"
        ),
        "{explanation}"
    );
    assert!(explanation.contains("myapp depends on spdlog ^2"), "{explanation}");
}

#[test]
fn mentions_passed_over_versions_next_to_a_conflict_among_the_rest() {
    let registry = fmt_releases().with("spdlog", "1.0.0", &[("fmt", "^9")]);

    let explanation = project(&[("fmt", ">=10"), ("spdlog", "*")]).explanation(&registry);

    assert_eq!(
        explanation,
        "Because spdlog 1.0.0 depends on fmt ^9 and myapp depends on fmt >=10, \
         spdlog 1.0.0 cannot be used.\n\
         And because myapp depends on any version of spdlog, \
         the dependencies of myapp cannot be satisfied.\n\
         \n\
         Not considered: fmt 11.0.0 requires C++20, but the project is set to C++17."
    );
}

#[test]
fn explains_a_diamond_conflict() {
    let registry = fmt_releases().with("spdlog", "1.0.0", &[("fmt", "^9")]).with(
        "cli",
        "1.0.0",
        &[("fmt", "^10")],
    );

    let explanation = project(&[("spdlog", "^1"), ("cli", "^1")]).explanation(&registry);

    for phrase in [
        "spdlog 1.0.0 depends on fmt ^9",
        "cli 1.0.0 depends on fmt ^10",
        "myapp depends on cli ^1 and spdlog ^1",
        "the dependencies of myapp cannot be satisfied.",
    ] {
        assert!(explanation.contains(phrase), "`{phrase}` is missing from:\n{explanation}");
    }
    assert!(explanation.starts_with("Because "), "{explanation}");
}

#[test]
fn explains_a_conflict_across_several_releases() {
    let mut registry = fmt_releases().with("cli", "1.0.0", &[("fmt", "^10")]);
    for patch in 0..6 {
        registry = registry.with("spdlog", &format!("1.{patch}.0"), &[("fmt", "^9")]);
    }

    let explanation = project(&[("spdlog", "^1"), ("cli", "^1")]).explanation(&registry);

    assert!(explanation.contains("spdlog 1.0.0 to 1.5.0 depend on fmt ^9"), "{explanation}");
}

#[test]
fn explains_an_unknown_package() {
    let registry = Registry::default().with("spdlog", "1.0.0", &[("fmtt", "^9")]);
    let cases = [
        (
            project(&[("zlib", "^1")]),
            "Because myapp depends on zlib ^1 and zlib was not found in any source, \
             the dependencies of myapp cannot be satisfied.",
        ),
        (
            project(&[("spdlog", "*")]),
            "Because spdlog 1.0.0 depends on fmtt ^9 and fmtt was not found in any source, \
             spdlog 1.0.0 cannot be used.\n\
             And because myapp depends on any version of spdlog, \
             the dependencies of myapp cannot be satisfied.",
        ),
    ];

    for (project, expected) in cases {
        assert_eq!(project.explanation(&registry), expected);
    }
}

#[test]
fn explains_a_requirement_nothing_matches() {
    let explanation = project(&[("fmt", "^12")]).std(CxxStd::Cxx20).explanation(&fmt_releases());

    assert_eq!(
        explanation,
        "Because myapp depends on fmt ^12 and fmt has no matching version \
         (available: 9.0.0, 9.1.0, 10.0.0, 11.0.0), \
         the dependencies of myapp cannot be satisfied."
    );
}

#[test]
fn explanation_does_not_depend_on_the_order_of_the_source() {
    let registry = fmt_releases()
        .with("spdlog", "1.0.0", &[("fmt", "^9")])
        .with("spdlog", "1.1.0", &[("fmt", "^9"), ("cli", "*")])
        .with("cli", "1.0.0", &[("fmt", "^10")])
        .with("cli", "1.1.0", &[("fmt", "^11")]);
    let mut reversed = registry.clone();
    reversed.packages.values_mut().for_each(|candidates| candidates.reverse());
    let project = project(&[("cli", "^1"), ("spdlog", "^1")]);

    let explanation = project.explanation(&registry);

    assert_eq!(project.explanation(&registry), explanation);
    assert_eq!(project.explanation(&reversed), explanation);
}

#[test]
fn source_failures_are_passed_on() {
    let registry = fmt_releases().with("spdlog", "1.0.0", &[("fmt", "^9")]).unreachable("fmt");

    let error = project(&[("spdlog", "^1")]).resolve(&registry).unwrap_err();

    assert_eq!(
        error,
        ResolveError::Source { package: "fmt".parse().unwrap(), source: Unreachable }
    );
    assert_eq!(error.to_string(), "cannot look up the versions of `fmt`: connection refused");
}

const NAMES: [&str; 4] = ["a", "b", "c", "d"];
const VERSIONS: [&str; 5] = ["1.0.0", "1.1.0", "2.0.0-rc.1", "2.0.0", "3.0.0"];
const REQUIREMENTS: [&str; 12] =
    ["*", "*", ">=1", "<3", "^1", "^2", "~1.0", "=1.1.0", "<2", ">=1.1, <3", ">=2.0.0-rc.1", ">2"];
const PROJECT_STANDARDS: [Option<CxxStd>; 4] =
    [Some(CxxStd::Cxx11), Some(CxxStd::Cxx17), Some(CxxStd::Cxx20), None];
const RELEASE_STANDARDS: [Option<CxxStd>; 6] = [
    Some(CxxStd::Cxx98),
    Some(CxxStd::Cxx11),
    Some(CxxStd::Cxx11),
    Some(CxxStd::Cxx17),
    Some(CxxStd::Cxx20),
    None,
];

fn any_dependencies(
    count: std::ops::RangeInclusive<usize>,
) -> impl Strategy<Value = Vec<(PackageName, VersionReq)>> {
    let dependency = (prop::sample::select(&NAMES), prop::sample::select(&REQUIREMENTS))
        .prop_map(|(name, requirement)| (name.parse().unwrap(), requirement.parse().unwrap()));
    prop::collection::vec(dependency, count)
}

fn any_registry() -> impl Strategy<Value = Registry> {
    let release = (
        prop::sample::select(&RELEASE_STANDARDS),
        prop::bool::weighted(0.1),
        any_dependencies(0..=2),
    );
    let releases = prop::collection::vec(prop::option::weighted(0.8, release), VERSIONS.len());
    prop::collection::vec(releases, NAMES.len()).prop_map(|packages| {
        let mut registry = Registry::default();
        for (name, releases) in NAMES.iter().zip(packages) {
            for (version, release) in VERSIONS.iter().zip(releases) {
                let Some((cxx_std, yanked, dependencies)) = release else { continue };
                registry.packages.entry(name.parse().unwrap()).or_default().push(Candidate {
                    version: version.parse().unwrap(),
                    cxx_std,
                    dependencies,
                    yanked,
                });
            }
        }
        registry
    })
}

fn any_project() -> impl Strategy<Value = Project> {
    let locked = prop::collection::btree_map(
        prop::sample::select(&NAMES).prop_map(|name| name.parse().unwrap()),
        prop::sample::select(&VERSIONS).prop_map(|version| version.parse().unwrap()),
        0..=2,
    );
    (prop::sample::select(&PROJECT_STANDARDS), any_dependencies(1..=3), locked)
        .prop_map(|(cxx_std, dependencies, locked)| Project { cxx_std, dependencies, locked })
}

type Selection = BTreeMap<PackageName, Version>;

fn meets(selection: &Selection, dependencies: &[(PackageName, VersionReq)]) -> bool {
    dependencies.iter().all(|(name, requirement)| {
        selection.get(name).is_some_and(|version| requirement.matches(version))
    })
}

fn is_valid(selection: &Selection, project: &Project, registry: &Registry) -> bool {
    meets(selection, &project.dependencies)
        && selection.iter().all(|(name, version)| {
            registry.packages.get(name).into_iter().flatten().any(|candidate| {
                candidate.version == *version
                    && fits(candidate.cxx_std, project.cxx_std)
                    && (!candidate.yanked || project.locked.get(name) == Some(version))
                    && meets(selection, &candidate.dependencies)
            })
        })
}

fn needed(selection: &Selection, project: &Project, registry: &Registry) -> BTreeSet<PackageName> {
    let mut needed = BTreeSet::new();
    let mut queue: Vec<PackageName> =
        project.dependencies.iter().map(|(name, _)| name.clone()).collect();
    while let Some(name) = queue.pop() {
        let chosen = registry
            .packages
            .get(&name)
            .into_iter()
            .flatten()
            .find(|candidate| selection.get(&name) == Some(&candidate.version));
        if let Some(candidate) = chosen
            && needed.insert(name)
        {
            queue.extend(candidate.dependencies.iter().map(|(name, _)| name.clone()));
        }
    }
    needed
}

fn some_valid_selection_exists(project: &Project, registry: &Registry) -> bool {
    fn search(
        remaining: &[&str],
        selection: &mut Selection,
        project: &Project,
        registry: &Registry,
    ) -> bool {
        let Some((first, rest)) = remaining.split_first() else {
            return is_valid(selection, project, registry);
        };
        let name: PackageName = first.parse().unwrap();
        if search(rest, selection, project, registry) {
            return true;
        }
        for candidate in registry.packages.get(&name).into_iter().flatten() {
            selection.insert(name.clone(), candidate.version.clone());
            if search(rest, selection, project, registry) {
                return true;
            }
        }
        selection.remove(&name);
        false
    }
    search(&NAMES, &mut Selection::new(), project, registry)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1500))]

    #[test]
    fn agrees_with_exhaustive_search(registry in any_registry(), project in any_project()) {
        let solvable = some_valid_selection_exists(&project, &registry);

        match project.resolve(&registry) {
            Ok(resolution) => {
                prop_assert!(solvable, "resolved although nothing fits: {resolution:?}");
                prop_assert!(is_valid(&resolution.packages, &project, &registry), "{resolution:?}");
                let listed: BTreeSet<PackageName> = resolution.packages.keys().cloned().collect();
                prop_assert_eq!(listed, needed(&resolution.packages, &project, &registry));
            }
            Err(ResolveError::NoSolution { explanation }) => {
                prop_assert!(!solvable, "gave up although a selection exists:\n{explanation}");
                prop_assert!(explanation.starts_with("Because "), "{explanation}");
                prop_assert!(explanation.contains(ROOT), "{explanation}");
                for fallback in ["left to try", "being built", "no version of"] {
                    prop_assert!(!explanation.contains(fallback), "{explanation}");
                }
            }
            Err(other) => prop_assert!(false, "unexpected error: {other}"),
        }
    }

    #[test]
    fn outcome_does_not_depend_on_the_order_of_the_source(
        registry in any_registry(),
        project in any_project(),
    ) {
        let mut reversed = registry.clone();
        reversed.packages.values_mut().for_each(|candidates| candidates.reverse());

        let outcome = project.resolve(&registry);

        prop_assert_eq!(&project.resolve(&registry), &outcome);
        prop_assert_eq!(&project.resolve(&reversed), &outcome);
    }
}
