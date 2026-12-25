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
            build_dependencies: Vec::new(),
            features: Features::default(),
            yanked: false,
        });
        self
    }

    /// Adds a release with `[features]` and dependencies as written in a manifest.
    fn with_features(
        mut self,
        name: &str,
        version: &str,
        features: &str,
        dependencies: &str,
    ) -> Self {
        let manifest = crate::manifest::testing::parse_with(&format!(
            "[features]\n{features}\n[dependencies]\n{dependencies}\n"
        ))
        .unwrap();
        self.packages.entry(name.parse().unwrap()).or_default().push(Candidate {
            version: version.parse().unwrap(),
            cxx_std: None,
            dependencies: manifest.requirements(crate::manifest::DependencyKind::Normal),
            build_dependencies: Vec::new(),
            features: manifest.features,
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
    dependencies: Vec<Requirement>,
    features: Features,
    locked: BTreeMap<PackageName, Version>,
    overrides: BTreeMap<PackageName, VersionReq>,
    patched: BTreeMap<PackageName, VersionReq>,
}

fn project(dependencies: &[(&str, &str)]) -> Project {
    Project {
        cxx_std: Some(CxxStd::Cxx17),
        dependencies: requirements(dependencies),
        features: Features::default(),
        locked: BTreeMap::new(),
        overrides: BTreeMap::new(),
        patched: BTreeMap::new(),
    }
}

fn requirements(dependencies: &[(&str, &str)]) -> Vec<Requirement> {
    dependencies
        .iter()
        .map(|(name, req)| Requirement::new(name.parse().unwrap(), req.parse().unwrap()))
        .collect()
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

    fn overriding(mut self, name: &str, req: &str) -> Self {
        self.overrides.insert(name.parse().unwrap(), req.parse().unwrap());
        self
    }

    fn patching(mut self, name: &str, req: &str) -> Self {
        self.patched.insert(name.parse().unwrap(), req.parse().unwrap());
        self
    }

    fn resolve(&self, registry: &Registry) -> Result<Resolution, ResolveError<Unreachable>> {
        resolve(
            &Request {
                root: &ROOT.parse().unwrap(),
                root_version: &Version::new(0, 1, 0),
                cxx_std: self.cxx_std,
                dependencies: &self.dependencies,
                features: &self.features,
                locked: &self.locked,
                overrides: &self.overrides,
                patched: &self.patched,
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

#[test]
fn an_optional_dependency_is_chosen_only_if_a_requested_feature_switches_it_on() {
    let registry = Registry::default()
        .with_features(
            "net",
            "1.0.0",
            "default = [\"zip\"]\nzip = [\"dep:zlib\"]\ntls = [\"dep:ssl\", \"zlib/fast\"]",
            "ssl = { version = \"3\", optional = true }\nzlib = { version = \"1\", optional = true }",
        )
        .with("ssl", "3.0.0", &[])
        .with_features("zlib", "1.0.0", "fast = [\"dep:simd\"]", "simd = { version = \"2\", optional = true }")
        .with("simd", "2.0.0", &[]);
    let net = |features: &[&str], default_features: bool| Requirement {
        features: features.iter().map(|feature| feature.parse().unwrap()).collect(),
        default_features,
        ..Requirement::new("net".parse().unwrap(), "^1".parse().unwrap())
    };
    let with =
        |requirement: Requirement| Project { dependencies: vec![requirement], ..project(&[]) };

    assert_eq!(with(net(&[], false)).outcome(&registry).unwrap(), "net 1.0.0");
    assert_eq!(with(net(&[], true)).outcome(&registry).unwrap(), "net 1.0.0, zlib 1.0.0");
    assert_eq!(
        with(net(&["tls"], false)).outcome(&registry).unwrap(),
        "net 1.0.0, simd 2.0.0, ssl 3.0.0, zlib 1.0.0"
    );
}

#[test]
fn every_feature_of_the_project_counts() {
    let registry = Registry::default().with("ssl", "3.0.0", &[]).with("zip", "1.0.0", &[]);
    let manifest = crate::manifest::testing::parse_with(
        "[features]\ntls = [\"dep:ssl\"]\n[dependencies]\nssl = { version = \"3\", optional = true }\nzip = \"1\"\n",
    )
    .unwrap();
    let project = Project {
        dependencies: manifest
            .dependencies
            .iter()
            .map(|(name, dependency)| Requirement {
                optional: dependency.optional,
                ..Requirement::new(name.clone(), dependency.requirement())
            })
            .collect(),
        features: manifest.features,
        ..project(&[])
    };
    assert_eq!(project.outcome(&registry).unwrap(), "ssl 3.0.0, zip 1.0.0");
}

#[test]
fn explains_a_conflict_that_a_feature_brings_in() {
    let registry = Registry::default()
        .with_features(
            "net",
            "1.0.0",
            "tls = [\"dep:ssl\"]",
            "ssl = { version = \"^1\", optional = true }",
        )
        .with("ssl", "1.0.0", &[])
        .with("ssl", "3.0.0", &[]);
    let project = Project {
        dependencies: vec![
            Requirement {
                features: ["tls".parse().unwrap()].into(),
                ..Requirement::new("net".parse().unwrap(), "^1".parse().unwrap())
            },
            Requirement::new("ssl".parse().unwrap(), "^3".parse().unwrap()),
        ],
        ..project(&[])
    };
    let explanation = project.explanation(&registry);
    assert!(
        explanation.contains("net 1.0.0 with feature `tls` depends on ssl ^1"),
        "{explanation}"
    );
    assert!(explanation.contains("myapp depends on"), "{explanation}");
}

const NAMES: [&str; 4] = ["a", "b", "c", "d"];
const FEATURES: [&str; 3] = ["default", "x", "y"];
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

fn feature_name(name: &str) -> FeatureName {
    name.parse().unwrap()
}

fn any_feature_set() -> impl Strategy<Value = FeatureSet> {
    prop::collection::btree_set(prop::sample::select(&FEATURES).prop_map(feature_name), 0..=1)
}

fn any_dependencies(
    count: std::ops::RangeInclusive<usize>,
) -> impl Strategy<Value = Vec<Requirement>> {
    let dependency = (
        prop::sample::select(&NAMES),
        prop::sample::select(&REQUIREMENTS),
        prop::bool::weighted(0.3),
        any_feature_set(),
        prop::bool::weighted(0.8),
    )
        .prop_map(|(name, req, optional, features, default_features)| Requirement {
            name: name.parse().unwrap(),
            req: req.parse().unwrap(),
            optional,
            features,
            default_features,
            condition: None,
        });
    prop::collection::vec(dependency, count)
}

/// Entries may name what the package does not declare; they switch on nothing then.
fn any_features() -> impl Strategy<Value = Features> {
    let entry = prop_oneof![
        prop::sample::select(&FEATURES).prop_map(|name| FeatureEntry::Feature(feature_name(name))),
        prop::sample::select(&NAMES)
            .prop_map(|name| FeatureEntry::Dependency(name.parse().unwrap())),
        (prop::sample::select(&NAMES), prop::sample::select(&FEATURES)).prop_map(
            |(name, feature)| {
                FeatureEntry::DependencyFeature(name.parse().unwrap(), feature_name(feature))
            }
        ),
    ];
    let table = prop::collection::btree_map(
        prop::sample::select(&FEATURES).prop_map(feature_name),
        prop::collection::vec(entry, 0..=2),
        0..=2,
    );
    table.prop_map(Features::from_iter)
}

fn any_registry() -> impl Strategy<Value = Registry> {
    let release = (
        prop::sample::select(&RELEASE_STANDARDS),
        prop::bool::weighted(0.1),
        any_dependencies(0..=2),
        any_features(),
    );
    let releases = prop::collection::vec(prop::option::weighted(0.8, release), VERSIONS.len());
    prop::collection::vec(releases, NAMES.len()).prop_map(|packages| {
        let mut registry = Registry::default();
        for (name, releases) in NAMES.iter().zip(packages) {
            for (version, release) in VERSIONS.iter().zip(releases) {
                let Some((cxx_std, yanked, dependencies, features)) = release else { continue };
                registry.packages.entry(name.parse().unwrap()).or_default().push(Candidate {
                    version: version.parse().unwrap(),
                    cxx_std,
                    dependencies,
                    build_dependencies: Vec::new(),
                    features,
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
    (prop::sample::select(&PROJECT_STANDARDS), any_dependencies(1..=3), any_features(), locked)
        .prop_map(|(cxx_std, dependencies, features, locked)| Project {
            cxx_std,
            dependencies,
            features,
            locked,
            overrides: BTreeMap::new(),
            patched: BTreeMap::new(),
        })
}

type Selection = BTreeMap<PackageName, Version>;

/// What the project needs with `selection`: every package it reaches through
/// required dependencies and those that switched-on features switch on, with
/// every feature of the project on. `None` if a package it reaches is not
/// selected, cannot be used, does not meet a requirement, or does not declare
/// a feature that a dependent asks for by name (`default` needs no
/// declaring, nor does a feature a package names among its own).
fn reached(
    selection: &Selection,
    project: &Project,
    registry: &Registry,
) -> Option<BTreeSet<PackageName>> {
    enum Step<'a> {
        Use(&'a Requirement),
        /// Whether a dependent asks for the feature by name.
        Feature(PackageName, FeatureName, bool),
    }
    let root: PackageName = ROOT.parse().unwrap();
    let root_candidate = Candidate {
        version: Version::new(0, 1, 0),
        cxx_std: None,
        dependencies: project.dependencies.clone(),
        build_dependencies: Vec::new(),
        features: project.features.clone(),
        yanked: false,
    };
    let candidate = |name: &PackageName| -> Option<&Candidate> {
        if *name == root {
            return Some(&root_candidate);
        }
        let version = selection.get(name)?;
        let candidate = registry.packages.get(name)?.iter().find(|c| c.version == *version)?;
        let usable = fits(candidate.cxx_std, project.cxx_std)
            && (!candidate.yanked || project.locked.get(name) == Some(version));
        usable.then_some(candidate)
    };

    let mut reached = BTreeSet::from([root.clone()]);
    let mut on: BTreeSet<(PackageName, FeatureName)> = BTreeSet::new();
    let mut steps: Vec<Step> = Vec::new();
    steps.extend(root_candidate.dependencies.iter().filter(|r| !r.optional).map(Step::Use));
    steps.extend(project.features.names().map(|f| Step::Feature(root.clone(), f.clone(), false)));
    while let Some(step) = steps.pop() {
        match step {
            Step::Use(requirement) => {
                let used = candidate(&requirement.name)?;
                if !requirement.req.matches(&used.version) {
                    return None;
                }
                let name = &requirement.name;
                let asked = requirement.features.iter().map(|f| (f.clone(), true));
                let mut features: Vec<(FeatureName, bool)> = asked.collect();
                if requirement.default_features {
                    features.push((feature_name("default"), false));
                }
                steps.extend(
                    features.into_iter().map(|(f, asked)| Step::Feature(name.clone(), f, asked)),
                );
                if reached.insert(name.clone()) {
                    steps.extend(used.dependencies.iter().filter(|r| !r.optional).map(Step::Use));
                }
            }
            Step::Feature(name, feature, asked) => {
                let owner = candidate(&name)?;
                if asked
                    && feature.as_str() != "default"
                    && !owner.features.contains(feature.as_str())
                {
                    return None;
                }
                if !on.insert((name.clone(), feature.clone())) {
                    continue;
                }
                for entry in owner.features.get(feature.as_str()).unwrap_or_default() {
                    let (dependency, wanted) = match entry {
                        FeatureEntry::Feature(other) => {
                            steps.push(Step::Feature(name.clone(), other.clone(), false));
                            continue;
                        }
                        FeatureEntry::Dependency(dependency) => (dependency, None),
                        FeatureEntry::DependencyFeature(dependency, wanted) => {
                            (dependency, Some(wanted))
                        }
                    };
                    for requirement in owner.dependencies.iter().filter(|r| r.name == *dependency) {
                        steps.push(Step::Use(requirement));
                        if let Some(wanted) = wanted {
                            steps.push(Step::Feature(dependency.clone(), wanted.clone(), true));
                        }
                    }
                }
            }
        }
    }
    reached.remove(&root);
    Some(reached)
}

fn is_valid(selection: &Selection, project: &Project, registry: &Registry) -> bool {
    reached(selection, project, registry).is_some()
}

fn needed(selection: &Selection, project: &Project, registry: &Registry) -> BTreeSet<PackageName> {
    reached(selection, project, registry).unwrap_or_default()
}

/// Whether some valid selection that agrees with `pinned` and needs what it
/// pins exists.
fn some_valid_selection_exists(project: &Project, registry: &Registry, pinned: &Selection) -> bool {
    fn search(
        remaining: &[&str],
        selection: &mut Selection,
        project: &Project,
        registry: &Registry,
        pinned: &Selection,
    ) -> bool {
        let Some((first, rest)) = remaining.split_first() else {
            let needed = reached(selection, project, registry);
            return needed.is_some_and(|needed| pinned.keys().all(|name| needed.contains(name)));
        };
        let name: PackageName = first.parse().unwrap();
        if let Some(version) = pinned.get(&name) {
            selection.insert(name.clone(), version.clone());
            let found = search(rest, selection, project, registry, pinned);
            selection.remove(&name);
            return found;
        }
        if search(rest, selection, project, registry, pinned) {
            return true;
        }
        for candidate in registry.packages.get(&name).into_iter().flatten() {
            selection.insert(name.clone(), candidate.version.clone());
            if search(rest, selection, project, registry, pinned) {
                return true;
            }
        }
        selection.remove(&name);
        false
    }
    search(&NAMES, &mut Selection::new(), project, registry, pinned)
}

/// The chosen packages that could be raised to a newer version with
/// everything else as chosen. Locked packages are left out: the lockfile
/// may hold them back.
fn could_be_newer(selection: &Selection, project: &Project, registry: &Registry) -> Vec<String> {
    let mut newer = Vec::new();
    for (name, version) in selection.iter().filter(|(name, _)| !project.locked.contains_key(*name))
    {
        for candidate in registry.packages.get(name).into_iter().flatten() {
            let mut raised = selection.clone();
            raised.insert(name.clone(), candidate.version.clone());
            if candidate.version > *version && is_valid(&raised, project, registry) {
                newer.push(format!("{name} {}", candidate.version));
            }
        }
    }
    newer
}

/// `registry` and `project` with every requirement on `name` replaced by `req`.
fn rewritten(registry: &Registry, project: &Project, name: &str, req: &str) -> (Registry, Project) {
    let name: PackageName = name.parse().unwrap();
    let req: VersionReq = req.parse().unwrap();
    let rewrite = |requirements: &mut Vec<Requirement>| {
        for requirement in requirements.iter_mut().filter(|r| r.name == name) {
            requirement.req = req.clone();
        }
    };
    let mut registry = registry.clone();
    for candidate in registry.packages.values_mut().flatten() {
        rewrite(&mut candidate.dependencies);
        rewrite(&mut candidate.build_dependencies);
    }
    let mut project = project.clone();
    rewrite(&mut project.dependencies);
    (registry, project)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1500))]

    #[test]
    fn an_override_resolves_as_if_every_requirement_were_rewritten(
        registry in any_registry(),
        project in any_project(),
        name in prop::sample::select(&NAMES),
        req in prop::sample::select(&REQUIREMENTS),
    ) {
        let (plain_registry, plain_project) = rewritten(&registry, &project, name, req);
        let overridden = project.clone().overriding(name, req).resolve(&registry);
        let plain = plain_project.resolve(&plain_registry);
        prop_assert_eq!(overridden.as_ref().ok(), plain.as_ref().ok());
        prop_assert_eq!(overridden.is_err(), plain.is_err());
        if let Ok(resolution) = overridden {
            let req: VersionReq = req.parse().unwrap();
            for candidate in resolution.candidates.values() {
                let edges = candidate.dependencies.iter().chain(&candidate.build_dependencies);
                for edge in edges.filter(|edge| edge.name.as_str() == name) {
                    prop_assert_eq!(&edge.req, &req);
                }
            }
        }
    }

    #[test]
    fn agrees_with_exhaustive_search(registry in any_registry(), project in any_project()) {
        let solvable = some_valid_selection_exists(&project, &registry, &Selection::new());

        match project.resolve(&registry) {
            Ok(resolution) => {
                prop_assert!(solvable, "resolved although nothing fits: {resolution:?}");
                prop_assert!(is_valid(&resolution.packages, &project, &registry), "{resolution:?}");
                let listed: BTreeSet<PackageName> = resolution.packages.keys().cloned().collect();
                prop_assert_eq!(listed, needed(&resolution.packages, &project, &registry));
                let newer = could_be_newer(&resolution.packages, &project, &registry);
                prop_assert!(newer.is_empty(), "{newer:?} would do in {resolution:?}");
            }
            Err(ResolveError::NoSolution { explanation }) => {
                prop_assert!(!solvable, "gave up although a selection exists:\n{explanation}");
                prop_assert!(explanation.starts_with("Because "), "{explanation}");
                prop_assert!(explanation.contains(ROOT), "{explanation}");
                for fallback in ["left to try", "being built"] {
                    prop_assert!(!explanation.contains(fallback), "{explanation}");
                }
                let of_a_feature = |rest: &str| {
                    rest.split_once(' ').is_some_and(|(_, after)| {
                        after.starts_with("matching ") || after.starts_with("declares ")
                    })
                };
                let no_version = explanation.split("no version of ").skip(1).all(of_a_feature);
                prop_assert!(no_version, "{explanation}");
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

#[test]
fn a_chain_too_long_to_explain_is_cut_short_and_names_its_end() {
    let names: Vec<String> = (0..=10_000).map(|i| format!("p{i}")).collect();
    let mut registry = Registry::default().with(&names[10_000], "1.0.0", &[("nope", "^1")]);
    for pair in names.windows(2) {
        registry = registry.with(&pair[0], "1.0.0", &[(&pair[1], "^1")]);
    }

    assert_eq!(
        project(&[("p0", "^1")]).explanation(&registry),
        "Because p10000 1.0.0 depends on nope ^1 and nope was not found in any source, \
         the dependencies of myapp cannot be satisfied through a chain of more than 256 \
         requirements, too long to explain here."
    );
}

/// `packages` packages of `versions` versions each, every version of one
/// needing at least the same version of the next, and the last needing a
/// package nobody published: every version of every package fails for the
/// same reasons, which the proof shares.
fn chain_to_nowhere(packages: usize, versions: usize) -> (Registry, Project) {
    let names: Vec<String> = (0..packages).map(|i| format!("p{i}")).collect();
    let mut registry = Registry::default();
    for (at, name) in names.iter().enumerate() {
        for version in 0..versions {
            let (next, req) = match names.get(at + 1) {
                Some(next) => (next.as_str(), format!(">={version}.0.0")),
                None => ("nowhere", "*".to_owned()),
            };
            registry = registry.with(name, &format!("{version}.0.0"), &[(next, &req)]);
        }
    }
    (registry, project(&[(&names[0], "*")]))
}

#[test]
fn a_step_shared_by_several_conclusions_is_explained_once() {
    let (registry, project) = chain_to_nowhere(8, 5);

    let explanation = project.explanation(&registry);

    let mut seen = BTreeSet::new();
    for line in explanation.lines().filter(|line| !line.is_empty()) {
        let line = line.trim_end_matches(|c: char| c.is_ascii_digit() || " ()".contains(c));
        assert!(seen.insert(line), "explained twice: {line}\n\n{explanation}");
    }
}

#[test]
fn a_long_explanation_keeps_its_beginning_and_end_and_counts_what_it_leaves_out() {
    let (registry, project) = chain_to_nowhere(8, 20);

    let explanation = project.explanation(&registry);

    let steps = explanation.lines().filter(|line| !line.is_empty()).count();
    assert!(steps <= 52, "{steps} lines:\n{explanation}");
    assert!(explanation.starts_with("Because p7 "), "{explanation}");
    assert!(
        explanation.ends_with("the dependencies of myapp cannot be satisfied."),
        "{explanation}"
    );
    let left_out = explanation.lines().find(|line| line.starts_with('(')).unwrap();
    assert!(
        left_out.ends_with(" more steps of this explanation are left out here.)"),
        "{left_out}"
    );
}

#[test]
fn a_search_past_its_budget_gives_up_and_says_what_to_do() {
    let (registry, project) = chain_to_nowhere(8, 20);
    let request = Request {
        root: &ROOT.parse().unwrap(),
        root_version: &Version::new(0, 1, 0),
        cxx_std: project.cxx_std,
        dependencies: &project.dependencies,
        features: &project.features,
        locked: &project.locked,
        overrides: &project.overrides,
        patched: &project.patched,
    };

    let error = resolve_within(&request, &registry, 10_000).unwrap_err();

    let ResolveError::GaveUp { steps } = error else { panic!("{error}") };
    assert!(steps > 1 && steps < 276, "{steps}");
    assert_eq!(
        error.to_string(),
        format!(
            "gave up looking for a combination of versions after {steps} steps\n  \
             the versions on offer leave more combinations than fracht tries; require narrower \
             versions in Fracht.toml (for example `=1.2.3`), update one package at a time with \
             `fracht update <package>`, or report the packages that make the search this long \
             to the registry's operators"
        )
    );
    assert!(matches!(project.resolve(&registry), Err(ResolveError::NoSolution { .. })));
}

fn asking_for(name: &str, req: &str, features: &[&str]) -> Project {
    let requirement = Requirement {
        features: features.iter().map(|feature| feature.parse().unwrap()).collect(),
        ..Requirement::new(name.parse().unwrap(), req.parse().unwrap())
    };
    Project { dependencies: vec![requirement], ..project(&[]) }
}

#[test]
fn a_version_without_a_requested_feature_is_passed_over() {
    let registry = Registry::default()
        .with_features("net", "1.0.0", "tls = []", "")
        .with_features("net", "1.1.0", "", "")
        .with_features("net", "1.2.0", "default = []", "");

    assert_eq!(asking_for("net", "^1", &["tls"]).outcome(&registry).as_deref(), Ok("net 1.0.0"));
    assert_eq!(
        asking_for("net", "^1", &["default"]).outcome(&registry).as_deref(),
        Ok("net 1.2.0")
    );
    assert_eq!(
        asking_for("net", "^1.1", &["tls"]).explanation(&registry),
        "Because myapp depends on net ^1.1 with feature `tls` and no version of net matching \
         ^1.1 declares the feature `tls` (net 1.1.0 and 1.2.0 do not), the dependencies of \
         myapp cannot be satisfied."
    );
}

#[test]
fn a_feature_that_a_dependent_asks_for_in_a_feature_counts_too() {
    let registry = Registry::default()
        .with_features("net", "1.0.0", "tls = []", "")
        .with_features("net", "1.1.0", "", "")
        .with_features("http", "1.0.0", "secure = [\"net/tls\"]", "net = \"1\"");

    assert_eq!(
        asking_for("http", "1", &["secure"]).outcome(&registry).as_deref(),
        Ok("http 1.0.0, net 1.0.0")
    );
    assert_eq!(
        asking_for("net", "=1.1.0", &["tls"]).explanation(&registry),
        "Because myapp depends on net =1.1.0 with feature `tls` and net 1.1.0 does not declare \
         the feature `tls` (it declares no features), the dependencies of myapp cannot be \
         satisfied."
    );
}

#[test]
fn a_build_dependency_of_a_dependency_shares_its_one_version_with_the_program() {
    let mut registry = fmt_releases().with("gen", "1.0.0", &[("fmt", "^9")]);
    registry.packages.entry("lib".parse().unwrap()).or_default().push(Candidate {
        version: "1.0.0".parse().unwrap(),
        cxx_std: Some(CxxStd::Cxx11),
        dependencies: Vec::new(),
        build_dependencies: requirements(&[("gen", "^1")]),
        features: Features::default(),
        yanked: false,
    });
    let outcome = project(&[("lib", "^1"), ("fmt", ">=9")]).outcome(&registry);
    assert_eq!(outcome.unwrap(), "fmt 9.1.0, gen 1.0.0, lib 1.0.0");
    let explanation = project(&[("lib", "^1"), ("fmt", "^10")]).explanation(&registry);
    assert!(explanation.contains("gen"), "{explanation}");
}

fn fmt_and_spdlog() -> Registry {
    Registry::default()
        .with("fmt", "9.1.0", &[])
        .with("fmt", "10.2.1", &[])
        .with("fmt", "11.0.2", &[])
        .with_std("fmt", "12.0.0", CxxStd::Cxx20, &[])
        .with("spdlog", "1.12.0", &[("fmt", ">=9, <11")])
}

#[test]
fn an_override_settles_a_conflict_that_fails_without_it() {
    let project = project(&[("spdlog", "^1"), ("fmt", "^11")]);
    let explanation = project.explanation(&fmt_and_spdlog());
    assert!(explanation.contains("spdlog 1.12.0 depends on fmt >=9, <11"), "{explanation}");

    let overridden = project.clone().overriding("fmt", "11.0.2");
    assert_eq!(overridden.outcome(&fmt_and_spdlog()).unwrap(), "fmt 11.0.2, spdlog 1.12.0");
    let pinned = project.overriding("fmt", "=10.2.1");
    assert_eq!(pinned.outcome(&fmt_and_spdlog()).unwrap(), "fmt 10.2.1, spdlog 1.12.0");
}

#[test]
fn an_override_keeps_the_lockfile_and_the_standard_rule() {
    let kept = project(&[("spdlog", "^1")]).overriding("fmt", ">=9").locked("fmt", "10.2.1");
    assert_eq!(kept.outcome(&fmt_and_spdlog()).unwrap(), "fmt 10.2.1, spdlog 1.12.0");
    let newest = project(&[("spdlog", "^1")]).overriding("fmt", ">=9");
    assert_eq!(newest.outcome(&fmt_and_spdlog()).unwrap(), "fmt 11.0.2, spdlog 1.12.0");

    let too_new = project(&[("spdlog", "^1")]).overriding("fmt", "^12");
    let explanation = too_new.explanation(&fmt_and_spdlog());
    assert_eq!(
        explanation,
        "Because spdlog 1.12.0 depends on fmt ^12 (overridden by [override]) and fmt 12.0.0 \
         requires C++20, but the project is set to C++17, spdlog 1.12.0 cannot be used.\n\
         And because myapp depends on spdlog ^1, the dependencies of myapp cannot be satisfied."
    );
}

#[test]
fn a_patch_must_satisfy_every_requirement_on_it() {
    let patched = Registry::default().with("fmt", "11.0.2", &[]).with(
        "spdlog",
        "1.12.0",
        &[("fmt", ">=9, <11")],
    );
    let asking = project(&[("spdlog", "^1"), ("fmt", "11")]).patching("fmt", "=11.0.2");

    let error = asking.resolve(&patched).unwrap_err();
    assert_eq!(
        error.to_string(),
        "the patch for `fmt` is 11.0.2, but\n  \
         `spdlog 1.12.0` asks for fmt >=9, <11\n  \
         add fmt = \"11.0.2\" under [override] to force it"
    );

    let forced = asking.clone().overriding("fmt", "11.0.2");
    assert_eq!(forced.outcome(&patched).unwrap(), "fmt 11.0.2, spdlog 1.12.0");

    let refused = asking.overriding("fmt", "^12");
    assert_eq!(
        refused.resolve(&patched).unwrap_err().to_string(),
        "the patch for `fmt` is 11.0.2, but\n  [override] asks for fmt ^12\n  \
         change fmt under [override] to \"11.0.2\" to use the patch"
    );

    let by_the_root = project(&[("fmt", "^10")]).patching("fmt", "=11.0.2");
    assert_eq!(
        by_the_root.resolve(&patched).unwrap_err().to_string(),
        "the patch for `fmt` is 11.0.2, but\n  `myapp` asks for fmt ^10\n  \
         add fmt = \"11.0.2\" under [override] to force it"
    );
}

#[test]
fn a_patch_offers_only_the_versions_it_brings() {
    let newer = project(&[("spdlog", "^1")]).patching("fmt", "~10.2");
    assert_eq!(newer.outcome(&fmt_and_spdlog()).unwrap(), "fmt 10.2.1, spdlog 1.12.0");
    let older = project(&[("spdlog", "^1")]).patching("fmt", "^9").locked("fmt", "10.2.1");
    assert_eq!(older.outcome(&fmt_and_spdlog()).unwrap(), "fmt 9.1.0, spdlog 1.12.0");
}

fn chosen(packages: &[(&str, &str)]) -> BTreeMap<PackageName, Version> {
    packages
        .iter()
        .map(|(name, version)| (name.parse().unwrap(), version.parse().unwrap()))
        .collect()
}

#[test]
fn the_lockfile_is_kept_while_every_held_package_keeps_its_version() {
    let locked = chosen(&[("fmt", "10.2.1"), ("zlib", "1.3.1")]);
    let resolution =
        |packages| Resolution { packages: chosen(packages), candidates: BTreeMap::new() };
    let all = |_: &PackageName| true;

    assert!(keeps_locked(&resolution(&[("fmt", "10.2.1"), ("zlib", "1.3.1")]), &locked, all));
    assert!(keeps_locked(&resolution(&[("fmt", "10.2.1")]), &locked, all));
    assert!(!keeps_locked(&resolution(&[("fmt", "11.0.0")]), &locked, all));
    assert!(!keeps_locked(&resolution(&[("fmt", "10.2.1"), ("spdlog", "1.0.0")]), &locked, all));

    let not_fmt = |name: &PackageName| name.as_str() != "fmt";
    assert!(keeps_locked(&resolution(&[("fmt", "11.0.0"), ("zlib", "1.3.1")]), &locked, not_fmt));
}

#[test]
fn every_condition_is_resolved_so_the_lockfile_is_the_same_everywhere() {
    let registry = Registry::default()
        .with_features(
            "net",
            "1.0.0",
            "",
            "zlib = \"1\"\n[target.'cfg(windows)'.dependencies]\nwinsock = \"2\"",
        )
        .with("zlib", "1.0.0", &[])
        .with("winsock", "2.0.0", &[])
        .with("epoll", "1.0.0", &[]);
    let manifest = crate::manifest::testing::parse_with(
        "[dependencies]\nnet = \"1\"\n[target.'cfg(os = \"linux\")'.dependencies]\nepoll = \"1\"\n",
    )
    .unwrap();
    let project = Project {
        dependencies: manifest.requirements(crate::manifest::DependencyKind::Normal),
        ..project(&[])
    };
    assert_eq!(
        project.outcome(&registry).unwrap(),
        "epoll 1.0.0, net 1.0.0, winsock 2.0.0, zlib 1.0.0"
    );
}

#[test]
fn explains_a_conflict_that_a_conditional_dependency_brings_in() {
    let registry = Registry::default()
        .with_features("net", "1.0.0", "", "[target.'cfg(windows)'.dependencies]\nssl = \"1\"")
        .with("ssl", "1.0.0", &[])
        .with("ssl", "3.0.0", &[]);
    let project = project(&[("net", "^1"), ("ssl", "^3")]);
    let explanation = project.explanation(&registry);
    assert!(
        explanation.contains("net 1.0.0 depends on ssl ^1 (for cfg(windows))"),
        "{explanation}"
    );
}
