use std::path::PathBuf;

use super::lists::{List, system_libs};
use super::{
    Action, Built, CMAKE_BUILD_DIR, CMAKE_DESCRIBED_DIR, CMAKE_DIR, CMAKE_PREFIX_DIR, CommandSpec,
    GeneratedFile, Planner, Step, has_library, is_gnu, link_order, path_arg,
};
use crate::cmake::{self, ImportedPackage, ToolchainFile};
use crate::compiler::{CodeGeneration, SystemLibraries};
use crate::manifest::LinkMode;

impl Planner<'_> {
    pub(super) fn cmake(&mut self, index: usize) {
        let input = self.input;
        let unit = &input.units[index];
        let Some(build) = &unit.cmake else { return };
        let base = self.cmake_dir(index);
        let (build_dir, prefix) = (base.join(CMAKE_BUILD_DIR), base.join(CMAKE_PREFIX_DIR));
        let described = base.join(CMAKE_DESCRIBED_DIR);

        let mut needs = Vec::new();
        let mut prefix_path = vec![described.clone()];
        let mut files = Vec::new();
        let closure = link_order(input.units, index, false);
        for &dependency in &closure[1..] {
            needs.extend(self.built[dependency].as_ref().map(|built| built.action));
            needs.extend(self.public_writers(dependency));
            if input.units[dependency].cmake.is_some() {
                prefix_path.push(self.cmake_dir(dependency).join(CMAKE_PREFIX_DIR));
            } else {
                let name = input.units[dependency].label();
                let path = ImportedPackage::path_below(&described, name);
                files.push(GeneratedFile { path, contents: self.imported(dependency) });
            }
        }
        let system = self.system(&closure);
        prefix_path.extend(system.prefixes.iter().cloned());
        let toolchain_file = base.join("toolchain.cmake");
        let profile = input.profile;
        let defines: Vec<&str> = profile.lists.defines.iter().map(String::as_str).collect();
        let mut flags = self.family.code_generation(CodeGeneration::of(profile));
        flags.extend(self.family.defines(&defines));
        flags.extend(profile.lists.flags.iter().cloned());
        let contents = ToolchainFile {
            toolchain: input.toolchain,
            position_independent: self.position_independent,
            shared: unit.shared.is_some(),
            cxx_std: input.cxx_std,
            cxx_gnu: is_gnu(unit),
            c_std_flag: self.c_std_flag(index),
            flags: &flags,
            link_flags: &profile.lists.link_flags,
            exported_flags: &self.inherited(List::Flags, &closure),
            exported_link_flags: &self.inherited(List::LinkFlags, &closure),
            prefix_path: &prefix_path,
            pkg_config_path: &system.pc_dirs,
        }
        .render();
        files.push(GeneratedFile { path: toolchain_file.clone(), contents });

        let mut args = vec![path_arg(&build.source_dir)];
        args.extend(build.options.iter().map(|(name, value)| format!("-D{name}={value}")));
        args.extend(cmake::configure_settings(&path_arg(&toolchain_file), &path_arg(&prefix)));
        let program = input.cmake.to_owned();
        let configure = self.push(Action {
            step: Step::CMakeConfigure { dir: base, files },
            package: unit.label().to_owned(),
            subject: unit.label().to_owned(),
            command: CommandSpec { program: program.clone(), args, cwd: build_dir.clone() },
            inputs: vec![build.source_dir.join(cmake::LISTS_FILE)],
            output: build_dir.join(cmake::CACHE_FILE),
            headers: None,
            fingerprint: self
                .fingerprint(index, &format!("{CMAKE_DIR}/{}/configure", unit.label())),
            needs,
            after: Vec::new(),
        });

        let installed_libs = prefix.join(cmake::INSTALL_LIB_DIR);
        let shared = unit.shared.is_some();
        let os = self.os();
        let file_name = |lib: &str| match shared {
            true => self.family.linker_name(lib, os),
            false => self.family.static_library(lib),
        };
        let libraries: Vec<PathBuf> =
            build.libs.iter().map(|lib| installed_libs.join(file_name(lib))).collect();
        // Where the libraries are is not known before the install if modules name them.
        let installed = libraries.first().cloned().filter(|_| build.pkg_config.is_empty());
        let args = ["--build", &path_arg(&build_dir), "--target", "install"].map(str::to_owned);
        let action = self.push(Action {
            step: Step::CMakeBuild {
                prefix: prefix.clone(),
                libs: build.libs.clone(),
                shared,
                pkg_config: !build.pkg_config.is_empty(),
            },
            package: unit.label().to_owned(),
            subject: unit.label().to_owned(),
            command: CommandSpec { program, args: args.to_vec(), cwd: build_dir.clone() },
            inputs: build.inputs.iter().map(|file| unit.root.join(file)).collect(),
            output: installed.unwrap_or_else(|| build_dir.join(cmake::INSTALL_MANIFEST)),
            headers: None,
            fingerprint: self.fingerprint(index, &format!("{CMAKE_DIR}/{}/build", unit.label())),
            needs: vec![configure],
            after: Vec::new(),
        });
        self.built[index] = Some(Built { libraries, action });
    }

    /// The description through which a CMake project finds a unit that the
    /// plan builds itself. It stands for the unit and all it depends on.
    pub(super) fn imported(&self, index: usize) -> String {
        let units = self.input.units;
        let closure = link_order(units, index, false);
        let reached = self.statically_reached(&[index]);
        let mut libraries = self.linked_libraries(&closure, &reached, None).into_iter();
        let own = if has_library(&units[index]) { libraries.next() } else { None };
        let system = self.system(&closure);
        let libraries: Vec<PathBuf> = libraries.collect();
        let names = system_libs(units, &closure);
        let run_paths = match self.input.profile.link {
            LinkMode::Static => Vec::new(),
            LinkMode::Dynamic | LinkMode::StaticRuntime => self.run_paths(&closure),
        };
        let links = self.family.link_interface(
            &libraries,
            &SystemLibraries { search_dirs: &system.link_dirs, link: &system.link, names: &names },
            &run_paths,
        );
        let mut include_dirs: Vec<PathBuf> =
            closure.iter().flat_map(|&unit| self.include_dirs(unit)).collect();
        include_dirs.extend(system.include_dirs.iter().cloned());
        let mut defines = self.inherited(List::Defines, &closure);
        defines.extend(system.defines().map(str::to_owned));
        ImportedPackage {
            name: units[index].label(),
            shared: units[index].shared.is_some(),
            library: own.as_deref(),
            include_dirs: &include_dirs,
            defines: &defines,
            links: &links,
        }
        .render()
    }

    pub(super) fn cmake_dir(&self, unit: usize) -> PathBuf {
        self.out_dir(unit).join(CMAKE_DIR).join(self.input.units[unit].label())
    }
}
