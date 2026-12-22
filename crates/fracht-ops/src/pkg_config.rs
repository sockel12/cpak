//! Finds the system dependencies of the units on this machine.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use fracht_core::pkg_config::{
    Defaults, Finder, Machine, SEARCH_LIBDIR_VARIABLE, SEARCH_PATH_VARIABLE, SystemDependencyError,
    search_dirs,
};
use fracht_core::plan::Unit;
use fracht_core::target::Target;

use crate::fsx;

/// The machine's own files.
pub struct Files;

impl Machine for Files {
    fn read(&mut self, path: &Path) -> Result<Option<String>, String> {
        match std::fs::metadata(path) {
            Err(error)
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
            {
                Ok(None)
            }
            _ => match fsx::read_small(path, fsx::Small::PKG_CONFIG) {
                Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
                Err(error) => Err(error.reason().to_string()),
            },
        }
    }

    fn is_file(&mut self, path: &Path) -> bool {
        path.is_file()
    }
}

/// The system fracht itself runs on.
pub fn host() -> Target {
    Target::from_triple(&format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS))
}

/// Where `.pc` files are searched for code built for `target`: `first`,
/// the directories of files generated for the package, then what
/// `PKG_CONFIG_PATH` and `PKG_CONFIG_LIBDIR` of fracht's environment say,
/// and the built-in directories.
pub fn finder(target: &Target, first: &[PathBuf]) -> Finder<Files> {
    let var = |name: &str| std::env::var_os(name).map(|value| value.to_string_lossy().into_owned());
    let defaults = Defaults::for_host(target);
    let search = search_dirs(
        var(SEARCH_PATH_VARIABLE).as_deref(),
        var(SEARCH_LIBDIR_VARIABLE).as_deref(),
        &defaults,
    );
    let search: Vec<PathBuf> = first.iter().cloned().chain(search).collect();
    Finder::new(Files, search, defaults)
}

/// Fills in what the system dependencies of each unit need. `link_static`
/// is true for a profile that links programs with `-static`.
pub fn resolve_units(
    finder: &mut Finder<Files>,
    units: &mut [Unit],
    link_static: bool,
) -> Result<(), SystemDependencyError> {
    for unit in units {
        let Some(name) = &unit.name else { continue };
        if unit.system_dependencies.is_empty() {
            continue;
        }
        unit.system = finder.resolve(name, &unit.system_dependencies, link_static)?.flags;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_files_are_none_and_the_host_is_known() {
        assert_eq!(Files.read(Path::new("/nonexistent/x.pc")), Ok(None));
        assert_eq!(Files.read(Path::new("/dev/null/x.pc")), Ok(None));
        assert!(host().is_recognized() || cfg!(not(any(target_os = "linux", target_os = "macos"))));
    }
}
