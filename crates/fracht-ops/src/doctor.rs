//! Gathers what `doctor` reports. Nothing here fails: what cannot be found
//! or read is itself a finding.

use std::fs;
use std::path::{Path, PathBuf};

use fracht_core::compiler;
use fracht_core::conan::ConanTable;
use fracht_core::cxx_std::CxxStd;
use fracht_core::doctor::{
    self, CStandard, Compiler, Facts, Installed, Lookup, Report, Requirement, Standard,
};
use fracht_core::environment;
use fracht_core::environment::ToolEnvironment;
use fracht_core::generate::{StepTool, ToolKind};
use fracht_core::layout;
use fracht_core::target::{CfgFacts, CompilerKind, TargetName};
use fracht_core::tools::{self as tool, Tool};
use fracht_core::workspace::RootTables;

use crate::detect::{self, DetectError, Env, Support};
use crate::generate::{Asker, ToolSearch};
use crate::home::Home;
use crate::package::{self, Package};
use crate::workspace::{self, Found};
use crate::{conan, pkg_config, selftest, tools};

const ENTROPY_FILE: &str = "/proc/sys/kernel/random/entropy_avail";

pub struct Inputs<'a> {
    pub tool_version: &'a str,
    pub platform: String,
    /// Where to look for a package: this directory or one above it.
    pub start: &'a Path,
    /// The target of `--target`, whose cross compiler is examined.
    pub target: Option<TargetName>,
}

pub fn examine(inputs: Inputs<'_>) -> Report {
    let env = Env::from_process().with_target(inputs.target.clone());
    let compiler = compiler(&env).map_err(|error| error.to_string());
    let kernel_release = selftest::kernel_release();
    let hints = doctor::hints(&Facts {
        os: std::env::consts::OS,
        kernel_release: kernel_release.as_deref(),
        entropy_bits: entropy_bits(),
        compiler: compiler.as_ref().ok(),
    });
    let (workspace, package_dir, top) = workspace(inputs.start);
    let package = package_dir.and_then(|dir| {
        package(&dir, top.as_ref(), &env, inputs.target.as_ref(), compiler.as_ref().ok())
    });
    Report {
        tool_version: inputs.tool_version.to_owned(),
        platform: inputs.platform,
        home: Home::from_env()
            .map(|home| home.root().to_owned())
            .map_err(|error| error.to_string()),
        compiler,
        tools: tool::ALL.iter().map(|tool| (*tool, lookup(tool, &env))).collect(),
        workspace,
        package,
        hints,
        withheld: environment::withheld_build_settings(std::env::vars_os()),
    }
}

fn compiler(env: &Env) -> Result<Compiler, DetectError> {
    // Every compiler accepts C++98, so this finds the tools whatever a package asks for.
    let toolchain = detect::detect(env, Some(CxxStd::Cxx98))?;
    let standards = detect::supported_standards(&toolchain.cxx, toolchain.family())?
        .into_iter()
        .map(|Support { standard, complete }| Standard { standard, complete })
        .collect();
    // A C compiler that does not answer is reported as knowing no standard.
    let c_id = detect::identify_c(&toolchain.cc).ok();
    let c_standards = match &c_id {
        Some(id) => {
            let family = compiler::family_of(id.vendor);
            detect::supported_c_standards(&toolchain.cc, family).unwrap_or_default()
        }
        None => Vec::new(),
    };
    let c_standards =
        c_standards.into_iter().map(|(year, complete)| CStandard { year, complete }).collect();
    let bundle_tools = detect::bundle_tools(env, &toolchain);
    Ok(Compiler { toolchain, standards, c_id, c_standards, bundle_tools })
}

fn lookup(tool: &Tool, env: &Env) -> Lookup {
    match tools::find(tool, env) {
        Ok(path) => found(path),
        Err(tools::ToolError::NotFound(_)) => Lookup::NotFound,
        Err(error) => Lookup::Unusable(error.to_string()),
    }
}

fn found(path: PathBuf) -> Lookup {
    match tools::version(&path) {
        Ok(version) => Lookup::Found { path, version },
        Err(error) => Lookup::Unusable(error.to_string()),
    }
}

/// The workspace around `start`, and the directory of the package to examine:
/// none at the top of a workspace that is no package.
/// The top of a workspace with the `[conan]` that its builds use.
struct Top {
    dir: PathBuf,
    tables: RootTables,
}

fn workspace(
    start: &Path,
) -> (Option<Result<doctor::Workspace, String>>, Option<PathBuf>, Option<Top>) {
    match workspace::find(start) {
        Ok(Found::Package(dir)) => (None, Some(dir), None),
        Ok(Found::Workspace { workspace, started_in }) => {
            let package_dir =
                started_in.or(workspace.top_is_package.then(|| workspace.root.clone()));
            let members = workspace
                .members
                .iter()
                .map(|member| match member.strip_prefix(&workspace.root) {
                    Ok(relative) if relative.as_os_str().is_empty() => ".".to_owned(),
                    Ok(relative) => relative.display().to_string(),
                    Err(_) => member.display().to_string(),
                })
                .collect();
            let facts = doctor::Workspace { manifest: workspace.manifest_path(), members };
            let top = Top { dir: workspace.root.clone(), tables: workspace.root_tables.clone() };
            (Some(Ok(facts)), package_dir, Some(top))
        }
        Err(error) => match package::locate(start) {
            Ok(dir) => (Some(Err(error.to_string())), Some(dir), None),
            Err(_) => (None, None, None),
        },
    }
}

fn package(
    start: &Path,
    top: Option<&Top>,
    env: &Env,
    requested: Option<&TargetName>,
    compiler: Option<&Compiler>,
) -> Option<Result<doctor::Package, String>> {
    let root = package::locate(start).ok()?;
    let loaded = Package::load(&root).map_err(|error| error.to_string());
    Some(loaded.map(|package| {
        // Without a compiler, the target is unknown, and only what applies everywhere is examined.
        let (target, package, top_conan) = match compiler {
            Some(compiler) => {
                let target = compiler.toolchain.target.target();
                let features = package.manifest.features.defaults();
                let kind = CompilerKind::from(compiler.toolchain.id.vendor);
                let facts = CfgFacts { target: &target, compiler: kind, features: &features };
                let top_conan = top.and_then(|top| top.tables.conan_on(&facts));
                (target, package.for_target(&facts), top_conan)
            }
            None => (pkg_config::host(), package, top.and_then(|top| top.tables.conan.clone())),
        };
        let manifest = &package.manifest;
        // In a workspace, a build uses the [conan] of the top and installs it there.
        let (conan_dir, conan_table) = match top {
            Some(top) => (&top.dir, top_conan.as_ref()),
            None => (&package.root, manifest.conan.as_ref()),
        };
        let output = layout::conan_dir(conan_dir, requested);
        let conan = conan_table.map(|table| {
            let owner = match top {
                Some(top) => conan::Owner::Workspace(top.dir.clone()),
                None => conan::Owner::Package(manifest.package.name.to_string()),
            };
            (table.to_string(), installed(conan_dir, requested, &owner, table, env))
        });
        let generated: Vec<PathBuf> = conan::generators_dir(&output).into_iter().collect();
        let mut finder = pkg_config::finder(&target, &generated);
        let name = manifest.package.name.clone();
        let system_dependencies = manifest
            .system_dependencies
            .iter()
            .map(|(key, dependency)| {
                let found = finder.check(&name, key, dependency).map_err(|error| error.to_string());
                (key.clone(), dependency.version.clone(), found)
            })
            .collect();
        // Where a build looks for the tools: in Conan's environments first.
        let tools = match conan_table {
            Some(_) => conan::environments(&output).unwrap_or_default().tools,
            None => ToolEnvironment::default(),
        };
        let path = tools.path(env.path.clone());
        let without_install = conan_table
            .is_some_and(|table| !conan::has_current_install(conan_dir, requested, table));
        let mut search = ToolSearch { finder: &mut finder, path: path.as_deref(), without_install };
        let generate = package
            .generators
            .iter()
            .map(|generator| {
                if let ToolKind::Built(bin) = generator.tool.kind() {
                    let package = bin.package.to_string();
                    return (generator.name.to_string(), Ok(StepTool::Built { package }));
                }
                let found = search.locate(&Asker {
                    step: &generator.name,
                    tool: &generator.tool,
                    package: &name,
                    package_dir: &generator.package_dir,
                    system: &manifest.system_dependencies,
                });
                let found = found.map(StepTool::Found).map_err(|error| error.to_string());
                (generator.name.to_string(), found)
            })
            .collect();
        let requirement = |(program, versions): (String, _)| {
            let tool = tool::ALL.iter().find(|tool| tool.program == program)?;
            Some(Requirement { program, versions, lookup: lookup(tool, env) })
        };
        doctor::Package {
            name: manifest.package.name.to_string(),
            version: manifest.package.version.to_string(),
            cxx_std: manifest.package.cxx_std,
            c_std: manifest.package.c_std,
            requirements: manifest.tools.clone().into_iter().filter_map(requirement).collect(),
            system_dependencies,
            conan,
            generate,
        }
    }))
}

/// Judged without starting Conan, as a build does.
fn installed(
    root: &Path,
    target: Option<&TargetName>,
    owner: &conan::Owner,
    table: &ConanTable,
    env: &Env,
) -> Result<Installed, String> {
    let program = conan::locate(owner, env).map_err(|error| error.to_string())?;
    let output = layout::conan_dir(root, target);
    if conan::recorded(&output).is_none() {
        return Ok(Installed::Nothing);
    }
    match conan::is_current(root, target, table, &program) {
        Ok(true) => Ok(Installed::Current(output)),
        Ok(false) => Ok(Installed::OutOfDate),
        Err(error) => Err(error.to_string()),
    }
}

fn entropy_bits() -> Option<u32> {
    fs::read_to_string(ENTROPY_FILE).ok()?.trim().parse().ok()
}
