//! Which packages a build reaches and which of their features are on: one
//! set of features per package, the union of what everything that uses it
//! asks for, plus its defaults unless every user switches them off.

use std::collections::{BTreeMap, BTreeSet};

use crate::feature::{self, FeatureEntry, FeatureName, FeatureSet, listed};
use crate::name::PackageName;
use crate::resolve::{Candidate, Requirement};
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
    #[error(
        "`{dependent}` switches off the default features of `{package}`, which has none\n  \
         `{package}` declares no feature `default`; remove `default-features = false` from the dependency"
    )]
    NoDefaults { dependent: PackageName, package: PackageName },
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

/// The packages that `root` reaches with the features in `selected` on, and
/// with `dev_dependencies` if they are given. `lookup` gives the chosen
/// version of every other package.
pub fn activate<'a>(
    root: &'a PackageName,
    candidate: &'a Candidate,
    selected: &FeatureSet,
    dev_dependencies: Option<&'a [Requirement]>,
    lookup: impl Fn(&PackageName) -> Option<&'a Candidate>,
) -> Result<Activation, ActivationError> {
    let find = |name: &PackageName| -> Result<&'a Candidate, ActivationError> {
        if name == root {
            return Ok(candidate);
        }
        lookup(name).ok_or_else(|| ActivationError::Unresolved(name.clone()))
    };
    let mut activation = Activation::default();
    activation.packages.insert(root.clone(), Active::default());
    let mut expanded = BTreeSet::from([root.clone()]);
    let mut steps: Vec<Step> = Vec::new();
    let required = |dependent: &PackageName, candidate: &'a Candidate| {
        let required = candidate.dependencies.iter().filter(|requirement| !requirement.optional);
        let dependent = dependent.clone();
        required.map(move |requirement| Step::Use {
            dependent: dependent.clone(),
            requirement,
            dev: false,
        })
    };
    let uses = dev_dependencies.into_iter().flatten();
    steps.extend(uses.map(|requirement| Step::Use {
        dependent: root.clone(),
        requirement,
        dev: true,
    }));
    steps.extend(required(root, candidate));
    steps.extend(selected.iter().map(|feature| Step::Feature {
        package: root.clone(),
        feature: feature.clone(),
        asker: Asker::Quiet,
    }));
    steps.reverse();

    while let Some(step) = steps.pop() {
        match step {
            Step::Use { dependent, requirement, dev } => {
                let name = &requirement.name;
                let used = find(name)?;
                let declares_default = used.features.contains(feature::DEFAULT);
                if !requirement.default_features && !declares_default {
                    return Err(ActivationError::NoDefaults {
                        dependent: dependent.clone(),
                        package: name.clone(),
                    });
                }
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
                    for requirement in owner.dependencies.iter().filter(|r| r.name == *dependency) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::testing::parse_with;

    fn name(text: &str) -> PackageName {
        text.parse().unwrap()
    }

    /// A version 1.0.0 with the `[features]` and `[dependencies]` given.
    fn candidate(features: &str, dependencies: &str) -> Candidate {
        let manifest =
            parse_with(&format!("[features]\n{features}\n[dependencies]\n{dependencies}\n"))
                .unwrap();
        Candidate {
            version: "1.0.0".parse().unwrap(),
            cxx_std: None,
            dependencies: manifest
                .dependencies
                .iter()
                .map(|(name, dependency)| Requirement::of(name, dependency))
                .collect(),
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
            let root = name("app");
            let selected: FeatureSet =
                selected.iter().map(|feature| feature.parse().unwrap()).collect();
            let dev = dev.then_some(self.dev.as_slice());
            activate(&root, &self.root, &selected, dev, |name| self.packages.get(name))
        }

        /// `package: feature, feature` for every package but the root, with
        /// `(off)` for those not reached.
        fn features(&self, selected: &[&str], dev: bool) -> Vec<String> {
            let activation = self.activate(selected, dev).unwrap();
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
        let off = world(candidate("", "ssl = { version = \"3\", default-features = false }"));
        assert_eq!(
            off.activate(&[], false).unwrap_err(),
            ActivationError::NoDefaults { dependent: name("app"), package: name("ssl") }
        );
    }
}
