use std::path::Path;

use fracht_core::brand;
use fracht_core::feature::{FeatureName, FeatureSet};
use fracht_core::lockfile::{GitSource, LockedPackage, LockedSource, Lockfile};
use fracht_core::manifest_edit::{self, DEPENDENCIES, DEV_DEPENDENCIES, NewDependency};
use fracht_core::name::{PackageName, package_id};
use fracht_core::settings::DEFAULT_REGISTRY;
use fracht_core::version::Version;
use fracht_ops::fsx;
use fracht_ops::graph::{self, Graph, Locking, Node, Origin};
use fracht_ops::package::{UPSTREAM_DIR, VENDOR_DIR};
use fracht_ops::vendor;

use crate::workspace::{self, FeatureOptions, NetworkOptions};
use crate::{Context, shell};

#[derive(clap::Args)]
pub struct NetworkArgs {
    #[command(flatten)]
    network: NetworkOptions,
}

#[derive(clap::Args)]
pub struct TreeArgs {
    #[command(flatten)]
    features: FeatureOptions,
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

pub fn tree(context: &Context, args: &TreeArgs) -> crate::Result<()> {
    let (graph, _) = workspace::load_graph(context, &args.network, &Locking::Keep)?;
    let features = graph.features(&args.features.selection())?;
    let _ = shell::stdout(&render(&graph, &features));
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
    let (graph, _) =
        workspace::load_graph_ignoring_vendor_state(context, &args.network, &Locking::Keep)?;
    let vendor_dir = graph.root().root.join(VENDOR_DIR);
    let lock_file = graph.root().root.join(brand::LOCK_FILE);
    let locked = Lockfile::parse(&fsx::read_to_string(&lock_file)?)?;
    let mut copied = 0;
    for node in &graph.nodes {
        // Built-in packages travel with the executable.
        let embedded = node.origin == Origin::Builtin;
        if !node.origin.is_immutable() || embedded {
            continue;
        }
        let package = &node.package.manifest.package;
        let target = vendor_dir.join(package_id(&package.name, &package.version));
        fsx::remove_dir_all(&target)?;
        fsx::copy_dir(&node.package.root, &target)?;
        if node.package.source_root != node.package.root {
            fsx::copy_dir(&node.package.source_root, &target.join(UPSTREAM_DIR))?;
        }
        if let Some(entry) = locked.packages.iter().find(|entry| entry.name == package.name) {
            vendor::record(&target, entry)?;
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
    // What the lockfile says, not a resolution with it: the manifest may have
    // moved on, and such a resolution may fail or already be the update.
    let root = workspace::root_package(context)?;
    let before = match graph::read_lockfile(&root.root.join(brand::LOCK_FILE))? {
        Some(lockfile) => locked(&lockfile),
        None => versions(&workspace::load_graph(context, &args.network, &Locking::Keep)?.0),
    };
    let locking = Locking::Update(args.packages.clone());
    let (after, _) = workspace::load_graph(context, &args.network, &locking)?;
    if !report_changes(context, &before, &versions(&after)) {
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
                    workspace::warn_about_withheld_credentials(context, &session);
                    let standard = root.manifest.package.cxx_std.map(|std| std.level);
                    let offered = graph::offered(&session, &name, args.registry.as_deref())?;
                    let usable = offered.iter().filter(|candidate| {
                        !candidate.yanked
                            && fracht_core::resolve::fits(candidate.cxx_std, standard)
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
    standard: Option<fracht_core::cxx_std::CxxStd>,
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
        let with = standard.map(|standard| format!(" with {standard}")).unwrap_or_default();
        format!(
            "none of the {offered} versions of `{name}` can be used{with}; name a requirement with `{name}@<req>` to see why"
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
                report_changes(context, &versions(&before), &versions(&after));
            }
            Ok(())
        }
        Err(error) => {
            fsx::write(path, original)?;
            Err(error)
        }
    }
}

/// A package as `update` compares it: name, version, and where it came from.
struct Locked {
    name: String,
    version: String,
    /// The commit for git, else the lockfile's source.
    source: String,
}

impl Locked {
    fn new(name: &PackageName, version: &Version, source: Option<&LockedSource>) -> Self {
        let source = match source {
            Some(LockedSource::Git(git)) => git.commit.chars().take(7).collect(),
            Some(source) => source.to_string(),
            None => "path".to_owned(),
        };
        Self { name: name.to_string(), version: version.to_string(), source }
    }
}

fn versions(graph: &Graph) -> Vec<Locked> {
    let package = |node: &Node| {
        let package = &node.package.manifest.package;
        Locked::new(&package.name, &package.version, node.origin.source().as_ref())
    };
    graph.nodes.iter().skip(1).map(package).collect()
}

fn locked(lockfile: &Lockfile) -> Vec<Locked> {
    let package = |package: &LockedPackage| {
        Locked::new(&package.name, &package.version, package.source.as_ref())
    };
    lockfile.packages.iter().map(package).collect()
}

/// Says what differs between two resolutions; false if nothing does.
fn report_changes(context: &Context, before: &[Locked], after: &[Locked]) -> bool {
    let mut changed = false;
    for new in after {
        let name = &new.name;
        match before.iter().find(|old| old.name == new.name) {
            Some(old) => {
                let moved = format!("{} -> {}", old.source, new.source);
                let text = match (old.version == new.version, old.source == new.source) {
                    (true, true) => continue,
                    (true, false) => format!("{name}: {moved}"),
                    (false, true) => format!("{name} {} -> {}", old.version, new.version),
                    (false, false) => {
                        format!("{name} {} -> {} ({moved})", old.version, new.version)
                    }
                };
                context.shell.status("Updating", text);
            }
            None => context.shell.status("Adding", format!("{name} {}", new.version)),
        }
        changed = true;
    }
    for old in before.iter().filter(|old| after.iter().all(|kept| kept.name != old.name)) {
        context.shell.status("Removing", format!("{} {}", old.name, old.version));
        changed = true;
    }
    changed
}

fn render(graph: &Graph, features: &[FeatureSet]) -> String {
    struct Tree<'a> {
        graph: &'a Graph,
        features: &'a [FeatureSet],
    }
    fn line(
        tree: &Tree<'_>,
        index: usize,
        note: &str,
        prefix: &str,
        branch: &str,
        out: &mut String,
    ) {
        let graph = tree.graph;
        let node = &graph.nodes[index];
        let package = &node.package.manifest.package;
        let origin = match &node.origin {
            Origin::Root => String::new(),
            Origin::Path => format!(" ({})", node.package.root.display()),
            Origin::Builtin => format!(" ({})", LockedSource::Builtin),
            Origin::Registry(registry) => format!(" ({registry})"),
            Origin::Url(url) => format!(" ({url})"),
            Origin::Git(GitSource { url, commit, .. }) => {
                format!(" ({url}#{})", &commit[..commit.len().min(10)])
            }
            Origin::Vendored(_) => format!(" ({VENDOR_DIR})"),
        };
        let on = tree.features.get(index).filter(|on| !on.is_empty()).map(|on| {
            let names: Vec<&str> = on.iter().map(FeatureName::as_str).collect();
            format!(" features: {}", names.join(", "))
        });
        out.push_str(&format!(
            "{prefix}{branch}{} {}{origin}{note}{}\n",
            package.name,
            package.version,
            on.unwrap_or_default()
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
            line(tree, *child, note, &below, branch, out);
        }
    }
    let mut out = String::new();
    line(&Tree { graph, features }, 0, "", "", "", &mut out);
    out
}

fn counted(packages: usize) -> String {
    if packages == 1 { "1 package".to_owned() } else { format!("{packages} packages") }
}
