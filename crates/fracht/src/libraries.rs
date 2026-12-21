//! Which packages of a build are shared libraries, decided once for the
//! build from `[libraries]` of the root package and `library` under
//! `[package]` of each package.

use std::collections::{BTreeMap, BTreeSet};

use fracht_core::libraries::{self, Decision, LibrariesTable, Soversion};
use fracht_core::manifest::{Profile, ProfileKind};
use fracht_core::name::PackageName;
use fracht_core::plan::{self, Unit};
use fracht_core::target::Os;
use fracht_ops::graph::{Graph, Origin};

use crate::Context;

/// The decisions for the packages of one graph.
pub struct Libraries {
    root: PackageName,
    table: LibrariesTable,
    /// By package, for every package that the build or the tests reach.
    decisions: BTreeMap<PackageName, Decision>,
    /// Whether some package decided shared may have code to build.
    shared_code: bool,
}

/// The one manifest whose `[libraries]` counts: the root package's.
fn table(graph: &Graph) -> LibrariesTable {
    graph.root().manifest.libraries.clone().unwrap_or_default()
}

impl Libraries {
    pub fn new(graph: &Graph) -> Self {
        let table = table(graph);
        let mut decisions = BTreeMap::new();
        let mut shared_code = false;
        for (index, node) in graph.nodes.iter().enumerate() {
            let member =
                |set: &fracht_ops::graph::Set| set.members.get(index).is_some_and(Option::is_some);
            if !member(&graph.build) && !member(&graph.test) {
                continue;
            }
            let package = &node.package;
            let name = &package.manifest.package.name;
            let own = package.manifest.package.library;
            let decision = table.decide(name, own, node.origin == Origin::Builtin);
            shared_code |= decision.is_shared() && package.may_have_code();
            decisions.insert(name.clone(), decision);
        }
        let root = graph.root().manifest.package.name.clone();
        Self { root, table, decisions, shared_code }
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

    /// Warns about names of `[libraries]` that are no package of the build,
    /// and notes a `[libraries]` of a path dependency, which counts for nothing.
    pub fn warn(&self, context: &Context, graph: &Graph) {
        let packages: BTreeSet<&PackageName> = self.decisions.keys().collect();
        for name in self.table.unused(&packages) {
            context.shell.warn(format!(
                "`{name}` under [libraries] is no package of this build, so it changes nothing\n  \
                 correct the name; a package that a feature or a [target] table leaves out is not built"
            ));
        }
        let with_table = graph.nodes.iter().skip(1).filter(|node| node.origin == Origin::Path);
        for node in with_table.filter(|node| node.package.manifest.libraries.is_some()) {
            let name = &node.package.manifest.package.name;
            context.shell.note(format!(
                "[libraries] of package `{name}` is not used: only the [libraries] of the package \
                 that a command runs in decides\n  \
                 name the packages in the [libraries] of `{}`, or give `{name}` its own \
                 `library = \"shared\"` under [package]",
                self.root
            ));
        }
    }

    /// Marks the units that are built as shared libraries, and refuses
    /// what cannot be built: a shared package with a profile that links
    /// the C++ runtime or everything statically, for a target other than
    /// Linux and macOS, or a static package whose code would be in two
    /// images of one program. `test_root` is the unit of the root as its
    /// tests use it.
    pub fn apply(
        &self,
        context: &Context,
        graph: &Graph,
        units: &mut [Unit],
        test_root: usize,
        profile: (&Profile, ProfileKind),
        target: (&str, Option<Os>),
    ) -> crate::Result<()> {
        let versions: BTreeMap<&PackageName, _> = graph
            .nodes
            .iter()
            .map(|node| {
                (&node.package.manifest.package.name, &node.package.manifest.package.version)
            })
            .collect();
        let mut shared: Vec<(&PackageName, Decision)> = Vec::new();
        let mut warned = BTreeSet::new();
        for unit in units.iter_mut() {
            let Some(name) = unit.name.clone() else { continue };
            let Some(decision) = self.decision(&name).filter(|decision| decision.is_shared())
            else {
                continue;
            };
            if !plan::has_code(unit) {
                let listed = decision.reason == libraries::Reason::Listed;
                if listed && warned.insert(name.clone()) {
                    context.shell.warn(format!(
                        "package `{name}` is named in `shared` under [libraries], but it has no code \
                         of its own, only headers, so it stays a package of headers\n  \
                         remove it from `shared`; what its headers call is linked as its \
                         dependencies are"
                    ));
                }
                continue;
            }
            let Some(version) = versions.get(&name) else { continue };
            unit.shared = Some(Soversion::of(version));
            if let Some((key, _)) = self.decisions.get_key_value(&name)
                && !shared.iter().any(|(known, _)| *known == key)
            {
                shared.push((key, decision));
            }
        }
        shared.sort_by(|a, b| a.0.cmp(b.0));
        let (profile, kind) = profile;
        libraries::check_build(&self.table, &shared, profile.link, kind, target)?;

        let nodes = plan::library_nodes(units);
        let root = self.root.as_str();
        if let Some(duplicate) = libraries::duplicated(&nodes, &[0]) {
            return Err(libraries::duplication_error(&self.table, &duplicate, root, false).into());
        }
        let mut tests = vec![test_root];
        tests.extend(units.get(test_root).iter().flat_map(|unit| unit.dev_dependencies.iter()));
        if let Some(duplicate) = libraries::duplicated(&nodes, &tests) {
            return Err(libraries::duplication_error(&self.table, &duplicate, root, true).into());
        }
        Ok(())
    }
}
