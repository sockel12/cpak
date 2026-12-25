//! The graphs of the packages a command acts on, loaded with the session
//! of the user's settings.

use std::path::Path;
use std::sync::Arc;

use fracht_core::brand;
use fracht_core::diagnostic::Place;
use fracht_core::feature::Selection;
use fracht_core::manifest::ManifestError;
use fracht_core::message;
use fracht_core::target::{Platform, Target, TargetName};
use fracht_ops::fsx;
use fracht_ops::graph::{self, Graph, GraphError, Known, Loaded, Locking, Machines, Need};
use fracht_ops::home::Home;
use fracht_ops::package::{PackageError, VENDOR_DIR};
use fracht_ops::session::Session;
use fracht_ops::vendor::{self, Stale};

use crate::Context;
use crate::error::CliError;
use crate::scope::Scope;

#[derive(clap::Args)]
pub struct FeatureOptions {
    /// Features of the package to switch on, separated by commas or spaces
    #[arg(long, value_name = "FEATURES")]
    features: Vec<String>,
    /// Switch on every feature of the package
    #[arg(long)]
    all_features: bool,
    /// Leave the package's `default` feature off
    #[arg(long)]
    no_default_features: bool,
}

impl FeatureOptions {
    pub fn selection(&self) -> Selection {
        let values = self.features.iter().map(String::as_str);
        Selection::new(values, self.all_features, self.no_default_features)
    }
}

#[derive(clap::Args)]
pub struct NetworkOptions {
    /// Use only what is already on this machine; never touch the network
    #[arg(long)]
    offline: bool,
}

/// The machines of a command that asks for no compiler: `target`, or the
/// one fracht runs on, each with its usual compiler, as `fracht metadata`
/// reads a condition on `compiler`.
pub fn known_machines(target: Option<&TargetName>) -> Known {
    let usual = |target: Target| Platform { target, compiler: target.usual_compiler() };
    let host = fracht_ops::pkg_config::host();
    let target = target.map_or(host, |name| Target::from_triple(name.as_str()));
    Known { target: usual(target), host: usual(host) }
}

/// `project` is the root of the package whose settings apply, if the command runs in one.
pub fn open_session(
    context: &Context,
    project: Option<&Path>,
    network: &NetworkOptions,
) -> crate::Result<Session> {
    let mut session = Session::open(Home::from_env()?, project, network.offline)?;
    let shell = Arc::clone(&context.shell);
    session.announce_downloads(Box::new(move |package| shell.status("Downloading", package)));
    for ignored in session.ignored_settings() {
        context.shell.warn(ignored);
    }
    Ok(session)
}

/// Reading goes on without them; `publish` and `yank` fail with the same message instead.
pub fn warn_about_withheld_credentials(context: &Context, session: &Session) {
    for withheld in session.withheld_credentials() {
        context.shell.warn(withheld);
    }
}

/// The graph of each selected member, in the order of the selection.
/// `features` chooses the features of the selected packages and has only
/// what their builds and tests reach downloaded; without, every package in
/// the lockfile is.
pub fn load_graphs(
    context: &Context,
    scope: &Scope,
    network: &NetworkOptions,
    locking: &Locking,
    features: Option<&FeatureOptions>,
    machines: Option<&dyn Machines>,
) -> crate::Result<(Vec<Graph>, Session)> {
    let (loaded, session) =
        load_checking_vendor(context, scope, network, locking, features, machines, false)?;
    Ok((loaded.graphs, session))
}

/// Like [`load_graphs`], with `with_homes` also the graphs of the members
/// that the selected ones reach, as they are built on their own.
pub fn load_checking_vendor(
    context: &Context,
    scope: &Scope,
    network: &NetworkOptions,
    locking: &Locking,
    features: Option<&FeatureOptions>,
    machines: Option<&dyn Machines>,
    with_homes: bool,
) -> crate::Result<(Loaded, Session)> {
    let (graphs, session) = load(context, scope, network, locking, features, machines, with_homes)?;
    let stale = vendor::stale(&scope.dir, session.vendor_checks())?;
    if !stale.is_empty() {
        context.shell.warn(format!(
            "{VENDOR_DIR}/ is out of date, so these packages were taken from their sources:\n{}  \
             run `{} vendor` to bring {VENDOR_DIR}/ up to date, and commit it together with {}",
            listed(&stale),
            brand::TOOL_NAME,
            brand::LOCK_FILE
        ));
    }
    Ok((graphs, session))
}

/// The graphs as Fracht.lock and the sources already on this machine have
/// them, without touching the network or changing Fracht.lock.
pub fn load_graphs_offline(
    context: &Context,
    scope: &Scope,
    features: &FeatureOptions,
    machines: &dyn Machines,
) -> crate::Result<Vec<Graph>> {
    let network = NetworkOptions { offline: true };
    let (graphs, _) = load_graphs_ignoring_vendor_state(
        context,
        scope,
        &network,
        &Locking::Frozen,
        Some(features),
        Some(machines),
    )?;
    Ok(graphs)
}

/// Like [`load_graphs`], but says nothing about a `vendor/` that is out of
/// date, for the command that brings it up to date.
pub fn load_graphs_ignoring_vendor_state(
    context: &Context,
    scope: &Scope,
    network: &NetworkOptions,
    locking: &Locking,
    features: Option<&FeatureOptions>,
    machines: Option<&dyn Machines>,
) -> crate::Result<(Vec<Graph>, Session)> {
    let (loaded, session) = load(context, scope, network, locking, features, machines, false)?;
    Ok((loaded.graphs, session))
}

fn load(
    context: &Context,
    scope: &Scope,
    network: &NetworkOptions,
    locking: &Locking,
    features: Option<&FeatureOptions>,
    machines: Option<&dyn Machines>,
    with_homes: bool,
) -> crate::Result<(Loaded, Session)> {
    if let Some(options) = features
        && !options.features.is_empty()
        && scope.selected.len() > 1
    {
        return Err(Box::new(CliError::FeaturesOfSeveral(scope.selected.len())));
    }
    // Before anything is downloaded, so that a mistyped name is not hidden
    // behind a missing download.
    let mut chosen = Vec::new();
    for package in scope.selected() {
        let manifest = &package.manifest;
        chosen.push(match features {
            Some(options) => {
                manifest.features.select(&manifest.package.name, &options.selection())?
            }
            None => manifest.features.defaults(),
        });
    }
    let everything = features.is_none();
    let needs: Vec<(usize, Need)> = scope
        .selected
        .iter()
        .zip(&chosen)
        .map(|(&at, on)| (at, Need { features: on, everything, machines }))
        .collect();
    let project = scope.dir.clone();
    let session = open_session(context, Some(&project), network)?;
    warn_about_withheld_credentials(context, &session);
    let loaded = match &scope.workspace {
        None => {
            let root = scope.members.first().cloned().ok_or(CliError::NothingToLoad)?;
            let need = needs.first().map(|(_, need)| *need).ok_or(CliError::NothingToLoad)?;
            graph::load(root, &session, locking, need)
        }
        Some(_) => {
            let members = scope.members.clone();
            let replacements = &scope.root_tables.replacements;
            graph::load_workspace(
                &scope.dir,
                members,
                &session,
                locking,
                &needs,
                with_homes,
                replacements,
            )
        }
    };
    let graphs = loaded.map_err(|error| -> crate::Error {
        match vendor::stale(&project, session.vendor_checks()) {
            Ok(stale) if !stale.is_empty() => Box::new(VendorHint { error, stale }),
            _ => Box::new(error),
        }
    })?;
    for unused in &graphs.unused {
        context.shell.warn(unused);
    }
    Ok((graphs, session))
}

fn listed(stale: &[Stale]) -> String {
    stale.iter().map(|package| format!("  {package}\n")).collect()
}

/// A failed load in a project whose `vendor/` might have prevented it.
#[derive(Debug)]
struct VendorHint {
    error: GraphError,
    stale: Vec<Stale>,
}

impl std::fmt::Display for VendorHint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}\n  {VENDOR_DIR}/ cannot stand in for these packages, which {} records:\n{}  \
             run `{} vendor` where the network is available, and commit {VENDOR_DIR}/ together with {}",
            self.error,
            brand::LOCK_FILE,
            listed(&self.stale),
            brand::TOOL_NAME,
            brand::LOCK_FILE
        )
    }
}

impl std::error::Error for VendorHint {}

/// Where in a manifest the error is, if it is a TOML syntax error, the only
/// kind whose position is known.
pub fn place_of(error: &(dyn std::error::Error + 'static)) -> Option<Place> {
    let graph = error
        .downcast_ref::<VendorHint>()
        .map(|hint| &hint.error)
        .or_else(|| error.downcast_ref::<GraphError>());
    let package = match graph {
        Some(GraphError::Package(package)) => package,
        Some(_) => return None,
        None => error.downcast_ref::<PackageError>()?,
    };
    let PackageError::Manifest { path, source: ManifestError::Syntax(syntax) } = package else {
        return None;
    };
    let offset = syntax.span()?.start;
    let (line, column) =
        message::position(&fsx::read_small_text(path, fsx::Small::MANIFEST).ok()?, offset);
    Some(Place { file: path.to_string_lossy().into_owned(), line, column: Some(column) })
}
