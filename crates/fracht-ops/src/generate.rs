//! Finds the tools of `[[generate]]` steps and removes what steps wrote
//! that the plan no longer writes.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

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
         or name its file in `tool`"
    )]
    NotOnPath { tool: String, step: PackageName, package: PackageName, path: String },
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
    #[error(transparent)]
    SystemDependency(#[from] SystemDependencyError),
}

/// What a tool is looked for with.
pub struct ToolSearch<'a> {
    pub finder: &'a mut Finder<Files>,
    /// `PATH` of the environment fracht runs in.
    pub path: Option<&'a OsStr>,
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
        if let ToolKind::Program(name) = tool.kind() {
            let mut found =
                self.path.into_iter().flat_map(std::env::split_paths).map(|dir| dir.join(name));
            return found.find(|path| path.is_file()).ok_or_else(|| ToolError::NotOnPath {
                tool: name.to_owned(),
                step: asker.step.clone(),
                package: asker.package.clone(),
                path: match self.path.map(OsStr::to_string_lossy) {
                    Some(path) if !path.is_empty() => path.into_owned(),
                    _ => "empty".to_owned(),
                },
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
        for generator in &mut unit.generate {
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

/// Removes the files in the directories of the plan's steps that no step
/// writes any more, such as the output of an input that was removed.
pub fn remove_stale(plan: &BuildPlan) -> Result<(), IoError> {
    let mut written: BTreeMap<&Path, BTreeSet<&Path>> = BTreeMap::new();
    for action in &plan.actions {
        if let Step::Generate { dir, outputs } = &action.step {
            // The directory of the package holds those of its steps, and of steps that are gone.
            let package_dir = dir.parent().unwrap_or(dir);
            written.entry(package_dir).or_default().extend(outputs.iter().map(PathBuf::as_path));
        }
    }
    for (dir, outputs) in written {
        for file in fsx::files_below(dir)? {
            let path = dir.join(file);
            if !outputs.contains(path.as_path()) {
                fsx::remove_file(&path)?;
            }
        }
    }
    Ok(())
}
