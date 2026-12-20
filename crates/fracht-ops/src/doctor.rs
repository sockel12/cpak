//! Gathers what `doctor` reports. Nothing here fails: what cannot be found
//! or read is itself a finding.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use fracht_core::cxx_std::CxxStd;
use fracht_core::doctor::{
    self, CStandard, Compiler, Facts, Lookup, Report, Requirement, Standard,
};
use fracht_core::target::TargetName;
use fracht_core::tools::{self as tool, Tool};

use crate::detect::{self, DetectError, Env, Support};
use crate::home::Home;
use crate::package::{self, Package};
use crate::{selftest, tools};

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
    let env = Env::from_process().with_target(inputs.target);
    let compiler = compiler(&env).map_err(|error| error.to_string());
    let kernel_release = selftest::kernel_release();
    let hints = doctor::hints(&Facts {
        os: std::env::consts::OS,
        kernel_release: kernel_release.as_deref(),
        entropy_bits: entropy_bits(),
        compiler: compiler.as_ref().ok(),
    });
    Report {
        tool_version: inputs.tool_version.to_owned(),
        platform: inputs.platform,
        home: Home::from_env()
            .map(|home| home.root().to_owned())
            .map_err(|error| error.to_string()),
        compiler,
        tools: tool::ALL.iter().map(|tool| (*tool, lookup(tool, &env))).collect(),
        package: package(inputs.start, &env),
        hints,
    }
}

fn compiler(env: &Env) -> Result<Compiler, DetectError> {
    // Every compiler accepts C++98, so this finds the tools whatever a package asks for.
    let toolchain = detect::detect(env, Some(CxxStd::Cxx98))?;
    let standards = detect::supported_standards(&toolchain.cxx)?
        .into_iter()
        .map(|Support { standard, complete }| Standard { standard, complete })
        .collect();
    // A C compiler that does not answer is reported as knowing no standard.
    let c_id = detect::identify_c(&toolchain.cc).ok();
    let c_standards = match c_id {
        Some(_) => detect::supported_c_standards(&toolchain.cc).unwrap_or_default(),
        None => Vec::new(),
    };
    let c_standards =
        c_standards.into_iter().map(|(year, complete)| CStandard { year, complete }).collect();
    Ok(Compiler { toolchain, standards, c_id, c_standards })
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

fn package(start: &Path, env: &Env) -> Option<Result<doctor::Package, String>> {
    let root = package::locate(start).ok()?;
    let loaded = Package::load(&root).map_err(|error| error.to_string());
    Some(loaded.map(|package| {
        let manifest = package.manifest;
        let requirement = |(program, versions): (String, _)| {
            // `[tools]` may name programs fracht itself never runs.
            let lookup = match tool::ALL.iter().find(|tool| tool.program == program) {
                Some(tool) => lookup(tool, env),
                None => env.find(OsStr::new(&program)).map_or(Lookup::NotFound, found),
            };
            Requirement { program, versions, lookup }
        };
        doctor::Package {
            name: manifest.package.name.to_string(),
            version: manifest.package.version.to_string(),
            cxx_std: manifest.package.cxx_std,
            c_std: manifest.package.c_std,
            requirements: manifest.tools.into_iter().map(requirement).collect(),
        }
    }))
}

fn entropy_bits() -> Option<u32> {
    fs::read_to_string(ENTROPY_FILE).ok()?.trim().parse().ok()
}
