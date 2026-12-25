//! The packages whose programs `[[generate]]` steps run: every
//! build-dependency of a package that a build reaches, also of one that
//! only another tool reaches. Each is built once per build, with the union
//! of the features its dependents ask for, as the root of a build of its
//! own, before the steps that run its programs.

use std::collections::{BTreeMap, BTreeSet};

use crate::activate::{self, Activation, ActivationError};
use crate::feature::{self, FeatureSet};
use crate::name::PackageName;
use crate::resolve::{Candidate, Requirement};
use crate::target::Platform;

/// The build of one tool package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolBuild {
    pub tool: PackageName,
    /// What its build reaches, the tool itself included.
    pub activation: Activation,
    /// The tools that the steps of these packages run, which are built first.
    pub needs: BTreeSet<PackageName>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ToolError {
    #[error(
        "a tool of [[generate]] steps would have to be built before itself:\n{}  \
         a tool is built before the steps that run it; remove one of these build-dependencies, \
         or the dependency that leads to it",
        .0.iter().map(|line| format!("  {line}\n")).collect::<String>()
    )]
    Cycle(Vec<String>),
    #[error(transparent)]
    Activation(#[from] ActivationError),
}

/// The machines whose conditions decide which dependencies count: the one
/// the build is for, and the one that builds, for which the tools are
/// built. `None` takes every condition as holding.
#[derive(Clone, Copy, Debug, Default)]
pub struct Machines<'p> {
    pub target: Option<&'p Platform>,
    pub host: Option<&'p Platform>,
}

/// The build-dependencies of `candidate` that count where it is built.
fn holding<'a>(
    candidate: &'a Candidate,
    platform: Option<&'a Platform>,
) -> impl Iterator<Item = &'a Requirement> {
    candidate.build_dependencies.iter().filter(move |r| r.holds_on(platform))
}

/// Whether a package in `reached`, built for `target`, has a
/// build-dependency that counts there, so that a tool is built at all.
pub fn runs_tools<'a, 'r>(
    reached: impl IntoIterator<Item = &'r PackageName>,
    target: Option<&Platform>,
    lookup: impl Fn(&PackageName) -> Option<&'a Candidate>,
) -> bool {
    let mut reached = reached.into_iter().filter_map(lookup);
    reached.any(|candidate| holding(candidate, target).next().is_some())
}

/// The builds of the tools that the packages in `reached`, which are built
/// for the target, need, directly or through other tools, those needed
/// first. A build-dependency counts where the condition of its entry holds
/// for the machine its dependent is built for, and a tool's own
/// dependencies where they hold for the machine that builds. `lookup`
/// gives the chosen version of every package.
pub fn tool_builds<'a, 'r>(
    reached: impl IntoIterator<Item = &'r PackageName>,
    machines: Machines<'_>,
    lookup: impl Fn(&PackageName) -> Option<&'a Candidate> + Copy,
) -> Result<Vec<ToolBuild>, ToolError> {
    let find =
        |name: &PackageName| lookup(name).ok_or_else(|| ActivationError::Unresolved(name.clone()));
    let mut requests: BTreeMap<PackageName, Vec<&'a Requirement>> = BTreeMap::new();
    let mut recorded: BTreeSet<(PackageName, bool)> = BTreeSet::new();
    let mut pending: Vec<(PackageName, bool)> =
        reached.into_iter().map(|name| (name.clone(), false)).collect();
    let mut builds: BTreeMap<PackageName, (Activation, usize)> = BTreeMap::new();
    loop {
        while let Some((name, on_host)) = pending.pop() {
            if !recorded.insert((name.clone(), on_host)) {
                continue;
            }
            let platform = if on_host { machines.host } else { machines.target };
            for requirement in find(&name)?.build_dependencies.iter() {
                if requirement.holds_on(platform) {
                    requests.entry(requirement.name.clone()).or_default().push(requirement);
                }
            }
        }
        let changed = requests.iter().find(|(tool, asked)| {
            builds.get(*tool).is_none_or(|(_, counted)| *counted != asked.len())
        });
        let Some((tool, asked)) = changed else { break };
        let (tool, counted) = (tool.clone(), asked.len());
        let candidate = find(&tool)?;
        let shorter = |name: &PackageName| lookup(name);
        let selected = selected(asked);
        let activation =
            activate::activate(&tool, candidate, &selected, None, machines.host, shorter)?;
        pending.extend(activation.packages.keys().map(|name| (name.clone(), true)));
        builds.insert(tool, (activation, counted));
    }
    let mut ordered = Vec::new();
    for (tool, (activation, _)) in builds {
        let mut needs = BTreeSet::new();
        for package in activation.packages.keys() {
            let candidate = find(package)?;
            needs.extend(holding(candidate, machines.host).map(|r| r.name.clone()));
        }
        ordered.push(ToolBuild { tool, activation, needs });
    }
    refuse_cycles(&ordered, machines.host, lookup)?;
    Ok(needed_first(ordered))
}

/// The features a build of the tool switches on: those that its
/// dependents ask for, and its defaults unless all of them switch them off.
fn selected(asked: &[&Requirement]) -> FeatureSet {
    let mut features: FeatureSet =
        asked.iter().flat_map(|requirement| requirement.features.iter().cloned()).collect();
    if asked.iter().any(|requirement| requirement.default_features) {
        features.extend(feature::DEFAULT.parse().ok());
    }
    features
}

fn refuse_cycles<'a>(
    builds: &[ToolBuild],
    host: Option<&Platform>,
    lookup: impl Fn(&PackageName) -> Option<&'a Candidate>,
) -> Result<(), ToolError> {
    let index_of = |name: &PackageName| builds.iter().position(|build| build.tool == *name);
    let successors: Vec<Vec<usize>> =
        builds.iter().map(|build| build.needs.iter().filter_map(index_of).collect()).collect();
    let Some(cycle) = crate::cycle::find(&successors) else { return Ok(()) };
    let lines = cycle
        .windows(2)
        .map(|pair| {
            let (build, next) = (&builds[pair[0]], &builds[pair[1]].tool);
            let runs = |package: &&PackageName| {
                lookup(package).is_some_and(|candidate| {
                    holding(candidate, host).any(|requirement| requirement.name == *next)
                })
            };
            let through = build.activation.packages.keys().find(runs);
            match through {
                Some(package) if *package == build.tool => {
                    format!("`{}` has `{next}` under [build-dependencies]", build.tool)
                }
                Some(package) => format!(
                    "building `{}` needs `{package}`, which has `{next}` under [build-dependencies]",
                    build.tool
                ),
                None => format!("building `{}` needs `{next}`", build.tool),
            }
        })
        .collect();
    Err(ToolError::Cycle(lines))
}

/// The builds, each after those it needs; among those that are ready at
/// once, by name.
fn needed_first(mut pending: Vec<ToolBuild>) -> Vec<ToolBuild> {
    let mut ordered: Vec<ToolBuild> = Vec::new();
    while !pending.is_empty() {
        let ready = pending.iter().position(|build| {
            build.needs.iter().all(|need| ordered.iter().any(|done| done.tool == *need))
        });
        // Without a cycle one is always ready; the rest keep their order otherwise.
        let at = ready.unwrap_or(0);
        ordered.push(pending.remove(at));
    }
    ordered
}

/// The tools that the packages in `reached`, built for `target`, need,
/// directly or through other tools, of `builds`.
pub fn needed_by<'a, 'r>(
    reached: impl IntoIterator<Item = &'r PackageName>,
    builds: &[ToolBuild],
    target: Option<&Platform>,
    lookup: impl Fn(&PackageName) -> Option<&'a Candidate>,
) -> BTreeSet<PackageName> {
    let mut needed = BTreeSet::new();
    let mut pending: Vec<PackageName> = reached
        .into_iter()
        .filter_map(&lookup)
        .flat_map(|candidate| holding(candidate, target).map(|r| r.name.clone()))
        .collect();
    while let Some(tool) = pending.pop() {
        if !needed.insert(tool.clone()) {
            continue;
        }
        let build = builds.iter().find(|build| build.tool == tool);
        pending.extend(build.into_iter().flat_map(|build| build.needs.iter().cloned()));
    }
    needed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::DependencyKind;
    use crate::manifest::testing::parse_with;

    fn name(text: &str) -> PackageName {
        text.parse().unwrap()
    }

    /// A version 1.0.0 with the tables given.
    fn candidate(tables: &str) -> Candidate {
        let manifest = parse_with(tables).unwrap();
        Candidate {
            version: "1.0.0".parse().unwrap(),
            cxx_std: None,
            dependencies: manifest.requirements(DependencyKind::Normal),
            build_dependencies: manifest.requirements(DependencyKind::Build),
            features: manifest.features,
            yanked: false,
        }
    }

    struct World(BTreeMap<PackageName, Candidate>);

    impl World {
        fn new(packages: &[(&str, &str)]) -> Self {
            Self(
                packages
                    .iter()
                    .map(|(package, tables)| (name(package), candidate(tables)))
                    .collect(),
            )
        }

        fn builds(&self, reached: &[&str]) -> Result<Vec<ToolBuild>, ToolError> {
            self.builds_on(reached, Machines::default())
        }

        fn builds_on(
            &self,
            reached: &[&str],
            machines: Machines<'_>,
        ) -> Result<Vec<ToolBuild>, ToolError> {
            let reached: Vec<PackageName> = reached.iter().map(|package| name(package)).collect();
            tool_builds(&reached, machines, |package| self.0.get(package))
        }
    }

    fn summary(builds: &[ToolBuild]) -> Vec<String> {
        builds
            .iter()
            .map(|build| {
                let packages: Vec<String> = build
                    .activation
                    .packages
                    .iter()
                    .map(|(package, active)| {
                        let on: Vec<&str> = active.features.iter().map(|f| f.as_str()).collect();
                        if on.is_empty() {
                            package.to_string()
                        } else {
                            format!("{package}[{}]", on.join(","))
                        }
                    })
                    .collect();
                format!("{}: {}", build.tool, packages.join(" "))
            })
            .collect()
    }

    #[test]
    fn a_tool_is_built_with_its_dependencies_and_the_tools_it_needs_come_first() {
        let world = World::new(&[
            ("app", "[dependencies]\nlib = \"1\"\n[build-dependencies]\nschemac = \"1\"\n"),
            ("lib", "[build-dependencies]\nprotoc = \"1\"\n"),
            ("schemac", "[dependencies]\njson = \"1\"\n[build-dependencies]\nprotoc = \"1\"\n"),
            ("protoc", ""),
            ("json", "[features]\nfast = []\n"),
        ]);
        let builds = world.builds(&["app", "lib"]).unwrap();
        assert_eq!(summary(&builds), ["protoc: protoc", "schemac: json schemac"]);
        assert_eq!(builds[1].needs, BTreeSet::from([name("protoc")]));
        let needed = needed_by(&[name("lib")], &builds, None, |package| world.0.get(package));
        assert_eq!(needed, BTreeSet::from([name("protoc")]));
    }

    #[test]
    fn a_tool_gets_the_features_all_its_dependents_ask_for() {
        let world = World::new(&[
            ("app", "[build-dependencies]\ngen = { version = \"1\", features = [\"a\"] }\n"),
            (
                "lib",
                "[build-dependencies]\ngen = { version = \"1\", features = [\"b\"], default-features = false }\n",
            ),
            ("gen", "[features]\ndefault = [\"c\"]\na = []\nb = []\nc = []\n"),
        ]);
        let builds = world.builds(&["app", "lib"]).unwrap();
        assert_eq!(summary(&builds), ["gen: gen[a,b,c,default]"]);
        let off = world.builds(&["lib"]).unwrap();
        assert_eq!(summary(&off), ["gen: gen[b]"]);
    }

    #[test]
    fn a_build_dependency_counts_where_its_dependent_is_built() {
        use crate::target::{CompilerKind, Target};
        let platform = |triple: &str| Platform {
            target: Target::from_triple(triple),
            compiler: CompilerKind::Gcc,
        };
        let (linux, mac) = (platform("x86_64-pc-linux-gnu"), platform("arm64-apple-darwin25.1.0"));
        let world = World::new(&[
            (
                "app",
                "[target.'cfg(os = \"linux\")'.build-dependencies]\ngen = \"1\"\n\
                 [target.'cfg(os = \"macos\")'.build-dependencies]\nmacgen = \"1\"\n",
            ),
            (
                "gen",
                "[target.'cfg(os = \"macos\")'.dependencies]\njson = \"1\"\n\
                 [target.'cfg(os = \"linux\")'.dependencies]\nepoll = \"1\"\n",
            ),
            ("macgen", ""),
            ("json", ""),
            ("epoll", ""),
        ]);
        let machines = Machines { target: Some(&linux), host: Some(&mac) };
        let builds = world.builds_on(&["app"], machines).unwrap();
        assert_eq!(summary(&builds), ["gen: gen json"]);
        let everywhere = world.builds(&["app"]).unwrap();
        assert_eq!(summary(&everywhere), ["gen: epoll gen json", "macgen: macgen"]);
        let needed = needed_by(&[name("app")], &builds, Some(&linux), |p| world.0.get(p));
        assert_eq!(needed, BTreeSet::from([name("gen")]));
        let windows = platform("x86_64-w64-mingw32");
        let runs = |target| runs_tools(&[name("app"), name("json")], target, |p| world.0.get(p));
        assert_eq!((runs(Some(&linux)), runs(Some(&windows)), runs(None)), (true, false, true));
    }

    #[test]
    fn a_tool_that_needs_what_runs_it_is_refused() {
        let world = World::new(&[
            ("app", "[build-dependencies]\ngen = \"1\"\n"),
            ("gen", "[dependencies]\nlib = \"1\"\n"),
            ("lib", "[build-dependencies]\ngen = \"1\"\n"),
        ]);
        let error = world.builds(&["app"]).unwrap_err().to_string();
        assert_eq!(
            error,
            "a tool of [[generate]] steps would have to be built before itself:\n  \
             building `gen` needs `lib`, which has `gen` under [build-dependencies]\n  \
             a tool is built before the steps that run it; remove one of these build-dependencies, \
             or the dependency that leads to it"
        );
        let world = World::new(&[
            ("app", "[build-dependencies]\na = \"1\"\n"),
            ("a", "[build-dependencies]\nb = \"1\"\n"),
            ("b", "[build-dependencies]\na = \"1\"\n"),
        ]);
        let error = world.builds(&["app"]).unwrap_err().to_string();
        assert!(error.contains("`a` has `b` under [build-dependencies]\n  `b` has `a`"), "{error}");
    }
}
