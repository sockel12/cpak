use fracht_core::brand;
use fracht_core::manifest::ProfileKind;
use fracht_core::metadata::{self, Input};
use fracht_core::target::TargetName;
use fracht_ops::graph;
use fracht_ops::package::{self, Package};

use crate::{Context, shell};

#[derive(clap::Args)]
pub struct MetadataArgs {
    /// Give the paths of the release build, in build/release
    #[arg(long)]
    release: bool,
    /// Give the paths of a build for this target, in build/target/<TRIPLE>
    #[arg(long, value_name = "TRIPLE")]
    target: Option<TargetName>,
}

pub fn metadata(context: &Context, args: &MetadataArgs) -> crate::Result<()> {
    let package = Package::load(&package::locate(&context.cwd)?)?;
    let lockfile =
        graph::read_lockfile(&package.root.join(brand::LOCK_FILE)).unwrap_or_else(|error| {
            context.shell.warn(format!("{error}\n  the output leaves out `dependencies`"));
            None
        });
    let profile = if args.release { ProfileKind::Release } else { ProfileKind::Dev };
    let metadata = metadata::describe(&Input {
        root: &package.root,
        manifest: &package.manifest,
        sources: &package.sources,
        profile,
        target: args.target.as_ref(),
        lockfile: lockfile.as_ref(),
    })?;
    shell::stdout(&metadata.render());
    Ok(())
}
