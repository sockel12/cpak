//! The CMake that the packages of a graph built with it need.

use std::path::PathBuf;

use fracht_core::cmake::{CMakeVersion, LISTS_FILE, PROGRAM, minimum_required};
use fracht_core::name::PackageName;
use fracht_core::tools::CMAKE;
use fracht_core::version::Version;

use crate::detect::Env;
use crate::fsx;
use crate::graph::Graph;
use crate::package::Package;
use crate::tools::{self, ToolError};

#[derive(Debug, thiserror::Error)]
pub enum CMakeError {
    #[error("package `{package}` is built with CMake, but {source}")]
    NotFound { package: PackageName, source: ToolError },
    #[error(transparent)]
    Tool(#[from] ToolError),
    #[error(
        "package `{package}` is built with CMake, but it has no {LISTS_FILE}\n  looked in {}; {}",
        .dir.display(),
        source_dir_advice(.source_dir.as_deref())
    )]
    NoLists { package: PackageName, dir: PathBuf, source_dir: Option<String> },
    #[error(
        "package `{package}` is built with CMake and needs version {minimum} or newer, but {} is {}\n  \
         put a newer cmake first in PATH",
        .program.display(),
        .found.as_ref().map_or_else(|| "of an unknown version".to_owned(), ToString::to_string)
    )]
    TooOld { package: PackageName, minimum: String, program: PathBuf, found: Option<Version> },
}

fn source_dir_advice(source_dir: Option<&str>) -> String {
    match source_dir {
        Some(dir) => format!("`source-dir` under [build.cmake] is `{dir}`"),
        None => "name a subdirectory that has one with `source-dir` under [build.cmake]".to_owned(),
    }
}

/// The CMake program for `graph`. It is only looked for, and only has to be
/// new enough, if a package is built with it.
pub fn find(graph: &Graph, env: &Env) -> Result<PathBuf, CMakeError> {
    let built_by_cmake =
        graph.nodes.iter().map(|node| &node.package).filter(|package| package.is_built_by_cmake());
    let Some(first) = built_by_cmake.clone().next() else {
        return Ok(PathBuf::from(PROGRAM));
    };
    let name = |package: &Package| package.manifest.package.name.clone();
    let required = &graph.root().manifest.tools;
    let program = tools::require(&CMAKE, env, required)
        .map_err(|source| CMakeError::NotFound { package: name(first), source })?;
    let version = tools::version(&program)?;
    let lists = |package: &Package| package.cmake_source_dir().join(LISTS_FILE);
    if let Some(package) = built_by_cmake.clone().find(|package| !lists(package).is_file()) {
        let source_dir = package.manifest.build.cmake.source_dir.as_ref();
        return Err(CMakeError::NoLists {
            package: name(package),
            dir: package.cmake_source_dir(),
            source_dir: source_dir.map(|dir| dir.as_str().to_owned()),
        });
    }
    for package in built_by_cmake {
        let Some(minimum) = minimum_of(package) else { continue };
        if !version.as_ref().is_some_and(|found| minimum.is_met_by(found)) {
            return Err(CMakeError::TooOld {
                package: name(package),
                minimum: minimum.to_string(),
                program,
                found: version,
            });
        }
    }
    Ok(program)
}

/// The CMake version that a package needs: the `minimum` of its manifest, or
/// else the one its top-level `CMakeLists.txt` asks for, if fracht can read it.
fn minimum_of(package: &Package) -> Option<CMakeVersion> {
    if let Some(minimum) = &package.manifest.build.cmake.minimum {
        return Some(minimum.clone());
    }
    let lists = package.cmake_source_dir().join(LISTS_FILE);
    minimum_required(&fsx::read_small_text(&lists, fsx::Small::CMAKE_LISTS).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_cmakelists_names_where_it_was_looked_for() {
        let package: PackageName = "cm".parse().unwrap();
        let error = |source_dir: Option<&str>| CMakeError::NoLists {
            package: package.clone(),
            dir: "/p/cm/sub".into(),
            source_dir: source_dir.map(str::to_owned),
        };
        assert_eq!(
            error(Some("sub")).to_string(),
            "package `cm` is built with CMake, but it has no CMakeLists.txt\n  \
             looked in /p/cm/sub; `source-dir` under [build.cmake] is `sub`"
        );
        assert_eq!(
            error(None).to_string(),
            "package `cm` is built with CMake, but it has no CMakeLists.txt\n  \
             looked in /p/cm/sub; name a subdirectory that has one with `source-dir` under [build.cmake]"
        );
    }

    #[test]
    fn a_cmake_too_old_is_named_with_its_version() {
        let error = |found: Option<Version>| CMakeError::TooOld {
            package: "cm".parse().unwrap(),
            minimum: "3.20".to_owned(),
            program: "/usr/bin/cmake".into(),
            found,
        };
        assert_eq!(
            error(Some("3.10.2".parse().unwrap())).to_string(),
            "package `cm` is built with CMake and needs version 3.20 or newer, but /usr/bin/cmake \
             is 3.10.2\n  put a newer cmake first in PATH"
        );
        assert!(error(None).to_string().contains("/usr/bin/cmake is of an unknown version\n"));
    }
}
