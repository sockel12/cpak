//! Which packages a build reaches and which of their features are on: one
//! set of features per package, the union of what everything that uses it
//! asks for, plus its defaults unless every user switches them off. In a
//! workspace "everything" is every member, whichever a command builds.

use std::collections::{BTreeMap, BTreeSet};

use crate::feature::{self, FeatureEntry, FeatureName, FeatureSet, listed};
use crate::name::PackageName;
use crate::resolve::{Candidate, Requirement};
use crate::target::Platform;
use crate::version::Version;

/// What a build of the root reaches.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Activation {
    /// Every package reached, the root included.
    pub packages: BTreeMap<PackageName, Active>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Active {
    pub features: FeatureSet,
    /// The dependencies that are switched on.
    pub dependencies: BTreeSet<PackageName>,
    /// The root's dev-dependencies, if the build takes them in.
    pub dev_dependencies: BTreeSet<PackageName>,
}

/// The resolver chooses no version that lacks a feature asked of it, so these
/// are found there first; activation checks again rather than build a
/// package without what its users rely on.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ActivationError {
    #[error(
        "{asker} asks for the feature `{feature}` of `{package}` {version}, which does not declare it\n  {declared}"
    )]
    UnknownFeature {
        asker: String,
        package: PackageName,
        version: Version,
        feature: FeatureName,
        declared: String,
    },
    #[error("`{0}` is needed, but no version of it was chosen")]
    Unresolved(PackageName),
}

/// Who asks for a feature, for the message if it does not exist.
#[derive(Clone)]
enum Asker {
    /// `features = [...]` on the dependency.
    Dependency(PackageName),
    /// `<dependency>/<feature>` in a feature of the dependent.
    Entry(PackageName, FeatureName),
    /// The package itself, or a default that need not exist.
    Quiet,
}

enum Step<'a> {
    Use { dependent: PackageName, requirement: &'a Requirement, dev: bool },
    Feature { package: PackageName, feature: FeatureName, asker: Asker },
}

/// A package a build starts from: the root of a package's build, or a
/// member of a workspace.
#[derive(Clone, Debug)]
pub struct Root<'a> {
    pub name: &'a PackageName,
    pub candidate: &'a Candidate,
    /// The features it starts with: its defaults, or what the command line selects.
    pub features: FeatureSet,
    /// Its dev-dependencies, which count only where its tests are built.
    pub dev_dependencies: &'a [Requirement],
}

/// The packages that `root` reaches with the features in `selected` on, and
/// with `dev_dependencies` if they are given, on `platform`: a conditional
/// dependency counts where its condition holds, and with `None` everywhere.
/// `lookup` gives the chosen version of every other package.
pub fn activate<'a>(
    root: &'a PackageName,
    candidate: &'a Candidate,
    selected: &FeatureSet,
    dev_dependencies: Option<&'a [Requirement]>,
    platform: Option<&Platform>,
    lookup: impl Fn(&PackageName) -> Option<&'a Candidate>,
) -> Result<Activation, ActivationError> {
    let root = Root {
        name: root,
        candidate,
        features: selected.clone(),
        dev_dependencies: dev_dependencies.unwrap_or_default(),
    };
    let tested = dev_dependencies.map(|_| root.name);
    activate_all(std::slice::from_ref(&root), tested, platform, lookup)
}

/// What the build of `roots[member]`, or with `tests` its tests, reaches in
/// a workspace whose members are `roots`: every package with the features
/// that all members ask for together, so that the set of a package is the
/// same whichever members a command builds. The dev-dependencies of the
/// member itself count for its tests; those of the other members never do.
pub fn unified<'a>(
    roots: &[Root<'a>],
    member: usize,
    tests: bool,
    platform: Option<&Platform>,
    lookup: impl Fn(&PackageName) -> Option<&'a Candidate>,
) -> Result<Activation, ActivationError> {
    let Some(root) = roots.get(member) else { return Ok(Activation::default()) };
    let all = activate_all(roots, tests.then_some(root.name), platform, lookup)?;
    Ok(all.reached_from(root.name, tests))
}

/// The packages that `roots` reach together, with the dev-dependencies of
/// `tested` if it is one of them.
fn activate_all<'a>(
    roots: &[Root<'a>],
    tested: Option<&PackageName>,
    platform: Option<&Platform>,
    lookup: impl Fn(&PackageName) -> Option<&'a Candidate>,
) -> Result<Activation, ActivationError> {
    let find = |name: &PackageName| -> Result<&'a Candidate, ActivationError> {
        if let Some(root) = roots.iter().find(|root| root.name == name) {
            return Ok(root.candidate);
        }
        lookup(name).ok_or_else(|| ActivationError::Unresolved(name.clone()))
    };
    let mut activation = Activation::default();
    let mut expanded = BTreeSet::new();
    let mut steps: Vec<Step> = Vec::new();
    let required = |dependent: &PackageName, candidate: &'a Candidate| {
        let required = candidate
            .dependencies
            .iter()
            .filter(move |requirement| !requirement.optional && requirement.holds_on(platform));
        let dependent = dependent.clone();
        required.map(move |requirement| Step::Use {
            dependent: dependent.clone(),
            requirement,
            dev: false,
        })
    };
    for root in roots {
        let name = root.name;
        activation.packages.insert(name.clone(), Active::default());
        expanded.insert(name.clone());
        let uses = root.dev_dependencies.iter().filter(|_| tested == Some(name));
        let uses = uses.filter(|requirement| requirement.holds_on(platform));
        steps.extend(uses.map(|requirement| Step::Use {
            dependent: name.clone(),
            requirement,
            dev: true,
        }));
        steps.extend(required(name, root.candidate));
        steps.extend(root.features.iter().map(|feature| Step::Feature {
            package: name.clone(),
            feature: feature.clone(),
            asker: Asker::Quiet,
        }));
    }
    steps.reverse();

    while let Some(step) = steps.pop() {
        match step {
            Step::Use { dependent, requirement, dev } => {
                let name = &requirement.name;
                let used = find(name)?;
                let declares_default = used.features.contains(feature::DEFAULT);
                if let Some(active) = activation.packages.get_mut(&dependent) {
                    let edges =
                        if dev { &mut active.dev_dependencies } else { &mut active.dependencies };
                    edges.insert(name.clone());
                }
                let mut features: Vec<Step> = requirement
                    .features
                    .iter()
                    .map(|feature| Step::Feature {
                        package: name.clone(),
                        feature: feature.clone(),
                        asker: Asker::Dependency(dependent.clone()),
                    })
                    .collect();
                if requirement.default_features && declares_default {
                    features.extend(feature::DEFAULT.parse().ok().map(|feature| Step::Feature {
                        package: name.clone(),
                        feature,
                        asker: Asker::Quiet,
                    }));
                }
                activation.packages.entry(name.clone()).or_default();
                if expanded.insert(name.clone()) {
                    steps.extend(required(name, used));
                }
                steps.extend(features);
            }
            Step::Feature { package, feature, asker } => {
                let owner = find(&package)?;
                let Some(entries) = owner.features.get(feature.as_str()) else {
                    let asker = match asker {
                        _ if feature.as_str() == feature::DEFAULT => continue,
                        Asker::Quiet => continue,
                        Asker::Dependency(dependent) => format!("`{dependent}`"),
                        Asker::Entry(dependent, by) => {
                            format!("the feature `{by}` of `{dependent}`")
                        }
                    };
                    let declared = if owner.features.is_empty() {
                        format!("`{package}` declares no features; remove the request")
                    } else {
                        format!(
                            "its features are {}; correct the name",
                            listed(owner.features.names().map(FeatureName::as_str))
                        )
                    };
                    return Err(ActivationError::UnknownFeature {
                        asker,
                        package,
                        version: owner.version.clone(),
                        feature,
                        declared,
                    });
                };
                let active = activation.packages.entry(package.clone()).or_default();
                if !active.features.insert(feature.clone()) {
                    continue;
                }
                for entry in entries {
                    let (dependency, wanted) = match entry {
                        FeatureEntry::Feature(other) => {
                            steps.push(Step::Feature {
                                package: package.clone(),
                                feature: other.clone(),
                                asker: Asker::Quiet,
                            });
                            continue;
                        }
                        FeatureEntry::Dependency(dependency) => (dependency, None),
                        FeatureEntry::DependencyFeature(dependency, wanted) => {
                            (dependency, Some(wanted))
                        }
                    };
                    let named = owner.dependencies.iter().filter(|r| r.name == *dependency);
                    for requirement in named.filter(|r| r.holds_on(platform)) {
                        if let Some(wanted) = wanted {
                            steps.push(Step::Feature {
                                package: dependency.clone(),
                                feature: wanted.clone(),
                                asker: Asker::Entry(package.clone(), feature.clone()),
                            });
                        }
                        let dependent = package.clone();
                        steps.push(Step::Use { dependent, requirement, dev: false });
                    }
                }
            }
        }
    }
    Ok(activation)
}

impl Activation {
    /// What a build of `root` alone takes of an activation that may have
    /// started from several roots: the packages that `root` reaches through
    /// the dependencies switched on, and with `tests` its own
    /// dev-dependencies, each with the features it has here.
    pub fn reached_from(&self, root: &PackageName, tests: bool) -> Activation {
        let mut reached = Activation::default();
        let mut pending = vec![root.clone()];
        while let Some(name) = pending.pop() {
            let Some(active) = self.packages.get(&name) else { continue };
            if reached.packages.contains_key(&name) {
                continue;
            }
            let dev = if tests && name == *root {
                active.dev_dependencies.clone()
            } else {
                BTreeSet::new()
            };
            pending.extend(active.dependencies.iter().chain(&dev).cloned());
            let active = Active { dev_dependencies: dev, ..active.clone() };
            reached.packages.insert(name, active);
        }
        reached
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::testing::parse_with;

    fn name(text: &str) -> PackageName {
        text.parse().unwrap()
    }

    /// A version 1.0.0 with the `[features]` and `[dependencies]` given.
    fn candidate(features: &str, dependencies: &str) -> Candidate {
        tables(&format!("[features]\n{features}\n[dependencies]\n{dependencies}\n"))
    }

    /// A version 1.0.0 with the tables given.
    fn tables(tables: &str) -> Candidate {
        let manifest = parse_with(tables).unwrap();
        Candidate {
            version: "1.0.0".parse().unwrap(),
            cxx_std: None,
            dependencies: manifest.requirements(crate::manifest::DependencyKind::Normal),
            build_dependencies: Vec::new(),
            features: manifest.features,
            yanked: false,
        }
    }

    struct World {
        packages: BTreeMap<PackageName, Candidate>,
        root: Candidate,
        dev: Vec<Requirement>,
    }

    impl World {
        fn new(root: Candidate) -> Self {
            Self { packages: BTreeMap::new(), root, dev: Vec::new() }
        }

        fn with(mut self, package: &str, candidate: Candidate) -> Self {
            self.packages.insert(name(package), candidate);
            self
        }

        fn dev(mut self, dependencies: &str) -> Self {
            self.dev = candidate("", dependencies).dependencies;
            self
        }

        fn activate(&self, selected: &[&str], dev: bool) -> Result<Activation, ActivationError> {
            self.activate_on(selected, dev, None)
        }

        fn activate_on(
            &self,
            selected: &[&str],
            dev: bool,
            platform: Option<&Platform>,
        ) -> Result<Activation, ActivationError> {
            let root = name("app");
            let selected: FeatureSet =
                selected.iter().map(|feature| feature.parse().unwrap()).collect();
            let dev = dev.then_some(self.dev.as_slice());
            activate(&root, &self.root, &selected, dev, platform, |name| self.packages.get(name))
        }

        /// `package: feature, feature` for every package but the root, with
        /// `(off)` for those not reached.
        fn features(&self, selected: &[&str], dev: bool) -> Vec<String> {
            self.features_on(selected, dev, None)
        }

        fn features_on(
            &self,
            selected: &[&str],
            dev: bool,
            platform: Option<&Platform>,
        ) -> Vec<String> {
            let activation = self.activate_on(selected, dev, platform).unwrap();
            self.packages
                .keys()
                .map(|package| match activation.packages.get(package) {
                    None => format!("{package} (off)"),
                    Some(active) => {
                        let on: Vec<&str> =
                            active.features.iter().map(FeatureName::as_str).collect();
                        format!("{package}: {}", on.join(", "))
                    }
                })
                .collect()
        }
    }

    fn net() -> Candidate {
        candidate(
            "default = [\"fast\"]\nfast = []\ntls = [\"dep:ssl\"]\nzip = [\"zlib/simd\"]",
            "ssl = { version = \"3\", optional = true }\nzlib = { version = \"1\", optional = true }",
        )
    }

    fn world(root: Candidate) -> World {
        World::new(root)
            .with("net", net())
            .with("ssl", candidate("", ""))
            .with("zlib", candidate("simd = []", ""))
            .with("http", candidate("", "net = { version = \"1\", features = [\"zip\"] }"))
    }

    #[test]
    fn a_package_gets_the_union_of_what_its_users_ask_for() {
        let world = world(candidate(
            "",
            "net = { version = \"1\", features = [\"tls\"], default-features = false }\nhttp = \"1\"",
        ));
        assert_eq!(
            world.features(&[], false),
            ["http: ", "net: default, fast, tls, zip", "ssl: ", "zlib: simd"]
        );
        let activation = world.activate(&[], false).unwrap();
        let edges: Vec<&str> = activation.packages[&name("net")]
            .dependencies
            .iter()
            .map(PackageName::as_str)
            .collect();
        assert_eq!(edges, ["ssl", "zlib"]);
    }

    #[test]
    fn defaults_are_off_only_if_every_user_switches_them_off() {
        let world = world(candidate(
            "full = [\"net/tls\"]",
            "net = { version = \"1\", default-features = false }",
        ));
        assert_eq!(world.features(&[], false), ["http (off)", "net: ", "ssl (off)", "zlib (off)"]);
        assert_eq!(world.features(&["full"], false)[1..3], ["net: tls", "ssl: "]);
    }

    #[test]
    fn a_conditional_dependency_counts_only_where_its_condition_holds() {
        let platform = |triple: &str| Platform {
            target: crate::target::Target::from_triple(triple),
            compiler: crate::target::CompilerKind::Gcc,
        };
        let (linux, mingw) = (platform("x86_64-pc-linux-gnu"), platform("x86_64-w64-mingw32"));
        let world = world(tables(
            "[dependencies]\nnet = { version = \"1\", default-features = false }\n\
             [target.'cfg(unix)'.dependencies]\nnet = { version = \"1\", features = [\"tls\"], default-features = false }\n\
             [target.'cfg(windows)'.dependencies]\nnet = { version = \"1\", features = [\"zip\"] }\nhttp = \"1\"\n",
        ));
        assert_eq!(
            world.features_on(&[], false, Some(&linux)),
            ["http (off)", "net: tls", "ssl: ", "zlib (off)"]
        );
        assert_eq!(
            world.features_on(&[], false, Some(&mingw)),
            ["http: ", "net: default, fast, zip", "ssl (off)", "zlib: simd"]
        );
        assert_eq!(
            world.features(&[], false),
            ["http: ", "net: default, fast, tls, zip", "ssl: ", "zlib: simd"]
        );
    }

    #[test]
    fn the_root_features_switch_on_optional_dependencies() {
        let world =
            world(candidate("web = [\"dep:http\"]", "http = { version = \"1\", optional = true }"));
        assert_eq!(world.features(&[], false)[0], "http (off)");
        assert_eq!(world.features(&["web"], false)[..2], ["http: ", "net: default, fast, zip"]);
    }

    #[test]
    fn dev_dependencies_count_only_where_they_are_taken_in() {
        let world = world(candidate("", "net = \"1\""))
            .dev("net = { version = \"1\", features = [\"tls\"] }");
        assert_eq!(world.features(&[], false)[1..3], ["net: default, fast", "ssl (off)"]);
        assert_eq!(world.features(&[], true)[1..3], ["net: default, fast, tls", "ssl: "]);
        let activation = world.activate(&[], true).unwrap();
        let root = &activation.packages[&name("app")];
        assert!(root.dev_dependencies.contains(&name("net")));
        assert!(root.dependencies.contains(&name("net")));
    }

    #[test]
    fn a_request_for_a_feature_that_does_not_exist_names_those_that_do() {
        let asking = world(candidate("", "net = { version = \"1\", features = [\"tsl\"] }"));
        assert_eq!(
            asking.activate(&[], false).unwrap_err().to_string(),
            "`app` asks for the feature `tsl` of `net` 1.0.0, which does not declare it\n  \
             its features are `default`, `fast`, `tls` and `zip`; correct the name"
        );
        let entry = world(candidate("web = [\"ssl/fips\"]", "ssl = \"3\""));
        assert_eq!(
            entry.activate(&["web"], false).unwrap_err().to_string(),
            "the feature `web` of `app` asks for the feature `fips` of `ssl` 1.0.0, which does \
             not declare it\n  `ssl` declares no features; remove the request"
        );
        let named = world(candidate("", "ssl = { version = \"3\", features = [\"default\"] }"));
        assert!(named.activate(&[], false).is_ok(), "every package counts as declaring `default`");
    }

    /// Members of a workspace, each with its manifest and the features it
    /// starts with, over the packages of [`world`].
    struct Members {
        world: World,
        names: Vec<PackageName>,
        candidates: Vec<Candidate>,
        features: Vec<FeatureSet>,
        dev: Vec<Vec<Requirement>>,
    }

    impl Members {
        fn new() -> Self {
            let world = world(candidate("", ""));
            Self { world, names: vec![], candidates: vec![], features: vec![], dev: vec![] }
        }

        /// A member with the `[features]`, `[dependencies]` and
        /// `[dev-dependencies]` given, which starts with its defaults.
        fn member(mut self, member: &str, features: &str, dependencies: &str, dev: &str) -> Self {
            let candidate = candidate(features, dependencies);
            self.features.push(candidate.features.defaults());
            self.names.push(name(member));
            self.candidates.push(candidate);
            self.dev.push(super::tests::candidate("", dev).dependencies);
            self
        }

        fn select(mut self, member: &str, features: &[&str]) -> Self {
            let at = self.names.iter().position(|known| known == &name(member)).unwrap();
            self.features[at] = features.iter().map(|feature| feature.parse().unwrap()).collect();
            self
        }

        fn roots(&self, order: &[usize]) -> Vec<Root<'_>> {
            order
                .iter()
                .map(|&at| Root {
                    name: &self.names[at],
                    candidate: &self.candidates[at],
                    features: self.features[at].clone(),
                    dev_dependencies: &self.dev[at],
                })
                .collect()
        }

        fn unified_in(&self, order: &[usize], member: &str, tests: bool) -> Activation {
            let roots = self.roots(order);
            let at = roots.iter().position(|root| *root.name == name(member)).unwrap();
            unified(&roots, at, tests, None, |name| self.world.packages.get(name)).unwrap()
        }

        fn unified(&self, member: &str, tests: bool) -> Activation {
            let order: Vec<usize> = (0..self.names.len()).collect();
            self.unified_in(&order, member, tests)
        }

        /// `package: feature, feature` for every package the build reaches.
        fn features(&self, member: &str, tests: bool) -> Vec<String> {
            shown(&self.unified(member, tests))
        }
    }

    fn shown(activation: &Activation) -> Vec<String> {
        activation
            .packages
            .iter()
            .map(|(package, active)| {
                let on: Vec<&str> = active.features.iter().map(FeatureName::as_str).collect();
                format!("{package}: {}", on.join(", "))
            })
            .collect()
    }

    /// `a` and `b` ask different features of `net`, `b` has `core`, a
    /// member that `a` uses with a feature, and `c` uses nothing shared.
    fn three_members() -> Members {
        Members::new()
            .member(
                "a",
                "",
                "net = { version = \"1\", features = [\"tls\"], default-features = false }\n\
                 core = { version = \"1\", features = [\"fast\"] }",
                "",
            )
            .member("b", "", "net = { version = \"1\", features = [\"zip\"] }", "")
            .member("core", "default = []\nfast = []\nslow = []", "", "")
            .member("c", "", "ssl = \"3\"", "")
    }

    #[test]
    fn members_that_ask_different_features_of_a_package_both_get_the_union() {
        let members = three_members();
        let net = "net: default, fast, tls, zip";
        assert_eq!(
            members.features("a", false),
            ["a: ", "core: default, fast", net, "ssl: ", "zlib: simd"]
        );
        assert_eq!(members.features("b", false), ["b: ", net, "ssl: ", "zlib: simd"]);
        assert_eq!(members.features("core", false), ["core: default, fast"]);
        assert_eq!(members.features("c", false), ["c: ", "ssl: "]);
        let a = members.unified("a", false);
        let edges: Vec<&str> =
            a.packages[&name("net")].dependencies.iter().map(PackageName::as_str).collect();
        assert_eq!(edges, ["ssl", "zlib"], "the optional dependencies that `b` switches on");
    }

    #[test]
    fn the_set_of_a_package_is_the_same_whichever_member_and_order_it_is_seen_from() {
        let worlds = [
            three_members(),
            three_members().select("a", &[]).select("core", &["slow"]),
            Members::new()
                .member(
                    "x",
                    "web = [\"dep:http\"]",
                    "http = { version = \"1\", optional = true }",
                    "",
                )
                .member(
                    "y",
                    "",
                    "net = { version = \"1\", default-features = false }",
                    "net = { version = \"1\", features = [\"zip\"] }",
                )
                .select("x", &["web"]),
        ];
        for members in &worlds {
            let count = members.names.len();
            let forward: Vec<usize> = (0..count).collect();
            let mut orders: Vec<Vec<usize>> = (0..count)
                .map(|start| forward.iter().map(|at| (at + start) % count).collect())
                .collect();
            orders.push(forward.iter().rev().copied().collect());
            let mut seen: BTreeMap<PackageName, FeatureSet> = BTreeMap::new();
            for order in &orders {
                for member in &members.names {
                    let build = members.unified_in(order, member.as_str(), false);
                    for (package, active) in &build.packages {
                        let known = seen.entry(package.clone()).or_insert(active.features.clone());
                        assert_eq!(*known, active.features, "{package} from {member}, {order:?}");
                    }
                    let tests = members.unified_in(order, member.as_str(), true);
                    assert_eq!(tests, members.unified_in(&forward, member.as_str(), true));
                }
            }
        }
    }

    #[test]
    fn the_dev_dependencies_of_a_member_count_for_its_own_tests_only() {
        let members = Members::new().member("a", "", "net = \"1\"", "").member(
            "b",
            "",
            "net = \"1\"",
            "net = { version = \"1\", features = [\"tls\"] }",
        );
        let plain = ["net: default, fast"];
        assert_eq!(members.features("a", false)[1..], plain);
        assert_eq!(members.features("a", true)[1..], plain, "not the tests of `b`");
        assert_eq!(members.features("b", false)[1..], plain);
        assert_eq!(members.features("b", true)[1..], ["net: default, fast, tls", "ssl: "]);
        let b = members.unified("b", true);
        assert!(b.packages[&name("b")].dev_dependencies.contains(&name("net")));
        assert!(members.unified("b", false).packages[&name("b")].dev_dependencies.is_empty());
    }

    #[test]
    fn a_member_has_what_the_other_members_ask_of_it_and_the_command_line_adds_to_it() {
        let members = three_members();
        assert_eq!(members.features("core", false), ["core: default, fast"]);
        let selected = three_members().select("core", &["slow"]);
        assert_eq!(selected.features("core", false), ["core: default, fast, slow"]);
        assert_eq!(selected.features("a", false)[1], "core: default, fast, slow");
        let tls_off = Members::new()
            .member(
                "a",
                "full = [\"net/zip\"]",
                "net = { version = \"1\", default-features = false }",
                "",
            )
            .member("b", "", "net = { version = \"1\", default-features = false }", "");
        assert_eq!(tls_off.features("b", false), ["b: ", "net: "]);
        assert_eq!(
            tls_off.select("a", &["full"]).features("b", false),
            ["b: ", "net: zip", "zlib: simd"],
            "a feature the command line switches on in one member reaches the packages it shares"
        );
    }

    #[test]
    fn defaults_stay_on_while_any_member_keeps_them() {
        let members = Members::new()
            .member("a", "", "net = { version = \"1\", default-features = false }", "")
            .member("b", "", "net = \"1\"", "");
        assert_eq!(members.features("a", false)[1], "net: default, fast");
    }

    #[test]
    fn one_root_alone_is_activated_as_before() {
        let world =
            world(candidate("web = [\"dep:http\"]", "http = { version = \"1\", optional = true }"))
                .dev("net = { version = \"1\", features = [\"tls\"] }");
        let selected: FeatureSet = ["web".parse().unwrap()].into();
        let root = name("app");
        for tests in [false, true] {
            let roots = [Root {
                name: &root,
                candidate: &world.root,
                features: selected.clone(),
                dev_dependencies: &world.dev,
            }];
            let alone = unified(&roots, 0, tests, None, |name| world.packages.get(name)).unwrap();
            assert_eq!(alone, world.activate(&["web"], tests).unwrap(), "tests: {tests}");
        }
    }

    #[test]
    fn switching_off_the_defaults_of_a_package_without_any_changes_nothing() {
        let off = world(candidate("", "ssl = { version = \"3\", default-features = false }"));
        assert_eq!(off.features(&[], false)[2], "ssl: ");
    }
}
