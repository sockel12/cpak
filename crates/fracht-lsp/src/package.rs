//! The checks of a package that read its directory but need no compiler and
//! no network, as `fracht build` makes them before it looks for either.
//! They read the manifest from disk, so they run when the file is opened or saved.

use std::path::Path;

use fracht_core::language;
use fracht_core::manifest::{DependencyKind, DependencySource, Manifest};
use fracht_ops::fsx;
use fracht_ops::graph::{self, GraphError};
use fracht_ops::package::{Package, PackageError};

use crate::diagnose::Located;
use crate::place;

/// The first problem, in the order in which `fracht build` finds them.
pub fn check(manifest: &Path) -> Option<Located> {
    let root = manifest.parent()?;
    let loaded =
        Package::load(root).and_then(|package| package.check_directories().map(|()| package));
    let package = match loaded {
        Ok(package) => package,
        Err(error) => return located(&error),
    };
    if package.manifest.source.is_some() {
        return None;
    }
    let error = language::check(&[package.unit()], 0).err()?;
    Some(Located { message: error.to_string(), places: place::of_standard_error(&error) })
}

/// Each `path` dependency whose directory holds no package that reads, or
/// another package than the one named, in the words of the build. Other
/// dependencies would need the network.
pub fn check_path_dependencies(manifest: &Path) -> Vec<Located> {
    let (Some(root), Ok(text)) =
        (manifest.parent(), fsx::read_small_text(manifest, fsx::Small::MANIFEST))
    else {
        return Vec::new();
    };
    let Ok(parsed) = Manifest::parse(&text) else { return Vec::new() };
    let mut found = Vec::new();
    for kind in DependencyKind::ALL {
        for entry in parsed.dependency_entries(kind) {
            let DependencySource::Path { path, .. } = &entry.dependency.source else { continue };
            let dir = graph::path_dependency_dir(root, path);
            if let Err(error) = graph::package_in(&parsed.package.name, entry.name, dir) {
                let condition = entry.condition.map(ToString::to_string);
                let places = place::of_path_dependency(
                    condition.as_deref(),
                    kind.table(),
                    entry.name.as_str(),
                );
                found.push(Located { message: message_of(&error), places });
            }
        }
    }
    found
}

/// The words of the build, except that a manifest which is a symbolic link
/// is named by the file behind it: the quoted line is that file's.
fn message_of(error: &GraphError) -> String {
    match error {
        GraphError::Package(PackageError::Manifest { path, source }) => {
            let read = path.canonicalize().unwrap_or_else(|_| path.clone());
            format!("{}: {source}", read.display())
        }
        error => error.to_string(),
    }
}

/// The manifest's own errors are reported from the editor's text, and
/// failures to read are left to the command line.
fn located(error: &PackageError) -> Option<Located> {
    match error {
        PackageError::Manifest { .. }
        | PackageError::NotFound { .. }
        | PackageError::Io(_)
        | PackageError::AngleIncludes(_) => None,
        error => {
            Some(Located { message: error.to_string(), places: place::of_package_error(error) })
        }
    }
}
