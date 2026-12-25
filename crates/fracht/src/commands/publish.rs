use fracht_core::layout;
use fracht_core::manifest::{DependencyKind, DependencySource};
use fracht_core::name::{PackageName, RegistryName};
use fracht_core::settings::DEFAULT_REGISTRY;
use fracht_core::version::Version;
use fracht_core::{archive, brand};
use fracht_ops::fsx;
use fracht_ops::package;
use fracht_ops::publish::{self, Packed};
use fracht_ops::registry::RegistryError;

use crate::graphs::{self, NetworkOptions};
use crate::scope;
use crate::{Context, shell};

#[derive(clap::Args)]
pub struct PackageArgs {
    /// Only print the files that would be packaged
    #[arg(long)]
    list: bool,
    /// Also print the line that describes this version in a registry's index
    #[arg(long)]
    index_line: bool,
    /// The member of the workspace to package
    #[arg(short = 'p', long = "package", value_name = "MEMBER")]
    member: Option<PackageName>,
}

#[derive(clap::Args)]
pub struct PublishArgs {
    /// The registry to publish to, as named in config.toml
    #[arg(long, value_name = "NAME", default_value = DEFAULT_REGISTRY)]
    registry: RegistryName,
    /// Do everything except the upload
    #[arg(long)]
    dry_run: bool,
    /// The member of the workspace to publish
    #[arg(short = 'p', long = "package", value_name = "MEMBER")]
    member: Option<PackageName>,
    #[command(flatten)]
    network: NetworkOptions,
}

#[derive(clap::Args)]
pub struct YankArgs {
    /// The version to take out of circulation
    version: Version,
    /// The package, if not the one in this directory
    #[arg(long, value_name = "NAME")]
    package: Option<PackageName>,
    /// Put the version back into circulation
    #[arg(long)]
    undo: bool,
    /// The registry the version is in, as named in config.toml
    #[arg(long, value_name = "NAME", default_value = DEFAULT_REGISTRY)]
    registry: RegistryName,
    #[command(flatten)]
    network: NetworkOptions,
}

pub fn package(context: &Context, args: &PackageArgs) -> crate::Result<()> {
    let (dir, root) = scope::root_package(context, args.member.as_ref(), "package")?;
    root.check_tests()?;
    let packed = publish::pack(&root)?;
    packed.notes.iter().for_each(|note| context.shell.note(note));
    if args.list {
        for file in &packed.files {
            if !shell::stdout(&format!("{file}\n")) {
                break;
            }
        }
        return Ok(());
    }
    let Packed { archive, entry, files, .. } = &packed;
    let file_name = archive::file_name(&entry.name, &entry.vers);
    let path = dir.join(layout::BUILD_DIR).join(layout::PACKAGE_OUTPUT_DIR).join(file_name);
    fsx::replace(&path, archive)?;
    context.shell.status(
        "Packaged",
        format!(
            "{} file{}, {} bytes, sha256 {} into {}",
            files.len(),
            if files.len() == 1 { "" } else { "s" },
            archive.len(),
            entry.sha256,
            path.display()
        ),
    );
    if args.index_line {
        let _ = shell::stdout(&format!("{}\n", entry.to_line()));
    }
    Ok(())
}

pub fn publish(context: &Context, args: &PublishArgs) -> crate::Result<()> {
    let (dir, root) = scope::root_package(context, args.member.as_ref(), "publish")?;
    root.check_tests()?;
    let Packed { archive, entry, notes, .. } = publish::pack(&root)?;
    notes.iter().for_each(|note| context.shell.note(note));
    let entry = entry.published_to(&args.registry);
    let session = graphs::open_session(context, Some(&dir), &args.network)?;
    let registry =
        session.registry(&args.registry).ok_or_else(|| RegistryError::NotConfigured {
            registry: args.registry.to_string(),
            package: entry.name.clone(),
        })?;

    // A registry with a publish API writes the index line from the manifest in the archive.
    let unnamed: std::collections::BTreeSet<&str> = root
        .manifest
        .dependency_entries(DependencyKind::Normal)
        .filter(|entry| {
            matches!(entry.dependency.source, DependencySource::Registry { registry: None, .. })
        })
        .map(|entry| entry.name.as_str())
        .collect();
    if args.registry != DEFAULT_REGISTRY && !unnamed.is_empty() {
        context.shell.note(format!(
            "the index line names registry `{DEFAULT_REGISTRY}` for {}; if registry `{}` writes \
             its index lines itself, as fracht-registry does, its users look for them in `{}` \
             instead: write registry = \"{DEFAULT_REGISTRY}\" for them in {} to prevent that",
            unnamed.into_iter().collect::<Vec<_>>().join(", "),
            args.registry,
            args.registry,
            brand::MANIFEST_FILE
        ));
    }
    let subject = format!("{} {} to registry `{}`", entry.name, entry.vers, args.registry);
    if args.dry_run {
        context.shell.status("Skipped", format!("upload of {subject} (dry run)"));
        return Ok(());
    }
    let written = registry.publish(&entry, &archive)?;
    if written.resumed {
        context.shell.note(format!(
            "an earlier publish of {} {} had stopped before its archive was uploaded; this one finished it",
            entry.name, entry.vers
        ));
    }
    note_rewrites(context, &entry.name, written.rewrites);
    context.shell.status("Published", subject);
    Ok(())
}

fn note_rewrites(context: &Context, name: &PackageName, rewrites: u32) {
    if rewrites > 0 {
        context.shell.note(format!(
            "another publish or yank of {name} wrote the registry at the same moment; \
             fracht read it again and wrote it {rewrites} more time{}",
            if rewrites == 1 { "" } else { "s" }
        ));
    }
}

pub fn yank(context: &Context, args: &YankArgs) -> crate::Result<()> {
    let name = match &args.package {
        Some(name) => name.clone(),
        None => scope::root_package(context, None, "yank")?.1.manifest.package.name,
    };
    // Naming the package makes the command usable outside of any package.
    let project = match fracht_ops::workspace::find(&context.cwd) {
        Ok(fracht_ops::workspace::Found::Package(dir)) => Some(dir),
        Ok(fracht_ops::workspace::Found::Workspace { workspace, .. }) => Some(workspace.root),
        Err(_) => package::locate(&context.cwd).ok(),
    };
    let session = graphs::open_session(context, project.as_deref(), &args.network)?;
    let registry = session.registry(&args.registry).ok_or_else(|| {
        RegistryError::NotConfigured { registry: args.registry.to_string(), package: name.clone() }
    })?;
    let written = registry.set_yanked(&name, &args.version, !args.undo)?;
    note_rewrites(context, &name, written.rewrites);
    let verb = if args.undo { "Restored" } else { "Yanked" };
    context.shell.status(verb, format!("{name} {} in registry `{}`", args.version, args.registry));
    if !args.undo {
        context.shell.note(
            "projects that have it in their lockfile keep building; it is no longer chosen anew",
        );
    }
    Ok(())
}
