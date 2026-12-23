//! The compilers of a command, found once for all its graphs.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use fracht_core::c_std::CStd;
use fracht_core::cxx_std::{CxxStandard, CxxStd};
use fracht_core::language;
use fracht_core::plan::Unit;
use fracht_core::toolchain::Toolchain;
use fracht_ops::detect::{self, DetectError, Env};

use crate::Context;

/// The toolchain for each C++ standard a graph's root names, found once
/// for all the graphs of a command.
pub struct Toolchains<'a> {
    pub env: &'a Env,
    /// With the error to give if the graph turns out to compile C++
    /// without a C++ compiler.
    found: BTreeMap<Option<CxxStd>, (Toolchain, Option<Arc<DetectError>>)>,
}

impl<'a> Toolchains<'a> {
    pub fn new(env: &'a Env) -> Self {
        Self { env, found: BTreeMap::new() }
    }

    pub fn for_level(
        &mut self,
        level: Option<CxxStd>,
    ) -> crate::Result<(Toolchain, Option<Arc<DetectError>>)> {
        if let Some(found) = self.found.get(&level) {
            return Ok(found.clone());
        }
        let env = self.env;
        // Which languages are compiled is known only once the target is, so a
        // missing C++ compiler is an error only if the graph turns out to need one.
        let found = match detect::detect(env, level) {
            Err(error @ (DetectError::NoCompiler | DetectError::NoCrossCompiler { .. })) => {
                let missing = match &error {
                    DetectError::NoCrossCompiler { target } => {
                        DetectError::NoCrossCompiler { target: target.clone() }
                    }
                    _ => DetectError::NoCompiler,
                };
                (detect::detect_c_only(env, error)?, Some(Arc::new(missing)))
            }
            detected => (detected?, None),
        };
        self.found.insert(level, found.clone());
        Ok(found)
    }
}

/// The compilers of a command: for the target, and for the machine that
/// builds where that is another.
pub struct Compilers<'t, 'e> {
    pub target: &'t mut Toolchains<'e>,
    pub host: Option<&'t mut Toolchains<'e>>,
}

impl<'e> Compilers<'_, 'e> {
    pub fn host(&mut self) -> &mut Toolchains<'e> {
        match &mut self.host {
            Some(host) => host,
            None => self.target,
        }
    }
}

/// Asks for the GNU dialect of the graph's C++ standard if a package that
/// compiles C++ wants it, and warns about a dialect in use that the
/// compiler knows only as a draft.
pub fn add_cxx_dialects(
    context: &Context,
    toolchain: &mut Toolchain,
    units: &[Unit],
    level: Option<CxxStd>,
) -> crate::Result<()> {
    let Some(level) = level else { return Ok(()) };
    let compiling =
        units.iter().enumerate().filter(|(index, unit)| language::compiles_cxx(unit, *index == 0));
    let is_gnu = |unit: &Unit| unit.cxx_std.is_some_and(|std| std.gnu);
    let gnu = compiling.clone().any(|(_, unit)| is_gnu(unit));
    let strict = !gnu || compiling.clone().any(|(_, unit)| !is_gnu(unit));
    if gnu {
        detect::add_cxx_gnu(toolchain, level)?;
    }
    let dialects = [
        (strict, &toolchain.cxx_std, CxxStandard::strict(level)),
        (gnu, &toolchain.cxx_std_gnu, CxxStandard { level, gnu: true }),
    ];
    for (used, std, standard) in dialects {
        if let Some(std) = std.as_ref().filter(|std| used && !std.complete) {
            context.shell.warn(format!(
                "{} knows {standard} only as a draft ({}); parts of the standard may be missing\n  \
                 a dependency written for the finished standard may not compile; \
                 an older release of it can be chosen with a range such as \"~1.8\"",
                toolchain.id, std.flag
            ));
        }
    }
    Ok(())
}

/// Asks the C compiler for the standards that the packages compiling C
/// name, and warns about those it knows only as a draft.
pub fn add_c_standards(
    context: &Context,
    toolchain: &mut Toolchain,
    units: &[Unit],
) -> crate::Result<()> {
    let needed: Vec<(CStd, &str)> = units
        .iter()
        .enumerate()
        .filter(|(index, unit)| language::compiles_c(unit, *index == 0))
        .filter_map(|(_, unit)| Some((unit.c_std?, unit.name.as_ref()?.as_str())))
        .collect();
    detect::add_c_standards(toolchain, needed.iter().copied())?;
    let mut warned = BTreeSet::new();
    for (standard, package) in needed {
        let Some(std) = toolchain.c_stds.get(&standard).filter(|std| !std.complete) else {
            continue;
        };
        if !warned.insert(standard) {
            continue;
        }
        let compiler = detect::identify_c(&toolchain.cc)
            .map_or_else(|_| toolchain.cc.to_string(), |id| id.to_string());
        context.shell.warn(format!(
            "{compiler} knows {standard} only as a draft ({}); parts of the standard may be missing\n  \
             package `{package}` asks for it with `c-std`; an older standard avoids the draft",
            std.flag
        ));
    }
    Ok(())
}
