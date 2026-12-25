use std::collections::{BTreeMap, BTreeSet};

use fracht_core::brand;
use fracht_core::feature::FeatureSet;
use fracht_core::generate::{StepTool, ToolKind};
use fracht_core::layout;
use fracht_core::libraries::Decision;
use fracht_core::lockfile::Lockfile;
use fracht_core::manifest::ProfileKind;
use fracht_core::metadata::{self, Input, WorkspaceInput, WorkspaceMetadata};
use fracht_core::name::PackageName;
use fracht_core::run_env::{Merged, VariableName};
use fracht_core::target::{Target, TargetName};
use fracht_core::workspace::RootTables;
use fracht_ops::conan::Environments;
use fracht_ops::generate::{Asker, ToolSearch};
use fracht_ops::graph::Graph;
use fracht_ops::package::Package;
use fracht_ops::workspace::{self, Found, Workspace};
use fracht_ops::{conan, graph, pkg_config, run_env, script_env};

use crate::error::CliError;
use crate::graphs::{self, FeatureOptions};
use crate::scope::{PackageSelection, Scope};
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
    /// The member of the workspace to describe
    #[arg(short = 'p', long = "package", value_name = "MEMBER")]
    member: Option<PackageName>,
}

pub fn metadata(context: &Context, args: &MetadataArgs) -> crate::Result<()> {
    let (package, workspace) = match workspace::find(&context.cwd)? {
        Found::Package(dir) => (Package::load(&dir)?, None),
        Found::Workspace { workspace, started_in } => {
            let dir = match (&args.member, started_in) {
                (Some(name), _) => {
                    let scope = Scope::find(
                        context,
                        &PackageSelection { packages: vec![name.clone()], workspace: false },
                    )?;
                    scope.one("metadata")?.root.clone()
                }
                (None, Some(dir)) => dir,
                (None, None) if workspace.top_is_package => workspace.root.clone(),
                (None, None) => {
                    let members = members_of(&workspace)?;
                    let input = WorkspaceInput {
                        root: &workspace.root,
                        members: &members,
                        libraries: workspace.root_tables.libraries.as_ref(),
                    };
                    let described = metadata::describe_workspace(&input)?;
                    shell::stdout(&WorkspaceMetadata::new(described).render());
                    return Ok(());
                }
            };
            (Package::load(&dir)?, Some(workspace))
        }
    };
    let top = workspace.as_ref().map_or(&package.root, |workspace| &workspace.root).clone();
    let members = workspace.as_deref().map(members_of).transpose()?;
    let workspace_input =
        workspace.as_ref().zip(members.as_ref()).map(|(workspace, members)| WorkspaceInput {
            root: &workspace.root,
            members,
            libraries: workspace.root_tables.libraries.as_ref(),
        });
    let lockfile = graph::read_lockfile(&top.join(brand::LOCK_FILE)).unwrap_or_else(|error| {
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
    // This command asks for no compiler: a condition on `compiler` reads as for the usual one.
    let on = run_env::On { target: &target, compiler: target.usual_compiler() };
    let machines = graphs::known_machines(args.target.as_ref());
    let root_features = match &workspace {
        Some(workspace) if workspace.root != package.root => Default::default(),
        _ => features.clone(),
    };
    let conan = match &workspace {
        Some(workspace) => workspace.root_tables.conan_on(&on.facts(&root_features)),
        None => RootTables::from(&package.manifest).conan_on(&on.facts(&root_features)),
    };
    let conan_dir = layout::conan_dir(&top, args.target.as_ref());
    let generated = match conan {
        Some(_) => conan::generators_dir(&conan_dir).into_iter().collect(),
        None => Vec::new(),
    };
    let environments = match &conan {
        Some(_) => conan::environments(&conan_dir).unwrap_or_else(|error| {
            context.shell.warn(format!("{error}\n  the output leaves out `run-environment`"));
            Environments::default()
        }),
        None => Environments::default(),
    };
    let without_install = conan
        .as_ref()
        .is_some_and(|table| !conan::has_current_install(&top, args.target.as_ref(), table));
    let locked = top.join(brand::LOCK_FILE).is_file();
    let no_dependencies =
        manifest.dependency_entries(fracht_core::manifest::DependencyKind::Normal).next().is_none();
    // A member needs its graph even without dependencies: the lockfile holds every member's.
    let graph: crate::Result<_> = match (no_dependencies && workspace.is_none(), locked) {
        (true, _) => Ok(None),
        (false, false) if no_dependencies => Ok(None),
        (false, false) => Err(Box::new(CliError::NoLockfile)),
        (false, true) => load_graph(context, &package, &args.features, &machines).map(Some),
    };
    let lockfile = match (lockfile, &workspace, &graph) {
        (Some(lockfile), Some(_), Ok(Some((graph, _)))) => Some(reached(lockfile, graph)),
        (Some(_), Some(_), Err(error)) => {
            context.shell.warn(format!("{error}\n  the output leaves out `dependencies`"));
            None
        }
        (lockfile, _, _) => lockfile,
    };
    // In a workspace the other members may ask for more of the package.
    let unified = match &graph {
        Ok(Some((graph, _))) => graph.build.members.first().cloned().flatten(),
        _ => None,
    };
    let features = unified.map_or(features, |member| member.features);
    let declared = declared_run_env(context, &package, &graph, &features, on)?;
    let libraries = match &graph {
        Ok(Some((graph, scope))) => dependency_libraries(graph, scope),
        _ => BTreeMap::new(),
    };
    let run_environment = run_env::of_program(&declared, &environments.run);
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
    let path = environments.tools.path(std::env::var_os("PATH"));
    let mut search = ToolSearch { finder: &mut finder, path: path.as_deref(), without_install };
    let on_target = package.for_target(&on.facts(&features));
    let generate: Vec<_> = on_target
        .generators
        .iter()
        .map(|generator| {
            if let ToolKind::Built(bin) = generator.tool.kind() {
                let package = bin.package.to_string();
                return (generator.clone(), Ok(StepTool::Built { package }));
            }
            let found = search.locate(&Asker {
                step: &generator.name,
                tool: &generator.tool,
                package: name,
                package_dir: &generator.package_dir,
                system: &system,
            });
            (generator.clone(), found.map(StepTool::Found).map_err(|error| error.to_string()))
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
        workspace: workspace_input.as_ref(),
        os: target.os,
        libraries: &libraries,
        platform: &machines.target,
    })?;
    shell::stdout(&metadata.render());
    Ok(())
}

/// How the dependencies with code of their own are built, by name.
fn dependency_libraries(graph: &Graph, scope: &Scope) -> BTreeMap<String, Decision> {
    let libraries = crate::libraries::of(graph, scope);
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
    graph: &crate::Result<Option<(Graph, Scope)>>,
    features: &FeatureSet,
    on: run_env::On<'_>,
) -> crate::Result<BTreeMap<VariableName, Merged<String>>> {
    let manifest = &package.manifest;
    let reason = match graph {
        Ok(None) => None,
        Ok(Some((graph, _))) => return Ok(run_env::declared(graph, false, on)?),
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
    Ok(run_env::declared_by(package, features, on))
}

/// The graph of the package as `fracht run --offline --locked` loads it,
/// with the scope whose root tables decide for it.
fn load_graph(
    context: &Context,
    package: &Package,
    features: &FeatureOptions,
    machines: &graph::Known,
) -> crate::Result<(Graph, Scope)> {
    let name = package.manifest.package.name.clone();
    let selection = PackageSelection { packages: vec![name], workspace: false };
    let scope = Scope::find(context, &selection)?;
    let graphs = graphs::load_graphs_offline(context, &scope, features, machines)?;
    let graph = graphs.into_iter().next().ok_or(CliError::NoGraph)?;
    Ok((graph, scope))
}

/// The packages of a workspace's lockfile that the graph of one member
/// reaches, other members among them, without the member itself.
fn reached(lockfile: Lockfile, graph: &Graph) -> Lockfile {
    let names: BTreeSet<&PackageName> =
        graph.nodes.iter().skip(1).map(|node| &node.package.manifest.package.name).collect();
    Lockfile::new(
        lockfile.packages.into_iter().filter(|locked| names.contains(&locked.name)).collect(),
    )
}

/// The members of a workspace by name and directory, as their manifests name them.
fn members_of(workspace: &Workspace) -> crate::Result<Vec<(String, std::path::PathBuf)>> {
    let mut members = Vec::new();
    for dir in &workspace.members {
        let package = Package::load(dir)?;
        members.push((package.manifest.package.name.to_string(), dir.clone()));
    }
    Ok(members)
}
