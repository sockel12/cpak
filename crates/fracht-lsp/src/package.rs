//! The checks of a package that read its directory but need no compiler and
//! no network, as `fracht build` makes them before it looks for either.
//! They read the manifest from disk, so they run when the file is opened or saved.

use std::path::Path;

use fracht_core::language;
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
