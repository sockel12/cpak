use fracht_core::size;
use fracht_ops::cache::{self, Cleaned};
use fracht_ops::home::{CACHE_MARKER, Home};

use crate::Context;

#[cfg(windows)]
const REMOVE_COMMAND: &str = "rmdir /s /q";
#[cfg(not(windows))]
const REMOVE_COMMAND: &str = "rm -r";

#[derive(clap::Args)]
pub struct CacheArgs {
    #[command(subcommand)]
    command: CacheCommand,
}

#[derive(clap::Subcommand)]
enum CacheCommand {
    /// Remove the downloads and unpacked sources in the home directory
    Clean(CleanArgs),
}

#[derive(clap::Args)]
struct CleanArgs {
    /// Show what would be removed without removing it
    #[arg(long)]
    dry_run: bool,
}

pub fn cache(context: &Context, args: &CacheArgs) -> crate::Result<()> {
    match &args.command {
        CacheCommand::Clean(args) => clean(context, args),
    }
}

fn clean(context: &Context, args: &CleanArgs) -> crate::Result<()> {
    let home = Home::from_env()?;
    let Cleaned { removed, kept } = cache::clean(&home, args.dry_run)?;
    for path in &kept {
        let path = path.display();
        context.shell.warn(format!(
            "left {path} alone: it has no {CACHE_MARKER} file and does not hold what fracht keeps there\n  \
             if it is fracht's, delete it yourself: {REMOVE_COMMAND} {path}"
        ));
    }
    let root = home.root().display();
    if removed.is_empty() {
        context.shell.note(format!("there is nothing to remove in {root}"));
        return Ok(());
    }
    let bytes: u64 = removed.iter().map(|cache| cache.bytes).sum();
    let names: Vec<String> = removed
        .iter()
        .filter_map(|cache| cache.path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    let verb = if args.dry_run { "Would remove" } else { "Removed" };
    let message = format!("{} from {root}: {}", size::readable(bytes), names.join(", "));
    context.shell.status(verb, message);
    Ok(())
}
