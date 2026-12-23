use std::path::PathBuf;

use super::link_order;
use super::lists::{Layer, List, layers, system_libs};
use super::{Action, Built, CommandSpec, LIB_DIR, Planner, Role, Step, is_c_only};
use crate::compiler::{Language, Link, LinkKind, RunPaths, SystemLibraries};

impl Planner<'_> {
    pub(super) fn library(&mut self, index: usize) {
        let unit = &self.input.units[index];
        if unit.cmake.is_some() {
            return self.cmake(index);
        }
        let generated = self.generated(index);
        if unit.library_sources.is_empty() && generated.sources.is_empty() {
            return;
        }
        let mut objects: Vec<usize> = unit
            .library_sources
            .iter()
            .map(|source| self.compile(index, source, Role::Library))
            .collect();
        for (source, name, writer) in generated.sources {
            objects.push(self.compile_file(index, source, &name, Role::Library, Some(writer)));
        }
        if let Some(soversion) = &unit.shared {
            let file_name = self.family.shared_library(unit.label(), soversion, self.os());
            return self.shared_library(index, &objects, file_name);
        }
        let file_name = self.family.static_library(unit.label());
        let output = self.out_dir(index).join(LIB_DIR).join(&file_name);
        let inputs: Vec<PathBuf> =
            objects.iter().map(|&object| self.plan.actions[object].output.clone()).collect();

        let archive = self.family.archive(self.input.toolchain, &output, &inputs);
        let action = self.push(Action {
            step: Step::Archive,
            package: unit.label().to_owned(),
            subject: file_name.clone(),
            command: CommandSpec::of(archive, unit.root.clone()),
            inputs,
            output: output.clone(),
            headers: None,
            fingerprint: self.fingerprint(index, &format!("{LIB_DIR}/{file_name}")),
            needs: objects,
            after: Vec::new(),
        });
        self.built[index] = Some(Built { libraries: vec![output], action });
    }

    /// Links the objects of a unit and the libraries it needs into its
    /// shared library, which has no undefined symbols of its own.
    pub(super) fn shared_library(&mut self, index: usize, objects: &[usize], file_name: String) {
        let input = self.input;
        let units = input.units;
        let unit = &units[index];
        let output = self.out_dir(index).join(LIB_DIR).join(&file_name);
        let closure = link_order(units, index, false);
        let reached = self.statically_reached(&unit.dependencies);

        let mut linked: Vec<PathBuf> =
            objects.iter().map(|&object| self.plan.actions[object].output.clone()).collect();
        let mut needs = objects.to_vec();
        for &dependency in &closure[1..] {
            if let Some(built) = self.built[dependency]
                .as_ref()
                .filter(|_| reached.contains(&dependency) || units[dependency].shared.is_some())
            {
                linked.extend(built.libraries.iter().cloned());
                needs.push(built.action);
            }
        }
        let system = self.system(&closure);
        let mut inputs = linked.clone();
        inputs.extend(system.libraries.iter().cloned());
        let link_flags: Vec<Layer> = layers(List::LinkFlags, &closure, Role::Library)
            .into_iter()
            .filter(|layer| !matches!(layer, Layer::Own(_)))
            .collect();
        let flags: Vec<&str> =
            self.entries(&link_flags, List::LinkFlags).map(String::as_str).collect();
        let names = system_libs(units, &closure);
        let run_paths = self.run_paths(&closure);
        let c_only = closure.iter().all(|&unit| is_c_only(&units[unit]));
        let link = self.family.link(
            input.toolchain,
            &Link {
                kind: LinkKind::SharedLibrary {
                    file_name: &file_name,
                    profile: &input.profile.lists,
                },
                language: if c_only { Language::C } else { Language::Cxx },
                inputs: &linked,
                flags: &flags,
                system: SystemLibraries {
                    search_dirs: &system.link_dirs,
                    link: &system.link,
                    names: &names,
                },
                run_paths: RunPaths::Absolute(&run_paths),
                output: &output,
            },
        );
        let action = self.push(Action {
            step: Step::Link,
            package: unit.label().to_owned(),
            subject: file_name.clone(),
            command: CommandSpec::of(link, unit.root.clone()),
            inputs,
            output: output.clone(),
            headers: None,
            fingerprint: self.fingerprint(index, &format!("{LIB_DIR}/{file_name}")),
            needs,
            after: Vec::new(),
        });
        self.built[index] = Some(Built { libraries: vec![output], action });
    }
}
