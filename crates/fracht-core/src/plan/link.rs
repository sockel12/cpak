use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::lists::{List, layers, system_lib_flags};
use super::{
    Action, BUNDLE_LINK_DIR, CommandSpec, Executable, FINGERPRINT_DIR, Planner, Role, Step,
    is_c_only, library_nodes, path_arg,
};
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
        let mut inputs: Vec<PathBuf> =
            objects.iter().map(|&object| self.plan.actions[object].output.clone()).collect();
        let mut needs = objects.to_vec();
        for &unit in units {
            let linked = reached.contains(&unit) || input.units[unit].shared.is_some();
            if let Some(built) = self.built[unit].as_ref().filter(|_| linked) {
                inputs.extend(built.libraries.iter().cloned());
                needs.push(built.action);
            }
        }

        let mut args: Vec<String> = inputs.iter().map(|input| path_arg(input)).collect();
        let system = self.system(units);
        inputs.extend(system.libraries.iter().cloned());
        let link_flags = layers(List::LinkFlags, units, Role::Main);
        args.extend(self.entries(&link_flags, List::LinkFlags).cloned());
        match input.profile.link {
            LinkMode::Dynamic => {}
            LinkMode::StaticRuntime if c_only => args.push("-static-libgcc".to_owned()),
            LinkMode::StaticRuntime => {
                args.extend(["-static-libstdc++".to_owned(), "-static-libgcc".to_owned()])
            }
            LinkMode::Static => args.push("-static".to_owned()),
        }
        args.extend(system.link_args());
        args.extend(system_lib_flags(input.units, units));
        let file_name = output.file_name().unwrap_or_default().to_string_lossy();
        // A fully static program loads no library, so it needs no run path.
        if input.profile.link != LinkMode::Static {
            let run_paths = self.run_paths(units);
            match self.bundled {
                None => args.extend(run_path_args(&run_paths)),
                Some(bundled) => {
                    let libraries = bundled.get(file_name.as_ref()).map_or(&[][..], Vec::as_slice);
                    args.extend(bundle_link_args(&run_paths, libraries));
                }
            }
        }
        args.extend(["-o".to_owned(), path_arg(output)]);
        let (bin_dir, subject) = match self.bundled {
            Some(_) => (BUNDLE_LINK_DIR, format!("{file_name} for the bundle")),
            None => (layout::BIN_DIR, file_name.to_string()),
        };

        let driver = input.toolchain.driver(c_only);
        self.push(Action {
            step: Step::Link,
            package: root.label().to_owned(),
            subject,
            command: CommandSpec {
                program: driver.program.clone(),
                args: driver.args.iter().cloned().chain(args).collect(),
                cwd: root.root.clone(),
            },
            inputs,
            output: output.to_owned(),
            depfile: None,
            fingerprint: input.out_dir.join(FINGERPRINT_DIR).join(bin_dir).join(file_name.as_ref()),
            needs,
            after: Vec::new(),
        });
    }
}

/// The run path of a program in a bundle, the directories the linker finds
/// what the libraries need in, and the libraries, kept even where the
/// toolchain links only what is needed.
pub(super) fn bundle_link_args(run_paths: &[PathBuf], libraries: &[PathBuf]) -> Vec<String> {
    let mut args = vec![format!("-Wl,-rpath,{}", crate::bundle::RUN_PATH)];
    args.extend(run_paths.iter().map(|dir| format!("-Wl,-rpath-link,{}", path_arg(dir))));
    if !libraries.is_empty() {
        args.push("-Wl,--no-as-needed".to_owned());
        args.extend(libraries.iter().map(|library| path_arg(library)));
    }
    args
}

pub(super) fn run_path_args(dirs: &[PathBuf]) -> Vec<String> {
    dirs.iter().map(|dir| format!("-Wl,-rpath,{}", path_arg(dir))).collect()
}
