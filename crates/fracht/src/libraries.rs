//! The decisions on shared libraries for the graphs of a command, and what
//! a command says about `[libraries]` tables that change nothing.

use std::collections::BTreeSet;

use fracht_core::brand;
use fracht_core::build_libraries::{Candidate, Libraries};
use fracht_core::libraries::LibrariesTable;
use fracht_core::name::PackageName;
use fracht_ops::graph::{self, Graph, Origin, Set};

use crate::Context;
use crate::build_session::Scope;

/// The one manifest whose `[libraries]` counts: the root package's, or in a
/// workspace the top's, for every member alike.
fn table(scope: &Scope) -> LibrariesTable {
    let mut table = scope.root_tables.libraries.clone().unwrap_or_default();
    if let Some(workspace) = &scope.workspace {
        table.manifest = Some(workspace.manifest_path().display().to_string());
    }
    table
}

/// The decisions for the packages of `graph`.
pub fn of(graph: &Graph, scope: &Scope) -> Libraries {
    let reached = |set: &Set, index: usize| set.members.get(index).is_some_and(Option::is_some);
    let candidates: Vec<Candidate<'_>> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let package = &node.package;
            Candidate {
                name: &package.manifest.package.name,
                version: &package.manifest.package.version,
                own: package.manifest.package.library,
                builtin: node.origin == Origin::Builtin,
                may_have_code: package.may_have_code(),
                reached: reached(&graph.build, index) || reached(&graph.test, index),
            }
        })
        .collect();
    Libraries::new(table(scope), &candidates)
}

/// Warns, once for all the graphs of a command, about the names of
/// `[libraries]` that are a package of none of them, and notes each path
/// dependency with a `[libraries]` of its own, which counts for nothing. A
/// member of a workspace is left out: it was warned about as a member.
pub fn warn(context: &Context, graphs: &[Graph], scope: &Scope) {
    let mut unused: Option<BTreeSet<PackageName>> = None;
    let tools = graphs.iter().flat_map(|graph| graph.tools.iter().map(|tool| &tool.graph));
    for graph in graphs.iter().chain(tools) {
        let names = of(graph, scope).unused();
        unused = Some(match unused {
            Some(before) => before.intersection(&names).cloned().collect(),
            None => names,
        });
    }
    let mut unused = unused.unwrap_or_default();
    let place = match &scope.workspace {
        // A name that only a member not selected now uses is no mistake. The
        // lockfile has what the whole workspace resolved to, with every
        // optional package, so it errs on the side of no warning.
        Some(workspace) => {
            let locked =
                graph::read_lockfile(&workspace.root.join(brand::LOCK_FILE)).ok().flatten();
            let packages = locked.iter().flat_map(|lockfile| &lockfile.packages);
            let mut known: BTreeSet<&PackageName> = packages.map(|package| &package.name).collect();
            known.extend(scope.members.iter().map(|member| &member.manifest.package.name));
            unused.retain(|name| !known.contains(name));
            "of any member of the workspace"
        }
        None => "of this build",
    };
    for name in unused {
        context.shell.warn(format!(
            "`{name}` under [libraries] is no package {place}, so it changes nothing\n  \
             correct the name; a package that a feature or a [target] table leaves out is not built"
        ));
    }
    let is_member = |root: &std::path::Path| scope.members.iter().any(|member| member.root == root);
    let mut noted = BTreeSet::new();
    for graph in graphs {
        let path_dependencies =
            graph.nodes.iter().skip(1).filter(|node| node.origin == Origin::Path);
        for node in path_dependencies {
            let package = &node.package;
            let name = &package.manifest.package.name;
            if package.manifest.libraries.is_none()
                || is_member(&package.root)
                || !noted.insert(name.clone())
            {
                continue;
            }
            let decider = match &scope.workspace {
                Some(workspace) => format!(
                    "only the [libraries] at the top of the workspace decides\n  \
                     name the packages in the [libraries] of {}",
                    workspace.manifest_path().display()
                ),
                None => format!(
                    "only the [libraries] of the package that a command runs in decides\n  \
                     name the packages in the [libraries] of `{}`",
                    graph.root().manifest.package.name
                ),
            };
            context.shell.note(format!(
                "[libraries] of package `{name}` is not used: {decider}, or give `{name}` its own \
                 `library = \"shared\"` under [package]"
            ));
        }
    }
}
