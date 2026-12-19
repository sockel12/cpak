use fracht_core::size;
use fracht_ops::cache;
use fracht_ops::home::Home;

use crate::Context;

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
    let caches = cache::clean(&home, args.dry_run)?;
    let root = home.root().display();
    if caches.is_empty() {
        context.shell.note(format!("there is nothing to remove in {root}"));
        return Ok(());
    }
    let bytes: u64 = caches.iter().map(|cache| cache.bytes).sum();
    let names: Vec<String> = caches
        .iter()
        .filter_map(|cache| cache.path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    let verb = if args.dry_run { "Would remove" } else { "Removed" };
    let message = format!("{} from {root}: {}", size::readable(bytes), names.join(", "));
    context.shell.status(verb, message);
    Ok(())
}
