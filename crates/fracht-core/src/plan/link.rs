use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::lists::{List, layers, system_libs};
use super::{
    Action, BUNDLE_LINK_DIR, CommandSpec, Executable, FINGERPRINT_DIR, Planner, Role, Step,
    is_c_only, library_nodes,
};
use crate::compiler::{Language, Link, LinkKind, RunPaths, SystemLibraries};
use crate::layout::{self, Linked};
use crate::libraries;
use crate::manifest::LinkMode;

impl Planner<'_> {
    pub(super) fn executable(
        &mut self,
        root: usize,
        linked: &Linked<'_>,
        role: Role,
        units: &[usize],
    ) -> Executable {
        let objects: Vec<usize> =
            linked.sources.iter().map(|source| self.compile(root, source, role)).collect();
        let path = match self.bundled {
            Some(_) => self.input.out_dir.join(BUNDLE_LINK_DIR).join(&linked.file),
            None => layout::executable_path(self.input.out_dir, &linked.file),
        };
        let c_only = linked.sources.iter().all(|source| layout::is_c_source(source))
            && units.iter().all(|&unit| is_c_only(&self.input.units[unit]));
        let mut from = vec![root];
        if role == Role::Test {
            from.extend(self.input.units[root].dev_dependencies.iter().copied());
        }
        let reached = self.statically_reached(&from);
        self.link(&objects, units, &reached, &path, c_only);
        Executable { name: linked.name.to_owned(), path }
    }

    /// The units reached from `from` through units that are not shared:
    /// those whose code goes into the same image.
    pub(super) fn statically_reached(&self, from: &[usize]) -> BTreeSet<usize> {
        libraries::statically_reached(&library_nodes(self.input.units), from)
    }

    /// The libraries an image links of `units`, in link order: the archives
    /// of those it `reached`, and every shared library, but `except` its own.
    pub(super) fn linked_libraries(
        &self,
        units: &[usize],
        reached: &BTreeSet<usize>,
        except: Option<usize>,
    ) -> Vec<PathBuf> {
        let linked = units
            .iter()
            .filter(|&&unit| Some(unit) != except)
            .filter(|&&unit| reached.contains(&unit) || self.input.units[unit].shared.is_some());
        linked.flat_map(|&unit| self.built[unit].iter().flat_map(|b| b.libraries.clone())).collect()
    }

    /// The directories of the shared libraries of `units` that the loader
    /// does not search anyway: those fracht builds, then the system's.
    pub(super) fn run_paths(&self, units: &[usize]) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        for &unit in units.iter().filter(|&&unit| self.input.units[unit].shared.is_some()) {
            let built = self.built[unit].iter().flat_map(|built| &built.libraries);
            for dir in built.filter_map(|library| library.parent()) {
                if !dirs.iter().any(|known| known == dir) {
                    dirs.push(dir.to_owned());
                }
            }
        }
        for dir in self.system(units).run_paths {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        dirs
    }

    /// A program of C only is linked with the C compiler, which leaves out
    /// the C++ runtime. `reached` are the units whose archives it links.
    pub(super) fn link(
        &mut self,
        objects: &[usize],
        units: &[usize],
        reached: &BTreeSet<usize>,
        output: &Path,
        c_only: bool,
    ) {
        let input = self.input;
        let root = &input.units[input.root];
        let mut linked: Vec<PathBuf> =
            objects.iter().map(|&object| self.plan.actions[object].output.clone()).collect();
        let mut needs = objects.to_vec();
        for &unit in units {
            let links = reached.contains(&unit) || input.units[unit].shared.is_some();
            if let Some(built) = self.built[unit].as_ref().filter(|_| links) {
                linked.extend(built.libraries.iter().cloned());
                needs.push(built.action);
            }
        }

        let system = self.system(units);
        let mut inputs = linked.clone();
        inputs.extend(system.libraries.iter().cloned());
        let link_flags = layers(List::LinkFlags, units, Role::Main);
        let flags: Vec<&str> =
            self.entries(&link_flags, List::LinkFlags).map(String::as_str).collect();
        let names = system_libs(input.units, units);
        let file_name = output.file_name().unwrap_or_default().to_string_lossy();
        // A fully static program loads no library, so it needs no run path.
        let dirs = match input.profile.link {
            LinkMode::Static => Vec::new(),
            LinkMode::Dynamic | LinkMode::StaticRuntime => self.run_paths(units),
        };
        let run_paths = match (input.profile.link, self.bundled) {
            (LinkMode::Static, _) | (_, None) => RunPaths::Absolute(&dirs),
            (LinkMode::Dynamic | LinkMode::StaticRuntime, Some(bundled)) => RunPaths::Bundle {
                link_dirs: &dirs,
                libraries: bundled.get(file_name.as_ref()).map_or(&[][..], Vec::as_slice),
            },
        };
        let link = self.family.link(
            input.toolchain,
            &Link {
                kind: LinkKind::Program { mode: input.profile.link },
                language: if c_only { Language::C } else { Language::Cxx },
                inputs: &linked,
                flags: &flags,
                system: SystemLibraries {
                    search_dirs: &system.link_dirs,
                    link: &system.link,
                    names: &names,
                },
                run_paths,
                output,
            },
        );
        let (bin_dir, subject) = match self.bundled {
            Some(_) => (BUNDLE_LINK_DIR, format!("{file_name} for the bundle")),
            None => (layout::BIN_DIR, file_name.to_string()),
        };

        self.push(Action {
            step: Step::Link,
            package: root.label().to_owned(),
            subject,
            command: CommandSpec::of(link, root.root.clone()),
            inputs,
            output: output.to_owned(),
            headers: None,
            fingerprint: input.out_dir.join(FINGERPRINT_DIR).join(bin_dir).join(file_name.as_ref()),
            needs,
            after: Vec::new(),
        });
    }
}
