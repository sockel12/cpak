use std::path::Path;

use fracht_core::brand;
use fracht_core::manifest_edit::{self, DEPENDENCIES, DEV_DEPENDENCIES, NewDependency};
use fracht_core::name::PackageName;
use fracht_core::settings::DEFAULT_REGISTRY;
use fracht_core::version::Version;
use fracht_ops::builtin;
use fracht_ops::fsx;
use fracht_ops::graph::{self, Graph, Locking, Node, Origin, UPSTREAM_DIR, VENDOR_DIR};

use crate::workspace::{self, NetworkOptions};
use crate::{Context, shell};

#[derive(clap::Args)]
pub struct NetworkArgs {
    #[command(flatten)]
    network: NetworkOptions,
}

#[derive(clap::Args)]
pub struct UpdateArgs {
    /// Packages to update; all if none is given
    packages: Vec<PackageName>,
    #[command(flatten)]
    network: NetworkOptions,
}

#[derive(clap::Args)]
pub struct AddArgs {
    /// Package to add, optionally with a requirement: fmt or fmt@10.2
    package: String,
    /// Add to [dev-dependencies]: needed for the tests only
    #[arg(long)]
    dev: bool,
    /// Take the package from this registry instead of the default one
    #[arg(long, value_name = "NAME")]
    registry: Option<String>,
    /// Take the package from a directory
    #[arg(long, value_name = "DIR", conflicts_with_all = ["git", "url", "registry"])]
    path: Option<String>,
    /// Take the package from a git repository; needs --tag, --rev or --branch
    #[arg(long, value_name = "URL", conflicts_with_all = ["url", "registry"])]
    git: Option<String>,
    /// Git tag to use with --git
    #[arg(long, requires = "git", conflicts_with_all = ["rev", "branch"])]
    tag: Option<String>,
    /// Git commit to use with --git
    #[arg(long, requires = "git", conflicts_with = "branch")]
    rev: Option<String>,
    /// Git branch to use with --git; the commit it points to now is locked
    #[arg(long, requires = "git")]
    branch: Option<String>,
    /// Take the package from an archive; needs --sha256
    #[arg(long, value_name = "URL", requires = "sha256", conflicts_with = "registry")]
    url: Option<String>,
    /// SHA-256 of the archive, as 64 hexadecimal digits
    #[arg(long, value_name = "HEX", requires = "url")]
    sha256: Option<String>,
    #[command(flatten)]
    network: NetworkOptions,
}

#[derive(clap::Args)]
pub struct RemoveArgs {
    /// Name of the dependency to remove
    package: PackageName,
    #[command(flatten)]
    network: NetworkOptions,
}

pub fn tree(context: &Context, args: &NetworkArgs) -> crate::Result<()> {
    let (graph, _) = workspace::load_graph(context, &args.network, &Locking::Keep)?;
    let _ = shell::stdout(&render(&graph));
    Ok(())
}

pub fn fetch(context: &Context, args: &NetworkArgs) -> crate::Result<()> {
    let (graph, _) = workspace::load_graph(context, &args.network, &Locking::Keep)?;
    context.shell.status(
        "Fetched",
        format!("{}; the build now works with --offline", counted(graph.nodes.len() - 1)),
    );
    Ok(())
}

pub fn vendor(context: &Context, args: &NetworkArgs) -> crate::Result<()> {
    let (graph, _) = workspace::load_graph(context, &args.network, &Locking::Keep)?;
    let vendor_dir = graph.root().root.join(VENDOR_DIR);
    let mut copied = 0;
    for node in &graph.nodes {
        // Built-in packages travel with the executable.
        let embedded = node.origin == Origin::Registry(builtin::REGISTRY.to_owned());
        if !node.origin.is_immutable() || embedded {
            continue;
        }
        let package = &node.package.manifest.package;
        let target = vendor_dir.join(format!("{}-{}", package.name, package.version));
        fsx::remove_dir_all(&target)?;
        fsx::copy_dir(&node.package.root, &target)?;
        if node.package.source_root != node.package.root {
            fsx::copy_dir(&node.package.source_root, &target.join(UPSTREAM_DIR))?;
        }
        context.shell.status("Vendored", format!("{} {}", package.name, package.version));
        copied += 1;
    }
    if copied == 0 {
        context
            .shell
            .note("there is nothing to vendor: no dependency comes from a registry, a URL or git");
    } else {
        context.shell.note(format!(
            "builds now use {VENDOR_DIR}/ for these packages; commit it together with {}",
            brand::LOCK_FILE
        ));
    }
    Ok(())
}

pub fn update(context: &Context, args: &UpdateArgs) -> crate::Result<()> {
    let (before, _) = workspace::load_graph(context, &args.network, &Locking::Keep)?;
    let locking = Locking::Update(args.packages.clone());
    let (after, _) = workspace::load_graph(context, &args.network, &locking)?;
    if !report_changes(context, &before, &after) {
        context
            .shell
            .note("every dependency is already at the newest version the requirements allow");
    }
    Ok(())
}

pub fn add(context: &Context, args: &AddArgs) -> crate::Result<()> {
    let root = workspace::root_package(context)?;
    let (name, requirement) = match args.package.split_once('@') {
        Some((name, requirement)) => (name, Some(requirement.to_owned())),
        None => (args.package.as_str(), None),
    };
    let name: PackageName = name.parse()?;
    let with_version = |mut pairs: Vec<(&'static str, String)>| {
        pairs.extend(requirement.clone().map(|requirement| ("version", requirement)));
        NewDependency::Table(pairs)
    };
    let reference = [("tag", &args.tag), ("rev", &args.rev), ("branch", &args.branch)]
        .into_iter()
        .find_map(|(key, value)| Some((key, value.clone()?)));

    let dependency = match (&args.path, &args.git, &args.url, &args.sha256) {
        (Some(path), ..) => with_version(vec![("path", path.clone())]),
        (_, Some(git), ..) => {
            let reference = reference.ok_or("a git dependency needs --tag, --rev or --branch")?;
            with_version(vec![("git", git.clone()), reference])
        }
        (_, _, Some(url), Some(sha256)) => {
            NewDependency::Table(vec![("url", url.clone()), ("sha256", sha256.clone())])
        }
        _ => {
            let requirement = match requirement {
                Some(requirement) => requirement,
                None => {
                    let session = workspace::open_session(Some(&root.root), &args.network)?;
                    let standard = root.manifest.package.cxx_std;
                    let offered = graph::offered(&session, &name, args.registry.as_deref())?;
                    let usable = offered.iter().filter(|candidate| {
                        !candidate.yanked
                            && candidate.cxx_std <= standard
                            && candidate.version.pre.is_empty()
                    });
                    let newest: Option<&Version> = usable.map(|candidate| &candidate.version).max();
                    let unconfigured = (args.registry.is_none()
                        && session.registry(DEFAULT_REGISTRY).is_none())
                    .then(|| session.home.settings_file());
                    newest.map(Version::to_string).ok_or_else(|| {
                        no_version(&name, offered.len(), standard, unconfigured.as_deref())
                    })?
                }
            };
            match &args.registry {
                Some(registry) => NewDependency::Table(vec![
                    ("version", requirement),
                    ("registry", registry.clone()),
                ]),
                None => NewDependency::Requirement(requirement),
            }
        }
    };

    let table = if args.dev { DEV_DEPENDENCIES } else { DEPENDENCIES };
    let manifest_path = root.root.join(brand::MANIFEST_FILE);
    let original = fsx::read_to_string(&manifest_path)?;
    let edited = manifest_edit::add(&original, table, &name, &dependency)?;
    rewrite_manifest(context, &args.network, &manifest_path, &original, &edited)?;
    context.shell.status("Added", format!("{name} to [{table}]"));
    Ok(())
}

/// `unconfigured` is the settings file, if no default registry is configured.
fn no_version(
    name: &PackageName,
    offered: usize,
    standard: fracht_core::cxx_std::CxxStd,
    unconfigured: Option<&Path>,
) -> String {
    if offered == 0 {
        let hint = unconfigured.map(|settings| {
            format!(
                "\n  no registry is configured; add [registries.{DEFAULT_REGISTRY}] with its `index` to {}",
                settings.display()
            )
        });
        format!("`{name}` was not found in any source{}", hint.unwrap_or_default())
    } else {
        format!(
            "none of the {offered} versions of `{name}` can be used with {standard}; name a requirement with `{name}@<req>` to see why"
        )
    }
}

pub fn remove(context: &Context, args: &RemoveArgs) -> crate::Result<()> {
    let root = workspace::root_package(context)?;
    let manifest_path = root.root.join(brand::MANIFEST_FILE);
    let original = fsx::read_to_string(&manifest_path)?;
    let edited = manifest_edit::remove(&original, &args.package)?;
    rewrite_manifest(context, &args.network, &manifest_path, &original, &edited)?;
    context.shell.status("Removed", format!("{} from the dependencies", args.package));
    Ok(())
}

/// Writes the edited manifest and resolves with it. If that fails, the
/// manifest is put back, so a mistyped requirement leaves no damage.
fn rewrite_manifest(
    context: &Context,
    network: &NetworkOptions,
    path: &std::path::Path,
    original: &str,
    edited: &str,
) -> crate::Result<()> {
    let before = workspace::load_graph(context, network, &Locking::Keep).ok();
    fsx::write(path, edited)?;
    match workspace::load_graph(context, network, &Locking::Keep) {
        Ok((after, _)) => {
            if let Some((before, _)) = before {
                report_changes(context, &before, &after);
            }
            Ok(())
        }
        Err(error) => {
            fsx::write(path, original)?;
            Err(error)
        }
    }
}

fn versions(graph: &Graph) -> Vec<(String, String)> {
    let package = |node: &Node| {
        let package = &node.package.manifest.package;
        (package.name.to_string(), package.version.to_string())
    };
    graph.nodes.iter().skip(1).map(package).collect()
}

/// Says what differs between two resolutions; false if nothing does.
fn report_changes(context: &Context, before: &Graph, after: &Graph) -> bool {
    let (before, after) = (versions(before), versions(after));
    let mut changed = false;
    for (name, new) in &after {
        match before.iter().find(|(old_name, _)| old_name == name) {
            Some((_, old)) if old == new => continue,
            Some((_, old)) => context.shell.status("Updating", format!("{name} {old} -> {new}")),
            None => context.shell.status("Adding", format!("{name} {new}")),
        }
        changed = true;
    }
    for (name, old) in before.iter().filter(|(name, _)| after.iter().all(|(kept, _)| kept != name))
    {
        context.shell.status("Removing", format!("{name} {old}"));
        changed = true;
    }
    changed
}

fn render(graph: &Graph) -> String {
    fn line(graph: &Graph, index: usize, note: &str, prefix: &str, branch: &str, out: &mut String) {
        let node = &graph.nodes[index];
        let package = &node.package.manifest.package;
        let origin = match &node.origin {
            Origin::Root => String::new(),
            Origin::Path => format!(" ({})", node.package.root.display()),
            Origin::Registry(registry) => format!(" ({registry})"),
            Origin::Url(url) => format!(" ({url})"),
            Origin::Git { url, commit } => format!(" ({url}#{})", &commit[..commit.len().min(10)]),
            Origin::Vendored(_) => format!(" ({VENDOR_DIR})"),
        };
        out.push_str(&format!(
            "{prefix}{branch}{} {}{origin}{note}\n",
            package.name, package.version
        ));

        let dependencies = node.dependencies.iter().map(|&dependency| (dependency, ""));
        let dev = node.dev_dependencies.iter().map(|&dependency| (dependency, " [dev]"));
        let children: Vec<(usize, &str)> = dependencies.chain(dev).collect();
        let below = match branch {
            "" => String::new(),
            "└── " => format!("{prefix}    "),
            _ => format!("{prefix}│   "),
        };
        for (position, (child, note)) in children.iter().enumerate() {
            let branch = if position + 1 == children.len() { "└── " } else { "├── " };
            line(graph, *child, note, &below, branch, out);
        }
    }
    let mut out = String::new();
    line(graph, 0, "", "", "", &mut out);
    out
}

fn counted(packages: usize) -> String {
    if packages == 1 { "1 package".to_owned() } else { format!("{packages} packages") }
}
