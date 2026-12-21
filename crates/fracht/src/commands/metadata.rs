use fracht_core::brand;
use fracht_core::manifest::ProfileKind;
use fracht_core::metadata::{self, Input};
use fracht_core::target::{Target, TargetName};
use fracht_ops::package::{self, Package};
use fracht_ops::{graph, pkg_config};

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
    let mut finder = pkg_config::finder(&target);
    let name = &manifest.package.name;
    let system_dependencies = metadata::system_dependencies(manifest, |key, dependency| {
        finder.check(name, key, dependency).map_err(|error| error.to_string())
    });
    let metadata = metadata::describe(&Input {
        root: &package.root,
        manifest: &package.manifest,
        sources: &package.sources,
        profile,
        target: args.target.as_ref(),
        features: &features,
        lockfile: lockfile.as_ref(),
        system_dependencies: &system_dependencies,
    })?;
    shell::stdout(&metadata.render());
    Ok(())
}
