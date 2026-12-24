//! Which CMake packages are installed next to learn what their `.pc` modules say.

use super::{BuildPlan, Unit, cmake_prefix};

/// The units whose `[exports]` name `pkg-config` modules that are not read yet
/// and that `plan` builds, by index.
pub fn pending_exports(units: &[Unit], plan: &BuildPlan) -> Vec<usize> {
    let unread = |unit: &Unit| {
        unit.cmake.as_ref().is_some_and(|build| !build.pkg_config.is_empty() && !build.resolved)
    };
    let planned = |unit: &Unit| {
        let name = unit.name.as_ref();
        name.is_some_and(|name| cmake_prefix(plan, name.as_str()).is_some())
    };
    let all = units.iter().enumerate();
    all.filter(|(_, unit)| unread(unit) && planned(unit)).map(|(index, _)| index).collect()
}

/// The units that the unit at `index` is linked with besides itself, sorted.
pub fn dependency_closure(units: &[Unit], index: usize) -> Vec<usize> {
    let mut seen = vec![false; units.len()];
    let mut open = units[index].dependencies.clone();
    let mut closure = Vec::new();
    while let Some(next) = open.pop() {
        if !std::mem::replace(&mut seen[next], true) {
            closure.push(next);
            open.extend(units[next].dependencies.iter().copied());
        }
    }
    closure.sort_unstable();
    closure
}

/// The pending units that wait for no other pending unit: what can be
/// installed in this round. A package whose modules say what a dependency
/// provides must come after that dependency's install is read.
pub fn installable_now(units: &[Unit], plan: &BuildPlan) -> Vec<usize> {
    let pending = pending_exports(units, plan);
    let waits =
        |index: usize| dependency_closure(units, index).iter().any(|other| pending.contains(other));
    pending.iter().copied().filter(|&index| !waits(index)).collect()
}
