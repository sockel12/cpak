use std::collections::BTreeMap;

use fracht_core::brand;
use fracht_core::libraries::Decision;
use fracht_core::manifest::ProfileKind;
use fracht_core::metadata::{self, Input};
use fracht_core::run_env::{self, Merged, VariableName};
use fracht_core::target::{Target, TargetName};
use fracht_ops::generate::{Asker, ToolSearch};
use fracht_ops::graph::Graph;
use fracht_ops::package::{self, Package};
use fracht_ops::{conan, graph, pkg_config, script_env};

use crate::libraries::Libraries;
use crate::workspace::{self, FeatureOptions};
use crate::{Context, shell};

#[derive(clap::Args)]
pub struct MetadataArgs {
    /// Give the paths of the release build, in build/release
    #[arg(long)]
    release: bool,
    /// Give the paths of a build for this target, in build/target/<TRIPLE>
    #[arg(long, value_name = "TRIPLE")]
    target: Option<TargetName>,
    #[command(flatten)]
    features: FeatureOptions,
}

pub fn metadata(context: &Context, args: &MetadataArgs) -> crate::Result<()> {
    let package = Package::load(&package::locate(&context.cwd)?)?;
    let lockfile =
        graph::read_lockfile(&package.root.join(brand::LOCK_FILE)).unwrap_or_else(|error| {
            context.shell.warn(format!("{error}\n  the output leaves out `dependencies`"));
            None
        });
    let manifest = &package.manifest;
    let features = manifest.features.select(&manifest.package.name, &args.features.selection())?;
    let profile = if args.release { ProfileKind::Release } else { ProfileKind::Dev };
    let target = args
        .target
        .as_ref()
        .map_or_else(pkg_config::host, |name| Target::from_triple(name.as_str()));
    let generated = match manifest.conan {
        Some(_) => conan::generators_dir(&package.root).into_iter().collect(),
        None => Vec::new(),
    };
    let conan_environment = match manifest.conan {
        Some(_) => conan::run_environment(&package.root).unwrap_or_else(|error| {
            context.shell.warn(format!("{error}\n  the output leaves out `run-environment`"));
            Vec::new()
        }),
        None => Vec::new(),
    };
    let locked = package.root.join(brand::LOCK_FILE).is_file();
    let graph = match (manifest.dependencies.is_empty(), locked) {
        (true, _) => Ok(None),
        (false, false) => Err(format!("{} is missing", brand::LOCK_FILE)),
        (false, true) => match workspace::load_graph_offline(context, &args.features) {
            Ok(graph) => Ok(Some(graph)),
            Err(error) => Err(error.to_string()),
        },
    };
    let declared = declared_run_env(context, &package, &graph)?;
    let libraries = match &graph {
        Ok(Some(graph)) => dependency_libraries(graph),
        _ => BTreeMap::new(),
    };
    let is_set = |name: &str| std::env::var_os(name).is_some();
    let run_environment = run_env::program_environment(&declared, &conan_environment, is_set);
    let run_environment: Vec<(String, String)> =
        run_environment.iter().map(script_env::lossy).collect();
    let mut finder = pkg_config::finder(&target, &generated);
    let name = &manifest.package.name;
    let system_dependencies = metadata::system_dependencies(manifest, |key, dependency| {
        finder.check(name, key, dependency).map_err(|error| error.to_string())
    });
    // Every module a step may read, whatever the target tables say.
    let mut system = manifest.system_dependencies.clone();
    for table in manifest.target.iter() {
        system.extend(table.system_dependencies.clone());
    }
    let path = std::env::var_os("PATH");
    let mut search = ToolSearch { finder: &mut finder, path: path.as_deref() };
    let generate: Vec<_> = package
        .generators
        .iter()
        .map(|generator| {
            let found = search.locate(&Asker {
                step: &generator.name,
                tool: &generator.tool,
                package: name,
                package_dir: &generator.package_dir,
                system: &system,
            });
            (generator.clone(), found.map_err(|error| error.to_string()))
        })
        .collect();
    let metadata = metadata::describe(&Input {
        root: &package.root,
        manifest: &package.manifest,
        sources: &package.sources,
        profile,
        target: args.target.as_ref(),
        features: &features,
        lockfile: lockfile.as_ref(),
        system_dependencies: &system_dependencies,
        run_environment: &run_environment,
        generate: &generate,
        os: target.os,
        libraries: &libraries,
    })?;
    shell::stdout(&metadata.render());
    Ok(())
}

/// How the dependencies with code of their own are built, by name.
fn dependency_libraries(graph: &Graph) -> BTreeMap<String, Decision> {
    let libraries = Libraries::new(graph);
    let with_code = graph.nodes.iter().skip(1).map(|node| &node.package);
    with_code
        .filter(|package| package.may_have_code())
        .filter_map(|package| {
            let name = &package.manifest.package.name;
            Some((name.to_string(), libraries.decision(name)?))
        })
        .collect()
}

/// `[run.env]` as `fracht run` merges it, if the graph loads from Fracht.lock
/// and the sources on this machine; otherwise the root's alone, with a
/// warning that names why `graph` is not there.
fn declared_run_env(
    context: &Context,
    package: &Package,
    graph: &Result<Option<Graph>, String>,
) -> crate::Result<BTreeMap<VariableName, Merged<String>>> {
    let manifest = &package.manifest;
    let reason = match graph {
        Ok(None) => None,
        Ok(Some(graph)) => return workspace::declared_run_env(graph, false),
        Err(reason) => Some(reason),
    };
    if let Some(reason) = reason {
        context.shell.warn(format!(
            "{reason}\n  `run-environment` has the [run.env] of `{}` only, not that of its \
             dependencies; run `{} fetch` to have them",
            manifest.package.name,
            brand::TOOL_NAME
        ));
    }
    let dir = package.root.to_string_lossy();
    let package_name = manifest.package.name.to_string();
    Ok(manifest
        .run
        .env
        .iter()
        .map(|(name, value)| {
            let merged = Merged { value: value.expand(&dir), package: package_name.clone() };
            (name.clone(), merged)
        })
        .collect())
}
