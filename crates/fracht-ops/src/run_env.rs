//! The variables that the programs and test programs of a graph are
//! started with, and those its bundle's start scripts set: one place for
//! `fracht run`, `fracht test`, `fracht bundle` and `fracht metadata`.

use std::collections::BTreeMap;
use std::ffi::OsString;

use fracht_core::feature::FeatureSet;
use fracht_core::run_env::{self, BundleValue, Declared, MergeError, Merged, VariableName};
use fracht_core::target::{CfgFacts, CompilerKind, Target};

use crate::graph::Graph;
use crate::package::Package;

/// The system and compiler that the `[target.'cfg(…)']` tables are read for.
#[derive(Clone, Copy, Debug)]
pub struct On<'a> {
    pub target: &'a Target,
    pub compiler: CompilerKind,
}

impl<'a> On<'a> {
    pub fn facts(self, features: &'a FeatureSet) -> CfgFacts<'a> {
        CfgFacts { target: self.target, compiler: self.compiler, features }
    }
}

/// `[run.env]` of the packages of `graph` that the programs, or with `tests`
/// the test programs, are built from, merged.
pub fn declared(
    graph: &Graph,
    tests: bool,
    on: On<'_>,
) -> Result<BTreeMap<VariableName, Merged<String>>, MergeError> {
    let declared = of_packages(graph, tests, |package, features| {
        let dir = package.root.to_string_lossy();
        let env = package.manifest.run_env_on(&on.facts(features));
        env.iter().map(|(name, value)| (name.clone(), value.expand(&dir))).collect()
    });
    run_env::merge(&declared, "[run.env]", Clone::clone)
}

/// `[run.env]` of `package` alone, as if it had no dependencies, with the
/// features that are on for it.
pub fn declared_by(
    package: &Package,
    features: &FeatureSet,
    on: On<'_>,
) -> BTreeMap<VariableName, Merged<String>> {
    let manifest = &package.manifest;
    let env = manifest.run_env_on(&on.facts(features));
    run_env::own(&manifest.package.name, &env, &package.root.to_string_lossy())
}

/// `[bundle.env]` of the packages the programs of `graph` are built from, merged.
pub fn bundle(
    graph: &Graph,
    on: On<'_>,
) -> Result<BTreeMap<VariableName, Merged<BundleValue>>, MergeError> {
    let declared = of_packages(graph, false, |package, features| {
        package.manifest.bundle_on(&on.facts(features)).env
    });
    run_env::merge(&declared, "[bundle.env]", |value| value.as_str().to_owned())
}

/// The variables that a program is started with besides fracht's own:
/// `declared` over `generated`, the run environment that Conan generated,
/// but a variable already set in fracht's environment keeps its value.
pub fn of_program(
    declared: &BTreeMap<VariableName, Merged<String>>,
    generated: &[(OsString, OsString)],
) -> Vec<(OsString, OsString)> {
    let is_set = |name: &str| std::env::var_os(name).is_some();
    run_env::program_environment(declared, generated, is_set)
}

fn of_packages<T>(
    graph: &Graph,
    tests: bool,
    values: impl Fn(&Package, &FeatureSet) -> BTreeMap<VariableName, T>,
) -> Vec<Declared<'_, T>> {
    let set = if tests { &graph.test } else { &graph.build };
    let nodes = set.members.iter().zip(&graph.nodes);
    nodes
        .map(|(member, node)| {
            let package = &node.package;
            let Some(member) = member else {
                let name = package.manifest.package.name.as_str();
                return Declared {
                    package: name,
                    values: BTreeMap::new(),
                    dependencies: Vec::new(),
                };
            };
            let dev = if tests { member.dev_dependencies.as_slice() } else { &[] };
            Declared {
                package: package.manifest.package.name.as_str(),
                values: values(package, &member.features),
                dependencies: member.dependencies.iter().chain(dev).copied().collect(),
            }
        })
        .collect()
}
