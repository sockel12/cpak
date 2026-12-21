//! Which standards a package has to name, following the languages of the
//! files that are compiled of it.

use crate::brand;
use crate::cxx_std::{CxxStandard, CxxStd};
use crate::generate;
use crate::layout::{self, Sources};
use crate::manifest::Manifest;
use crate::plan::Unit;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum StandardError {
    #[error(
        "package `{package}` has the C source {file}, but no C standard\n  \
         add c-std = \"11\" to [package] in its {manifest}, or the standard the code is written for: \
         90, 99, 11, 17, 23, or gnu90, gnu99, gnu11, gnu17, gnu23 for the GNU dialect",
        manifest = brand::MANIFEST_FILE
    )]
    MissingC { package: String, file: String },
    #[error(
        "package `{package}` has the C++ source {file}, but no C++ standard\n  \
         add cxx-std = \"17\" to [package] in its {manifest}, or the oldest standard the code compiles with",
        manifest = brand::MANIFEST_FILE
    )]
    MissingCxx { package: String, file: String },
    #[error(
        "package `{dependency}` is compiled as C++ and needs {needs}, but package `{root}` names no C++ standard, \
         and the whole build uses the C++ standard of `{root}`\n  \
         add cxx-std = \"{year}\" to [package] in the {manifest} of `{root}`",
        year = needs.year(),
        manifest = brand::MANIFEST_FILE
    )]
    RootWithoutCxx { root: String, dependency: String, needs: CxxStd },
}

/// Checks that every unit names the standard of each language it compiles,
/// and that the root names a C++ standard if anything is compiled as C++.
/// Programs and tests are compiled only of the root.
pub fn check(units: &[Unit], root: usize) -> Result<(), StandardError> {
    let order = std::iter::once(root).chain((0..units.len()).filter(|&index| index != root));
    for index in order {
        let unit = &units[index];
        let package = || unit.name.as_ref().map_or_else(String::new, ToString::to_string);
        if unit.cmake.is_some() {
            continue;
        }
        let mut compiled = compiled(unit, index == root);
        if unit.c_std.is_none()
            && let Some(file) = compiled.clone().find(|file| layout::is_c_source(file))
        {
            return Err(StandardError::MissingC { package: package(), file: file.clone() });
        }
        if unit.cxx_std.is_none()
            && let Some(file) = compiled.find(|file| !layout::is_c_source(file))
        {
            return Err(StandardError::MissingCxx { package: package(), file: file.clone() });
        }
    }
    let Some(root_unit) = units.get(root) else { return Ok(()) };
    if root_unit.cxx_std.is_some() {
        return Ok(());
    }
    let as_cxx =
        units.iter().enumerate().filter(|(index, _)| *index != root).find_map(|(_, unit)| {
            let cxx = if unit.cmake.is_some() {
                true
            } else {
                unit.library_sources.iter().any(|file| !layout::is_c_source(file))
            };
            Some((unit, unit.cxx_std.filter(|_| cxx)?.level))
        });
    match as_cxx {
        Some((unit, needs)) => Err(StandardError::RootWithoutCxx {
            root: label(root_unit),
            dependency: label(unit),
            needs,
        }),
        None => Ok(()),
    }
}

/// Whether the unit compiles C++: its own sources, or anything through CMake.
pub fn compiles_cxx(unit: &Unit, is_root: bool) -> bool {
    unit.cmake.is_some() || compiled(unit, is_root).any(|file| !layout::is_c_source(file))
}

/// Whether the unit's C standard reaches a compiler: through its own C
/// sources, or through CMake, which is handed the flag.
pub fn compiles_c(unit: &Unit, is_root: bool) -> bool {
    unit.cmake.is_some() || compiled(unit, is_root).any(|file| layout::is_c_source(file))
}

fn label(unit: &Unit) -> String {
    unit.name.as_ref().map_or_else(String::new, ToString::to_string)
}

fn compiled(unit: &Unit, is_root: bool) -> impl Iterator<Item = &String> + Clone {
    let own = is_root.then_some(unit);
    let programs = own.into_iter().flat_map(|unit| {
        let programs = unit.programs.iter().chain(&unit.test_programs);
        unit.main
            .iter()
            .chain(&unit.test_sources)
            .chain(programs.flat_map(|program| &program.sources))
    });
    unit.library_sources.iter().chain(generate::sources(&unit.generate)).chain(programs)
}

/// The C++ standard a package asks of the packages that depend on it, which
/// keeps it out of a graph with an older one. Its tests are not theirs to
/// compile, so a C library whose only C++ is its tests, its `main` or its
/// programs, which are built for the root only, asks for none. A
/// package that compiles no library may be headers for C++, and a recipe's
/// or CMake's sources are not known here; these ask for what they name.
pub fn offered_cxx_std(manifest: &Manifest, sources: &Sources) -> Option<CxxStandard> {
    let declared = manifest.package.cxx_std?;
    if !manifest.uses_fixed_layout() || sources.library.is_empty() {
        return Some(declared);
    }
    sources.library.iter().any(|file| !layout::is_c_source(file)).then_some(declared)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::c_std::{CStd, CYear};
    use crate::layout::Program;
    use crate::plan::CMakeBuild;

    const C11: Option<CStd> = Some(CStd::strict(CYear::C11));

    fn unit(name: &str, library: &[&str]) -> Unit {
        Unit {
            name: Some(name.parse().unwrap()),
            library_sources: library.iter().map(|&file| file.to_owned()).collect(),
            ..Unit::default()
        }
    }

    fn error(units: &[Unit]) -> String {
        check(units, 0).unwrap_err().to_string()
    }

    #[test]
    fn each_language_needs_its_standard() {
        let c = unit("zlib", &["src/adler32.c"]);
        assert!(error(std::slice::from_ref(&c)).starts_with(
            "package `zlib` has the C source src/adler32.c, but no C standard\n  add c-std = \"11\""
        ));
        assert_eq!(check(&[Unit { c_std: C11, ..c.clone() }], 0), Ok(()));

        let mixed = unit("app", &["src/a.c", "src/b.cpp"]);
        let mixed = Unit { c_std: C11, ..mixed };
        assert!(error(std::slice::from_ref(&mixed)).starts_with(
            "package `app` has the C++ source src/b.cpp, but no C++ standard\n  add cxx-std = \"17\""
        ));
        assert_eq!(check(&[Unit { cxx_std: Some(CxxStd::Cxx11.into()), ..mixed }], 0), Ok(()));
        assert_eq!(check(&[unit("headers", &[])], 0), Ok(()), "headers need neither");
    }

    #[test]
    fn tests_and_programs_count_only_for_the_root() {
        let with_tests = Unit {
            c_std: C11,
            test_sources: vec!["tests/zlib_test.cpp".to_owned()],
            ..unit("zlib", &["src/adler32.c"])
        };
        assert!(
            error(std::slice::from_ref(&with_tests)).contains("the C++ source tests/zlib_test.cpp")
        );
        let app = Unit { cxx_std: Some(CxxStd::Cxx17.into()), ..unit("app", &["src/app.cpp"]) };
        assert_eq!(check(&[app.clone(), with_tests], 0), Ok(()));

        let tool =
            Program { name: "tool".parse().unwrap(), sources: vec!["src/bin/tool.c".into()] };
        let with_program = Unit { programs: vec![tool], ..app.clone() };
        assert!(error(std::slice::from_ref(&with_program)).contains("the C source src/bin/tool.c"));
        assert_eq!(check(&[app, with_program], 0), Ok(()));
    }

    #[test]
    fn only_a_unit_that_compiles_c_needs_its_c_standard_probed() {
        let headers = Unit { c_std: C11, ..unit("headers", &[]) };
        assert!(!compiles_c(&headers, false));
        assert!(compiles_c(&unit("zlib", &["src/a.c"]), false));
        assert!(!compiles_c(&unit("fmt", &["src/a.cpp"]), false));
        let tests = Unit { test_sources: vec!["tests/t.c".to_owned()], ..unit("app", &[]) };
        assert!(compiles_c(&tests, true) && !compiles_c(&tests, false));
        assert!(compiles_c(&Unit { cmake: Some(CMakeBuild::default()), ..unit("z", &[]) }, false));
    }

    #[test]
    fn cmake_packages_need_neither() {
        let cmake = Unit { cmake: Some(CMakeBuild::default()), ..unit("fmt", &["src/x.cpp"]) };
        assert_eq!(check(&[cmake], 0), Ok(()));
    }

    #[test]
    fn root_without_cxx_std_refuses_a_dependency_compiled_as_cxx() {
        let app = Unit { c_std: C11, main: Some("src/main.c".to_owned()), ..unit("app", &[]) };
        let zlib = Unit { c_std: C11, ..unit("zlib", &["src/adler32.c"]) };
        let headers = Unit { cxx_std: Some(CxxStd::Cxx20.into()), ..unit("span", &[]) };
        assert_eq!(check(&[app.clone(), zlib, headers], 0), Ok(()));

        let gtest =
            Unit { cxx_std: Some(CxxStd::Cxx14.into()), ..unit("googletest", &["src/gtest.cc"]) };
        assert_eq!(
            error(&[app.clone(), gtest]),
            "package `googletest` is compiled as C++ and needs C++14, but package `app` names no C++ standard, \
             and the whole build uses the C++ standard of `app`\n  \
             add cxx-std = \"14\" to [package] in the Fracht.toml of `app`"
        );
        let cmake =
            |cxx_std| Unit { cxx_std, cmake: Some(CMakeBuild::default()), ..unit("fmt", &[]) };
        assert!(error(&[app.clone(), cmake(Some(CxxStd::Cxx11.into()))]).contains("needs C++11"));
        assert_eq!(check(&[app, cmake(None)], 0), Ok(()), "CMake is not asked for C++");
    }

    fn manifest(extra: &str) -> Manifest {
        Manifest::parse(&format!(
            "[package]\nname = \"zlib\"\nversion = \"1.0.0\"\ncxx-std = \"17\"\nc-std = \"99\"\n{extra}"
        ))
        .unwrap()
    }

    #[test]
    fn tests_in_cxx_do_not_make_a_c_library_ask_for_cxx() {
        let sources = |library: &[&str], main: Option<&str>| Sources {
            library: library.iter().map(|&file| file.to_owned()).collect(),
            main: main.map(str::to_owned),
            tests: vec!["tests/zlib_test.cpp".to_owned()],
            ..Sources::default()
        };
        let offered = |sources: &Sources| offered_cxx_std(&manifest(""), sources);
        assert_eq!(offered(&sources(&["src/a.c"], None)), None);
        assert_eq!(offered(&sources(&["src/a.c"], Some("src/main.c"))), None);
        assert_eq!(offered(&sources(&["src/a.c"], Some("src/main.cpp"))), None, "not compiled");
        let tool =
            Program { name: "tool".parse().unwrap(), sources: vec!["src/bin/tool.cpp".into()] };
        let with_tool = Sources { programs: vec![tool], ..sources(&["src/a.c"], None) };
        assert_eq!(offered(&with_tool), None, "programs are compiled for the root only");
        assert_eq!(offered(&sources(&["src/a.c", "src/b.cpp"], None)), Some(CxxStd::Cxx17.into()));
        assert_eq!(offered(&sources(&[], None)), Some(CxxStd::Cxx17.into()), "headers may be C++");

        let recipe = manifest("[build]\nsources = [\"a.c\"]\n");
        assert_eq!(offered_cxx_std(&recipe, &sources(&["a.c"], None)), Some(CxxStd::Cxx17.into()));
    }
}
