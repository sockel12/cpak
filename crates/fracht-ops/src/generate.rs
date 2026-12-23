//! Finds the tools of `[[generate]]` steps and removes what steps wrote
//! that the plan no longer writes.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use fracht_core::compiler::HeaderReport;
use fracht_core::environment;
use fracht_core::generate::{Tool, ToolKind};
use fracht_core::name::PackageName;
use fracht_core::pkg_config::{Finder, ModuleName, SystemDependency, SystemDependencyError};
use fracht_core::plan::{BuildPlan, Step, Unit};

use crate::fsx::{self, IoError};
use crate::pkg_config::Files;

#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error(
        "tool `{tool}` of [[generate]] `{step}` in package `{package}` was not found\n  \
         looked for it in PATH, which is {path}; install it, put its directory into PATH, \
         or name its file in `tool`{}",
        if *.without_install { NO_INSTALL } else { "" }
    )]
    NotOnPath {
        tool: String,
        step: PackageName,
        package: PackageName,
        path: String,
        without_install: bool,
    },
    #[error(
        "tool of [[generate]] `{step}` in package `{package}` was not found: {} does not exist\n  \
         `tool` is \"{tool}\"{read}; install the program there, or name another file in `tool`",
        file.display()
    )]
    NoFile { tool: String, step: PackageName, package: PackageName, file: PathBuf, read: String },
    #[error(
        "`tool` of [[generate]] `{step}` in package `{package}` reads the variable `{variable}` of {}, \
         which does not set it\n  the file sets {known}; name one of them in `tool`, or name the tool's file",
        path.display()
    )]
    NoVariable {
        step: PackageName,
        package: PackageName,
        variable: String,
        path: PathBuf,
        known: String,
    },
    #[error(
        "`tool` of [[generate]] `{step}` in package `{package}` reads pkg-config module `{module}`, \
         which is no system dependency of the package where this build runs\n  \
         add `{module}` under [system-dependencies], or under the [target.'cfg(…)'.system-dependencies] that applies here"
    )]
    NotApplicable { step: PackageName, package: PackageName, module: ModuleName },
    #[error("{bin} is a program that fracht builds, not one to look for")]
    Built { bin: String },
    #[error(transparent)]
    SystemDependency(#[from] SystemDependencyError),
}

const NO_INSTALL: &str = "\n  Conan has not installed what [conan] names yet, and the tools of its \
                          build environment are searched for first once it has; \
                          run `fracht fetch` to install it";

/// What a tool is looked for with.
pub struct ToolSearch<'a> {
    pub finder: &'a mut Finder<Files>,
    /// `PATH` of the environment the tools run with.
    pub path: Option<&'a OsStr>,
    /// Whether `[conan]` applies and there is no current install, whose
    /// environment would come first in `path`.
    pub without_install: bool,
}

/// A step and the package that has it, for finding its tool.
pub struct Asker<'a> {
    pub step: &'a PackageName,
    pub tool: &'a Tool,
    pub package: &'a PackageName,
    /// The directory of the package's manifest.
    pub package_dir: &'a Path,
    /// `[system-dependencies]` as they apply to the target.
    pub system: &'a BTreeMap<ModuleName, SystemDependency>,
}

impl ToolSearch<'_> {
    /// The program that runs for the step: a plain name found in `PATH`, or the file `tool` names.
    pub fn locate(&mut self, asker: &Asker<'_>) -> Result<PathBuf, ToolError> {
        let tool = asker.tool;
        if let ToolKind::Built(bin) = tool.kind() {
            return Err(ToolError::Built { bin: bin.to_string() });
        }
        if let ToolKind::Program(name) = tool.kind() {
            let mut found =
                self.path.into_iter().flat_map(environment::program_dirs).map(|dir| dir.join(name));
            return found.find(|path| path.is_file()).ok_or_else(|| ToolError::NotOnPath {
                tool: name.to_owned(),
                step: asker.step.clone(),
                package: asker.package.clone(),
                path: match self.path.map(OsStr::to_string_lossy) {
                    Some(path) if !path.is_empty() => path.into_owned(),
                    _ => "empty".to_owned(),
                },
                without_install: self.without_install,
            });
        }
        let mut read = Vec::new();
        let file = tool.file(asker.package_dir, |module, variable| {
            let Some(dependency) = asker.system.get(module) else {
                return Err(ToolError::NotApplicable {
                    step: asker.step.clone(),
                    package: asker.package.clone(),
                    module: module.clone(),
                });
            };
            let pc = self.finder.file(asker.package, module, dependency)?;
            let Some(value) = pc.variables.get(variable) else {
                let known: Vec<String> = pc
                    .variables
                    .keys()
                    .filter(|name| !matches!(name.as_str(), "pcfiledir" | "pc_sysrootdir"))
                    .map(|name| format!("`{name}`"))
                    .collect();
                return Err(ToolError::NoVariable {
                    step: asker.step.clone(),
                    package: asker.package.clone(),
                    variable: variable.to_owned(),
                    path: pc.path,
                    known: if known.is_empty() {
                        "no variable".to_owned()
                    } else {
                        known.join(", ")
                    },
                });
            };
            read.push(format!("{variable} of {} is {value}", pc.path.display()));
            Ok(value.clone())
        })?;
        if file.is_file() {
            return Ok(file);
        }
        Err(ToolError::NoFile {
            tool: tool.to_string(),
            step: asker.step.clone(),
            package: asker.package.clone(),
            file,
            read: read.iter().map(|text| format!(", and {text}")).collect(),
        })
    }
}

/// Finds the tool of every step of the units, before anything runs.
pub fn locate_tools(search: &mut ToolSearch<'_>, units: &mut [Unit]) -> Result<(), ToolError> {
    for unit in units {
        let Some(package) = &unit.name else { continue };
        // A program that fracht builds is known once its build is planned.
        let found =
            unit.generate.iter_mut().filter(|g| !matches!(g.tool.kind(), ToolKind::Built(_)));
        for generator in found {
            generator.program = search.locate(&Asker {
                step: &generator.name,
                tool: &generator.tool,
                package,
                package_dir: &generator.package_dir,
                system: &unit.system_dependencies,
            })?;
        }
    }
    Ok(())
}

/// Removes what earlier runs wrote into `dirs`, the directories of the
/// packages below `generated/`, that no step of the plan writes any more:
/// the outputs of an input that was removed or is no longer chosen, and of a
/// step that is gone.
pub fn remove_stale(plan: &BuildPlan, dirs: &[PathBuf]) -> Result<(), IoError> {
    let written: BTreeSet<&Path> = plan
        .actions
        .iter()
        .flat_map(|action| match &action.step {
            Step::Generate { outputs, .. } => outputs.as_slice(),
            _ => &[],
        })
        .map(PathBuf::as_path)
        .chain(
            plan.actions
                .iter()
                .filter(|action| matches!(action.step, Step::Generate { .. }))
                .filter_map(|action| {
                    action.headers.as_ref().map(|HeaderReport::Depfile(path)| path.as_path())
                }),
        )
        .collect();
    for dir in dirs {
        for file in fsx::files_below(dir)? {
            let path = dir.join(file);
            if !written.contains(path.as_path()) {
                fsx::remove_file(&path)?;
            }
        }
    }
    Ok(())
}
