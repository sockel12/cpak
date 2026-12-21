use std::collections::{BTreeMap, BTreeSet};

use fracht_core::brand;
use fracht_core::lockfile::Lockfile;
use fracht_core::manifest::ProfileKind;
use fracht_core::metadata::{self, Input, WorkspaceInput, WorkspaceMetadata};
use fracht_core::name::PackageName;
use fracht_core::run_env::{self, Merged, VariableName};
use fracht_core::target::{Target, TargetName};
use fracht_ops::generate::{Asker, ToolSearch};
use fracht_ops::package::Package;
use fracht_ops::workspace::{self, Found, Workspace};
use fracht_ops::{conan, graph, pkg_config, script_env};

use crate::build_session::{self, FeatureOptions, PackageSelection, Scope};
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
                    let input = WorkspaceInput { root: &workspace.root, members: &members };
                    let described = metadata::describe_workspace(&input)?;
                    shell::stdout(&WorkspaceMetadata::new(described).render());
                    return Ok(());
                }
            };
            (Package::load(&dir)?, Some(workspace))
        }
    };
    let top = workspace.as_ref().map_or(&package.root, |workspace| &workspace.root).clone();
    let conan = match &workspace {
        Some(workspace) => workspace.root_tables.conan.clone(),
        None => package.manifest.conan.clone(),
    };
    let members = workspace.as_deref().map(members_of).transpose()?;
    let workspace_input = workspace
        .as_ref()
        .zip(members.as_ref())
        .map(|(workspace, members)| WorkspaceInput { root: &workspace.root, members });
    let lockfile = graph::read_lockfile(&top.join(brand::LOCK_FILE)).unwrap_or_else(|error| {
        context.shell.warn(format!("{error}\n  the output leaves out `dependencies`"));
        None
    });
    // The lockfile of a workspace holds every member's packages; a member has those of its graph.
    let lockfile = match (lockfile, &workspace) {
        (Some(lockfile), Some(_)) => match reached(context, &package, &args.features) {
            Ok(names) => Some(Lockfile::new(
                lockfile
                    .packages
                    .into_iter()
                    .filter(|locked| names.contains(&locked.name))
                    .collect(),
            )),
            Err(error) => {
                context.shell.warn(format!("{error}\n  the output leaves out `dependencies`"));
                None
            }
        },
        (lockfile, _) => lockfile,
    };
    let manifest = &package.manifest;
    let features = manifest.features.select(&manifest.package.name, &args.features.selection())?;
    let profile = if args.release { ProfileKind::Release } else { ProfileKind::Dev };
    let target = args
        .target
        .as_ref()
        .map_or_else(pkg_config::host, |name| Target::from_triple(name.as_str()));
    let generated = match conan {
        Some(_) => conan::generators_dir(&top).into_iter().collect(),
        None => Vec::new(),
    };
    let conan_environment = match conan {
        Some(_) => conan::run_environment(&top).unwrap_or_else(|error| {
            context.shell.warn(format!("{error}\n  the output leaves out `run-environment`"));
            Vec::new()
        }),
        None => Vec::new(),
    };
    let declared =
        declared_run_env(context, &package, top.join(brand::LOCK_FILE).is_file(), &args.features)?;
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
        workspace: workspace_input.as_ref(),
    })?;
    shell::stdout(&metadata.render());
    Ok(())
}

/// `[run.env]` as `fracht run` merges it, if the graph loads from Fracht.lock
/// and the sources on this machine; otherwise the root's alone, with a warning.
fn declared_run_env(
    context: &Context,
    package: &Package,
    locked: bool,
    features: &FeatureOptions,
) -> crate::Result<BTreeMap<VariableName, Merged<String>>> {
    let manifest = &package.manifest;
    let reason = if manifest.dependencies.is_empty() {
        None
    } else if !locked {
        Some(format!("{} is missing", brand::LOCK_FILE))
    } else {
        let name = manifest.package.name.clone();
        let selection = PackageSelection { packages: vec![name], workspace: false };
        let graphs = Scope::find(context, &selection)
            .and_then(|scope| build_session::load_graphs_offline(context, &scope, features));
        match graphs.map(|graphs| graphs.into_iter().next()) {
            Ok(Some(graph)) => return build_session::declared_run_env(&graph, false),
            Ok(None) => None,
            Err(error) => Some(error.to_string()),
        }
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

/// The packages that the graph of a member of a workspace reaches, other
/// members among them, without the member itself.
fn reached(
    context: &Context,
    package: &Package,
    features: &FeatureOptions,
) -> crate::Result<BTreeSet<PackageName>> {
    let name = package.manifest.package.name.clone();
    let selection = PackageSelection { packages: vec![name], workspace: false };
    let scope = Scope::find(context, &selection)?;
    let graphs = build_session::load_graphs_offline(context, &scope, features)?;
    Ok(graphs
        .iter()
        .flat_map(|graph| graph.nodes.iter().skip(1))
        .map(|node| node.package.manifest.package.name.clone())
        .collect())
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
