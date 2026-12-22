use super::{Planner, Role, Unit};
use crate::manifest::Lists;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum List {
    Defines,
    Flags,
    LinkFlags,
}

impl List {
    pub(super) fn of(self, lists: &Lists<String>) -> &[String] {
        match self {
            Self::Defines => &lists.defines,
            Self::Flags => &lists.flags,
            Self::LinkFlags => &lists.link_flags,
        }
    }
}

/// Where the entries of a list on a command line come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Layer {
    /// The profile of the build.
    Profile,
    /// `[exports]` of a unit.
    Exports(usize),
    /// `[build]` of a unit.
    Own(usize),
    /// `[build.test]` of a unit.
    Test(usize),
}

/// The layers of `list` on the command line for `closure[0]` with `role`,
/// in the order in which their entries are written. `closure` is the unit
/// and what it depends on, as [`link_order`] gives them.
///
/// Defines and flags are compiled in, and a later entry overrides an earlier
/// one: the profile's, then the exports of the closure with the deepest
/// dependency first and the unit's own exports last, then the unit's own
/// lists, and for a test source its test lists last of all.
///
/// Link flags are for the program of `closure[0]`, the root. The exports
/// come in link order, each package before its dependencies, as for the
/// libraries they follow, and not de-duplicated, because flags may come in
/// pairs such as `-framework Cocoa`. Then the profile's, then the root's own.
pub(super) fn layers(list: List, closure: &[usize], role: Role) -> Vec<Layer> {
    let Some(&unit) = closure.first() else { return Vec::new() };
    let exports = closure.iter().map(|&unit| Layer::Exports(unit));
    match list {
        List::Defines | List::Flags => {
            let test = (role == Role::Test).then_some(Layer::Test(unit));
            std::iter::once(Layer::Profile)
                .chain(exports.rev())
                .chain([Layer::Own(unit)])
                .chain(test)
                .collect()
        }
        List::LinkFlags => exports.chain([Layer::Profile, Layer::Own(unit)]).collect(),
    }
}

impl Planner<'_> {
    /// The entries of `list` in `layers`, in order.
    pub(super) fn entries<'a>(
        &'a self,
        layers: &[Layer],
        list: List,
    ) -> impl Iterator<Item = &'a String> + use<'a> {
        let units = self.input.units;
        let lists: Vec<&Lists<String>> = layers
            .iter()
            .map(|layer| match *layer {
                Layer::Profile => &self.input.profile.lists,
                Layer::Exports(unit) => &units[unit].exported,
                Layer::Own(unit) => &units[unit].own,
                Layer::Test(unit) => &units[unit].test,
            })
            .collect();
        lists.into_iter().flat_map(move |lists| list.of(lists))
    }

    /// What `closure[0]` passes on of `list`: the exports of the layers of
    /// `list` without the profile and its own settings.
    pub(super) fn inherited(&self, list: List, closure: &[usize]) -> Vec<String> {
        let layers: Vec<Layer> = layers(list, closure, Role::Library)
            .into_iter()
            .filter(|layer| matches!(layer, Layer::Exports(_)))
            .collect();
        self.entries(&layers, list).cloned().collect()
    }
}

/// In link order: each package's libraries as written, a package before its
/// dependencies. A library named twice keeps its last place, so that it
/// comes after everything that needs it, as a single-pass linker requires.
pub(super) fn system_lib_flags(units: &[Unit], linked: &[usize]) -> Vec<String> {
    let libs: Vec<&str> =
        linked.iter().flat_map(|&unit| &units[unit].system_libs).map(String::as_str).collect();
    let last = |(index, lib): &(usize, &&str)| !libs[index + 1..].contains(lib);
    let flag =
        |lib: &str| if lib == "pthread" { "-pthread".to_owned() } else { format!("-l{lib}") };
    libs.iter().enumerate().filter(last).map(|(_, lib)| flag(lib)).collect()
}
