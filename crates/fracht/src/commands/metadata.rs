use fracht_core::brand;
use fracht_core::manifest::ProfileKind;
use fracht_core::metadata::{self, Input};
use fracht_core::target::{Target, TargetName};
use fracht_ops::generate::{Asker, ToolSearch};
use fracht_ops::package::{self, Package};
use fracht_ops::{conan, graph, pkg_config, script_env};

use crate::workspace::FeatureOptions;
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
    let run_environment = match manifest.conan {
        Some(_) => conan::run_environment(&package.root).unwrap_or_else(|error| {
            context.shell.warn(format!("{error}\n  the output leaves out `run-environment`"));
            Vec::new()
        }),
        None => Vec::new(),
    };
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
    })?;
    shell::stdout(&metadata.render());
    Ok(())
}
