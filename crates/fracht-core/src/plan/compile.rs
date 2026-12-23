use std::path::PathBuf;

use super::lists::{List, layers};
use super::{
    Action, CMAKE_PREFIX_DIR, CommandSpec, OBJ_DIR, Planner, Role, Step, is_gnu, link_order,
    uses_threads,
};
use crate::compiler::{CodeGeneration, Compile, IncludeDir, Language, PathDefine, Warnings};
use crate::layout;

impl Planner<'_> {
    /// Where the units that depend on this one find its headers.
    pub(super) fn include_dirs(&self, index: usize) -> Vec<PathBuf> {
        let unit = &self.input.units[index];
        match &unit.cmake {
            Some(build) => {
                let prefix = self.cmake_dir(index).join(CMAKE_PREFIX_DIR);
                build.include_dirs.iter().map(|dir| prefix.join(dir)).collect()
            }
            None => {
                // Dependencies are planned before the units that use them.
                let public = self.generated[index].iter().flat_map(|g| g.public_dirs.iter());
                unit.include_dirs.iter().chain(public).cloned().collect()
            }
        }
    }

    /// The actions that write the generated headers that the units depending
    /// on this one include: they run before such a unit is compiled.
    pub(super) fn public_writers(&self, index: usize) -> Vec<usize> {
        self.generated[index].iter().flat_map(|g| g.public_actions.iter().copied()).collect()
    }

    /// The macro and the path of each program of the package, which its test
    /// sources are compiled with.
    fn program_paths(&self) -> Vec<(String, PathBuf)> {
        let root = &self.input.units[self.input.root];
        layout::programs(root.label(), root.main.as_ref(), &root.programs)
            .iter()
            .map(|program| {
                let path = layout::executable_path(self.input.out_dir, &program.file);
                (layout::bin_macro(program.name), path)
            })
            .collect()
    }

    pub(super) fn compile(&mut self, index: usize, source: &str, role: Role) -> usize {
        let source_path = self.input.units[index].root.join(source);
        self.compile_file(index, source_path, source, role, None)
    }

    /// `name` is the source's path relative to the unit's root, or what
    /// stands for it; `writer` is the action that writes a generated source.
    pub(super) fn compile_file(
        &mut self,
        index: usize,
        source_path: PathBuf,
        name: &str,
        role: Role,
        writer: Option<usize>,
    ) -> usize {
        let generated = self.generated(index);
        let input = self.input;
        let unit = &input.units[index];
        let toolchain = input.toolchain;
        let is_root = index == input.root || index == input.test_root;
        let is_test = role == Role::Test;
        let language = if layout::is_c_source(name) { Language::C } else { Language::Cxx };
        let relative = format!("{OBJ_DIR}/{}/{}", unit.label(), self.family.object_file(name));
        let object = self.out_dir(index).join(&relative);

        let standard = match language {
            Language::C => self.c_std_flag(index),
            Language::Cxx if is_gnu(unit) => toolchain.cxx_std_gnu.as_ref(),
            Language::Cxx => toolchain.cxx_std.as_ref(),
        };
        // Warnings in someone else's code are not the user's to fix.
        let warnings = match (is_root || unit.warnings) && !unit.is_recipe {
            true => Warnings::Shown,
            false => Warnings::Suppressed,
        };

        let own =
            if unit.quote_own_includes { IncludeDir::QuotesOnly } else { IncludeDir::Searched };
        // Helpers of the tests, such as tests/support/temp_dir.hpp.
        let test_dir = is_test.then(|| unit.root.join(layout::TEST_DIR));
        let own_dirs = unit.include_dirs.iter().chain(&unit.private_include_dirs);
        let own_dirs = own_dirs.chain(&generated.include_dirs).chain(&test_dir);

        let closure = link_order(input.units, index, is_test);
        let dependencies = closure.iter().filter(|&&other| other != index);
        // Headers that CMake installs are not there before it has run. Which
        // of them the source reads, and whether they changed, the compiler reports.
        let mut after: Vec<usize> = generated
            .other_files
            .iter()
            .copied()
            .filter(|&action| Some(action) != writer)
            .collect();
        let mut dependency_dirs = Vec::new();
        for &dependency in dependencies {
            dependency_dirs.extend(self.include_dirs(dependency));
            after.extend(self.public_writers(dependency));
            if input.units[dependency].cmake.is_some() {
                after.extend(self.built[dependency].as_ref().map(|built| built.action));
            }
        }
        let system = self.system(&closure);
        let mut include_dirs: Vec<IncludeDir<'_>> = own_dirs.map(|dir| own(dir)).collect();
        let system_dirs = dependency_dirs.iter().chain(&system.include_dirs);
        include_dirs.extend(system_dirs.map(|dir| IncludeDir::System(dir)));
        let list = |list| self.entries(&layers(list, &closure, role), list);
        let defines: Vec<&str> = list(List::Defines).map(String::as_str).collect();
        let flags: Vec<&str> = list(List::Flags).map(String::as_str).collect();

        let programs = if is_test { self.program_paths() } else { Vec::new() };
        let path_defines: Vec<PathDefine<'_>> =
            programs.iter().map(|(name, path)| PathDefine { name, path }).collect();

        let compiled = self.family.compile(
            toolchain,
            &Compile {
                language,
                standard,
                code: CodeGeneration::of(input.profile),
                position_independent: self.position_independent,
                warnings,
                include_dirs: &include_dirs,
                system_flags: &system.compile,
                defines: &defines,
                path_defines: &path_defines,
                threads: closure.iter().any(|&unit| uses_threads(&input.units[unit])),
                flags: &flags,
                source: &source_path,
                object: &object,
            },
        );
        self.push(Action {
            step: Step::Compile { source: source_path.clone() },
            package: unit.label().to_owned(),
            subject: format!("{} {name}", unit.label()),
            command: CommandSpec::of(compiled.invocation, unit.root.clone()),
            inputs: vec![source_path],
            output: object,
            headers: Some(compiled.headers),
            fingerprint: self.fingerprint(index, &relative),
            needs: writer.into_iter().collect(),
            after,
        })
    }
}
