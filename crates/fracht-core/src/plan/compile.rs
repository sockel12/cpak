use std::path::PathBuf;

use super::lists::{List, layers};
use super::{
    Action, CMAKE_PREFIX_DIR, CommandSpec, OBJ_DIR, Planner, Role, Step, is_gnu, link_order,
    path_arg, profile_flags, uses_threads,
};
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
            None => unit.include_dirs.clone(),
        }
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
        let profile = input.profile;
        let is_root = index == input.root || index == input.test_root;
        let is_test = role == Role::Test;
        let is_c = layout::is_c_source(name);
        let relative = format!("{OBJ_DIR}/{}/{name}.o", unit.label());
        let object = self.out_dir(index).join(&relative);
        let depfile = object.with_extension("d");

        let mut args = Vec::new();
        let cxx_std = if is_gnu(unit) { &toolchain.cxx_std_gnu } else { &toolchain.cxx_std };
        let std_flag = if is_c { self.c_std_flag(index) } else { cxx_std.as_ref() };
        args.extend(std_flag.map(|std| std.flag.clone()));
        args.extend(profile_flags(profile));
        if self.position_independent {
            args.push("-fPIC".to_owned());
        }
        // Warnings in someone else's code are not the user's to fix.
        args.extend(if (is_root || unit.warnings) && !unit.is_recipe {
            vec!["-Wall".to_owned(), "-Wextra".to_owned()]
        } else {
            vec!["-w".to_owned()]
        });

        let own_flag = if unit.quote_own_includes { "-iquote" } else { "-I" };
        // Helpers of the tests, such as tests/support/temp_dir.hpp.
        let test_dir = is_test.then(|| unit.root.join(layout::TEST_DIR));
        let own_dirs = unit.include_dirs.iter().chain(&unit.private_include_dirs);
        for dir in own_dirs.chain(&generated.include_dirs).chain(&test_dir) {
            args.extend([own_flag.to_owned(), path_arg(dir)]);
        }

        let closure = link_order(input.units, index, is_test);
        let dependencies = closure.iter().filter(|&&other| other != index);
        // Headers that CMake installs are not there before it has run. Which
        // of them the source reads, and whether they changed, the depfile says.
        let mut after: Vec<usize> = generated
            .other_files
            .iter()
            .copied()
            .filter(|&action| Some(action) != writer)
            .collect();
        for &dependency in dependencies {
            for dir in self.include_dirs(dependency) {
                args.extend(["-isystem".to_owned(), path_arg(&dir)]);
            }
            if input.units[dependency].cmake.is_some() {
                after.extend(self.built[dependency].as_ref().map(|built| built.action));
            }
        }
        args.extend(self.system(&closure).compile_args());
        let list = |list| self.entries(&layers(list, &closure, role), list);
        args.extend(list(List::Defines).map(|define| format!("-D{define}")));
        if closure.iter().any(|&unit| uses_threads(&input.units[unit])) {
            args.push("-pthread".to_owned());
        }
        args.extend(list(List::Flags).cloned());
        args.extend(["-MD".to_owned(), "-MF".to_owned(), path_arg(&depfile)]);
        args.extend(["-c".to_owned(), path_arg(&source_path), "-o".to_owned(), path_arg(&object)]);

        let driver = toolchain.driver(is_c);
        let args = driver.args.iter().cloned().chain(args).collect();
        self.push(Action {
            step: Step::Compile { source: source_path.clone() },
            package: unit.label().to_owned(),
            subject: format!("{} {name}", unit.label()),
            command: CommandSpec { program: driver.program.clone(), args, cwd: unit.root.clone() },
            inputs: vec![source_path],
            output: object,
            depfile: Some(depfile),
            fingerprint: self.fingerprint(index, &relative),
            needs: writer.into_iter().collect(),
            after,
        })
    }
}
