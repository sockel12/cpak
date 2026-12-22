use std::path::PathBuf;

use super::link::run_path_args;
use super::link_order;
use super::lists::{Layer, List, layers, system_lib_flags};
use super::{Action, Built, CommandSpec, LIB_DIR, Planner, Role, Step, is_c_only, path_arg};
use crate::layout;
use crate::libraries;
use crate::target::Os;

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
            let os = self.os();
            let file_name = libraries::shared_library(unit.label(), soversion, os);
            return self.shared_library(index, &objects, file_name);
        }
        let file_name = layout::static_library(unit.label());
        let output = self.out_dir(index).join(LIB_DIR).join(&file_name);
        let inputs: Vec<PathBuf> =
            objects.iter().map(|&object| self.plan.actions[object].output.clone()).collect();

        let mut args = vec!["rcs".to_owned(), path_arg(&output)];
        args.extend(inputs.iter().map(|input| path_arg(input)));
        let action = self.push(Action {
            step: Step::Archive,
            package: unit.label().to_owned(),
            subject: file_name.clone(),
            command: CommandSpec {
                program: self.input.toolchain.ar.clone(),
                args,
                cwd: unit.root.clone(),
            },
            inputs,
            output: output.clone(),
            depfile: None,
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
        let os = self.os();

        let mut args = vec!["-shared".to_owned()];
        args.push(match os {
            Some(Os::Macos) => format!("-Wl,-install_name,@rpath/{file_name}"),
            _ => format!("-Wl,-soname,{file_name}"),
        });
        let mut inputs: Vec<PathBuf> =
            objects.iter().map(|&object| self.plan.actions[object].output.clone()).collect();
        let mut needs = objects.to_vec();
        for &dependency in &closure[1..] {
            if let Some(built) = self.built[dependency]
                .as_ref()
                .filter(|_| reached.contains(&dependency) || units[dependency].shared.is_some())
            {
                inputs.extend(built.libraries.iter().cloned());
                needs.push(built.action);
            }
        }
        args.extend(inputs.iter().map(|input| path_arg(input)));
        let system = self.system(&closure);
        inputs.extend(system.libraries.iter().cloned());
        let link_flags: Vec<Layer> = layers(List::LinkFlags, &closure, Role::Library)
            .into_iter()
            .filter(|layer| !matches!(layer, Layer::Own(_)))
            .collect();
        args.extend(self.entries(&link_flags, List::LinkFlags).cloned());
        args.extend(system.link_args());
        args.extend(system_lib_flags(units, &closure));
        // Clang links the runtimes of its sanitizers into programs only.
        let profile = &input.profile.lists;
        let sanitized = profile
            .flags
            .iter()
            .chain(&profile.link_flags)
            .any(|flag| flag.starts_with("-fsanitize"));
        if os != Some(Os::Macos) && !sanitized {
            args.push("-Wl,--no-undefined".to_owned());
        }
        args.extend(run_path_args(&self.run_paths(&closure)));
        args.extend(["-o".to_owned(), path_arg(&output)]);

        let c_only = closure.iter().all(|&unit| is_c_only(&units[unit]));
        let driver = input.toolchain.driver(c_only);
        let action = self.push(Action {
            step: Step::Link,
            package: unit.label().to_owned(),
            subject: file_name.clone(),
            command: CommandSpec {
                program: driver.program.clone(),
                args: driver.args.iter().cloned().chain(args).collect(),
                cwd: unit.root.clone(),
            },
            inputs,
            output: output.clone(),
            depfile: None,
            fingerprint: self.fingerprint(index, &format!("{LIB_DIR}/{file_name}")),
            needs,
            after: Vec::new(),
        });
        self.built[index] = Some(Built { libraries: vec![output], action });
    }
}
