//! Finds the system dependencies of the units on this machine.

use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use fracht_core::pkg_config::{
    Defaults, Finder, Install, InstalledExports, InstalledExportsError, Machine, ModuleFile,
    ModulePattern, SEARCH_LIBDIR_VARIABLE, SEARCH_PATH_VARIABLE, SystemDependencyError,
    read_installed, search_dirs,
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

/// The directories of an install prefix that hold `.pc` files, in the order they are read.
const INSTALLED_PC_DIRS: [&str; 3] = ["lib/pkgconfig", "lib64/pkgconfig", "share/pkgconfig"];

#[derive(Debug, thiserror::Error)]
pub enum InstalledExportsReadError {
    #[error(transparent)]
    Installed(#[from] InstalledExportsError),
    #[error(transparent)]
    Io(#[from] fsx::IoError),
}

/// The `.pc` files of the install in `prefix`, by module name. Links that lead out
/// of the install are not followed: the files are the build's own.
pub fn installed_modules(prefix: &Path) -> Result<BTreeMap<String, ModuleFile>, fsx::IoError> {
    let mut files = BTreeMap::new();
    for dir in INSTALLED_PC_DIRS {
        let dir = prefix.join(dir);
        for name in fsx::files_within(&dir, prefix, &[])? {
            let Some(module) = name.strip_suffix(".pc").filter(|module| !module.contains('/'))
            else {
                continue;
            };
            if files.contains_key(module) {
                continue;
            }
            let path = dir.join(&name);
            let text = fsx::read_small_text(&path, fsx::Small::PKG_CONFIG)?;
            files.insert(module.to_owned(), ModuleFile { path, text });
        }
    }
    Ok(files)
}

/// What the modules `chosen` of the `.pc` files in `prefix`, where the CMake
/// build of `package` installed, say: nothing else is read, and no `pkg-config`
/// program runs. `file_name` is the file of a library of that name as the
/// package is built, and `provided` the libraries of its dependencies.
pub fn installed_exports(
    package: &str,
    prefix: &Path,
    chosen: &[ModulePattern],
    file_name: &dyn Fn(&str) -> String,
    provided: &BTreeSet<String>,
    shared: bool,
) -> Result<InstalledExports, InstalledExportsReadError> {
    let files = installed_modules(prefix)?;
    let installed = fsx::files_below(&prefix.join("lib"))?;
    let holds = |name: &str| installed.contains(&file_name(name));
    let install = Install { prefix, files: &files, holds_library: &holds, provided, shared };
    Ok(read_installed(package, &install, chosen)?)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[cfg(unix)]
    #[test]
    fn only_the_files_of_the_prefix_are_read_and_a_link_that_leads_out_is_not_followed() {
        let root = crate::testdir::TestDir::new("installed-exports");
        let (prefix, outside) = (root.join("prefix"), root.join("outside"));
        for dir in ["lib/pkgconfig", "share/pkgconfig"] {
            fs::create_dir_all(prefix.join(dir)).unwrap();
        }
        fs::create_dir_all(&outside).unwrap();
        let module = |name: &str, libs: &str| {
            format!("prefix={}\nName: {name}\nVersion: 1\nLibs: {libs}\n", prefix.display())
        };
        fs::write(prefix.join("lib/pkgconfig/one.pc"), module("one", "-L${prefix}/lib -lone -lm"))
            .unwrap();
        fs::write(prefix.join("share/pkgconfig/one.pc"), module("one", "-lwrong")).unwrap();
        fs::write(prefix.join("share/pkgconfig/header-only.pc"), module("h", "")).unwrap();
        fs::write(prefix.join("lib/libone.a"), "").unwrap();
        fs::write(outside.join("sneaky.pc"), module("sneaky", "-lsneaky")).unwrap();
        std::os::unix::fs::symlink(
            outside.join("sneaky.pc"),
            prefix.join("lib/pkgconfig/sneaky.pc"),
        )
        .unwrap();

        let file_name = |lib: &str| format!("lib{lib}.a");
        let read = |modules: &[&str]| {
            let chosen: Vec<ModulePattern> = modules.iter().map(|m| m.parse().unwrap()).collect();
            installed_exports("p", &prefix, &chosen, &file_name, &BTreeSet::new(), false)
        };
        let exports = read(&["one", "header-only"]).unwrap();
        assert_eq!(
            (exports.libs.as_slice(), exports.system_libs.as_slice()),
            (&["one".to_owned()][..], &["m".to_owned()][..])
        );
        let error = read(&["sneaky"]).unwrap_err().to_string();
        assert!(error.contains("it has header-only, one"), "{error}");
        assert!(read(&["absent"]).is_err());
    }

    #[test]
    fn missing_files_are_none_and_the_host_is_known() {
        assert_eq!(Files.read(Path::new("/nonexistent/x.pc")), Ok(None));
        assert_eq!(Files.read(Path::new("/dev/null/x.pc")), Ok(None));
        assert!(host().is_recognized() || cfg!(not(any(target_os = "linux", target_os = "macos"))));
    }
}
