//! The checks a manifest passes after it has been read: keys that would
//! have no effect, empty entries, and the tables of programs.

use std::collections::BTreeSet;

use super::tables::LINK_FLAGS;
use super::{BuildSystem, Lists, Manifest, ManifestError, ProfileKind, Table};
use crate::layout;
use crate::placeholder::Expandable;
use crate::target::Cfg;

impl Manifest {
    /// Defines, flags and link flags are passed one argument per entry, and
    /// an empty `-D` would swallow the argument after it.
    pub(super) fn check_empty_entries(&self) -> Result<(), ManifestError> {
        let (build, exports) = (&self.build, &self.exports);
        let mut tables: Vec<(Table, &Lists<Expandable>)> = vec![
            (Table::Build(None), &build.lists),
            (Table::BuildTest(None), &build.test.lists),
            (Table::Exports(None), &exports.lists),
        ];
        for table in self.target.iter() {
            let cfg = || Some(table.cfg.clone());
            tables.extend([
                (Table::Build(cfg()), &table.build.lists),
                (Table::BuildTest(cfg()), &table.build.test.lists),
                (Table::Exports(cfg()), &table.exports.lists),
            ]);
        }
        let empty = tables.into_iter().find_map(|(table, lists)| {
            let (list, _) = lists
                .named()
                .into_iter()
                .find(|(_, entries)| entries.iter().any(|entry| entry.as_str().is_empty()))?;
            Some((table, list))
        });
        let profiles =
            [(ProfileKind::Dev, &self.profile.dev), (ProfileKind::Release, &self.profile.release)];
        let empty_in_profile = profiles.into_iter().find_map(|(kind, profile)| {
            let (list, _) = profile
                .lists
                .named()
                .into_iter()
                .find(|(_, entries)| entries.iter().any(String::is_empty))?;
            Some((Table::Profile(kind), list))
        });
        match empty.or(empty_in_profile) {
            Some((table, list)) => Err(ManifestError::EmptyEntry { list, table }),
            None => Ok(()),
        }
    }

    /// Why a package does not have the fixed layout.
    fn layout_reason(&self) -> &'static str {
        if self.source.is_some() {
            "is a recipe"
        } else if self.build.system == BuildSystem::Cmake {
            "is built with CMake"
        } else {
            "names its `sources` under [build]"
        }
    }

    /// Refuses the keys that do nothing for this kind of package, so that a
    /// setting meant for the other kind does not go unnoticed.
    pub(super) fn check_effects(&self) -> Result<(), ManifestError> {
        const BY_CMAKE: &str = "CMake builds this package";
        const BY_FRACHT: &str = "fracht compiles this package itself, not CMake";
        const TO_OPTIONS: &str = "set it in the CMake project, or through an option of the \
                                  project under `options` in [build.cmake]; what the package \
                                  and its users need belongs in [exports]";
        const TO_EXPORTS: &str = "what the users of the package need belongs in [exports]";
        const NEEDS_CMAKE: &str =
            "it needs `system = \"cmake\"` under [build]; remove it otherwise";
        const TO_BUILD_INCLUDE_DIRS: &str =
            "the directories its users get are `include-dirs` under [build]";

        /// What one table, unconditional or below `[target.'cfg(…)']`, sets.
        struct Section<'a> {
            cfg: Option<&'a Cfg>,
            lists: &'a Lists<Expandable>,
            sources: bool,
            options: bool,
            libs: bool,
            pkg_config: bool,
        }
        let build = &self.build;
        let mut sections = vec![Section {
            cfg: None,
            lists: &build.lists,
            sources: build.sources.is_some(),
            options: !build.cmake.options.is_empty(),
            libs: !self.exports.libs.is_empty(),
            pkg_config: !self.exports.pkg_config.is_empty(),
        }];
        sections.extend(self.target.iter().map(|table| Section {
            cfg: Some(&table.cfg),
            lists: &table.build.lists,
            sources: !table.build.sources.is_empty(),
            options: !table.build.cmake.options.is_empty(),
            libs: !table.exports.libs.is_empty(),
            pkg_config: !table.exports.pkg_config.is_empty(),
        }));

        let cmake = build.system == BuildSystem::Cmake;
        let fixed = self.uses_fixed_layout();
        let compiles_nothing = self.source.is_some() && !cmake && build.sources.is_none();
        let no_programs =
            format!("this package {}, so it has no programs to link", self.layout_reason());
        let nothing_compiled = "this recipe names no `sources`, so none of it is compiled";
        let mut unused = Vec::new();
        let mut check = |is_set: bool, key, table: Table, reason: &str, advice| {
            if is_set {
                let reason = reason.to_owned();
                unused.push(ManifestError::NoEffect { key, table, reason, advice });
            }
        };
        for section in sections {
            let cfg = || section.cfg.cloned();
            let set = |list: &[Expandable]| !list.is_empty();
            let lists = section.lists;
            if cmake {
                for (key, list) in lists.named() {
                    check(set(list), key, Table::Build(cfg()), BY_CMAKE, TO_OPTIONS);
                }
                let advice = "its CMakeLists.txt chooses the sources; switch parts off through \
                              `options` under [build.cmake]";
                check(section.sources, "sources", Table::Build(cfg()), BY_CMAKE, advice);
                continue;
            }
            let options = Table::BuildCMake(cfg());
            check(section.options, "options", options, BY_FRACHT, NEEDS_CMAKE);
            let advice = "it names what a CMake build installs; the library fracht makes is \
                          linked without it";
            check(section.libs, "libs", Table::Exports(cfg()), BY_FRACHT, advice);
            let advice = "it names the modules of the `.pc` files that a CMake build installs; \
                          the library fracht makes is linked without it";
            check(section.pkg_config, "pkg-config", Table::Exports(cfg()), BY_FRACHT, advice);
            if !fixed {
                let advice =
                    "what the programs of its users need belongs in `link-flags` under [exports]";
                let link_flags = set(&lists.link_flags);
                check(link_flags, LINK_FLAGS, Table::Build(cfg()), &no_programs, advice);
            }
            if compiles_nothing {
                for (key, list) in lists.for_compiling() {
                    check(set(list), key, Table::Build(cfg()), nothing_compiled, TO_EXPORTS);
                }
            }
        }
        let build_table = || Table::Build(None);
        let private_dirs = !build.private_include_dirs.is_empty();
        if cmake {
            let advice = "the directories its users get are `include-dirs` under [exports], \
                          below the install prefix";
            check(build.include_dirs.is_some(), "include-dirs", build_table(), BY_CMAKE, advice);
            let advice = "its CMakeLists.txt says where its own headers are; pass settings \
                          through `options` under [build.cmake]";
            check(private_dirs, "private-include-dirs", build_table(), BY_CMAKE, advice);
        } else {
            let minimum = build.cmake.minimum.is_some();
            check(minimum, "minimum", Table::BuildCMake(None), BY_FRACHT, NEEDS_CMAKE);
            let advice =
                if fixed { "its users get its include/ directory" } else { TO_BUILD_INCLUDE_DIRS };
            let exported_dirs = self.exports.include_dirs.is_some();
            check(exported_dirs, "include-dirs", Table::Exports(None), BY_FRACHT, advice);
            if compiles_nothing {
                let (key, table) = ("private-include-dirs", build_table());
                check(private_dirs, key, table, nothing_compiled, TO_BUILD_INCLUDE_DIRS);
            }
        }
        unused.into_iter().next().map_or(Ok(()), Err)
    }

    pub(super) fn check_targets(&self) -> Result<(), ManifestError> {
        let conditional_test = self.target.iter().any(|table| !table.build.test.lists.is_empty());
        if (!self.build.test.lists.is_empty() || conditional_test) && !self.uses_fixed_layout() {
            return Err(ManifestError::ProgramWithoutFixedLayout {
                table: "[build.test]",
                reason: self.layout_reason(),
            });
        }
        let tables = [
            ("[[bin]]", &self.programs, "tools/<name>/**"),
            ("[[test]]", &self.test_programs, "tests/<name>/**"),
        ];
        for (table, targets, example) in tables {
            if targets.is_empty() {
                continue;
            }
            if !self.uses_fixed_layout() {
                return Err(ManifestError::ProgramWithoutFixedLayout {
                    table,
                    reason: self.layout_reason(),
                });
            }
            let mut names = BTreeSet::new();
            for target in targets {
                let name = target.name.to_string();
                if target.sources.is_empty() {
                    return Err(ManifestError::ProgramWithoutSources { table, name, example });
                }
                if !names.insert(&target.name) {
                    return Err(ManifestError::DuplicateProgram { table, name });
                }
            }
        }
        for target in &self.test_programs {
            let name = target.name.to_string();
            if target.name == self.package.name {
                return Err(ManifestError::TestNamedLikePackage { name });
            }
            let outside = target.sources.iter().find(|pattern| {
                pattern.as_str().split('/').find(|part| *part != ".") != Some(layout::TEST_DIR)
            });
            if let Some(pattern) = outside {
                return Err(ManifestError::TestOutsideTests {
                    name,
                    pattern: pattern.as_str().to_owned(),
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::manifest::testing::parse_with;

    #[test]
    fn keys_without_effect_for_the_kind_of_package_are_refused() {
        let cmake = "[build]\nsystem = \"cmake\"\n";
        let named = "[build]\nsources = [\"src/a.cpp\"]\n";
        let recipe = "[source]\nurl = \"https://example.com/a.tar.gz\"\nsha256 = \"\
                      0000000000000000000000000000000000000000000000000000000000000000\"\n";
        let unix = "[target.'cfg(unix)'.build]\n";
        for (tables, start) in [
            (
                format!("{cmake}flags = [\"-O3\"]\n"),
                "`flags` under [build] has no effect, because CMake",
            ),
            (format!("{cmake}defines = [\"A\"]\n"), "`defines` under [build] has no effect"),
            (format!("{cmake}link-flags = [\"-s\"]\n"), "`link-flags` under [build] has no effect"),
            (format!("{cmake}sources = [\"a.c\"]\n"), "`sources` under [build] has no effect"),
            (format!("{cmake}include-dirs = [\"x\"]\n"), "`include-dirs` under [build] has no"),
            (
                format!("{cmake}private-include-dirs = [\"x\"]\n"),
                "`private-include-dirs` under [build]",
            ),
            (
                format!("{cmake}{unix}flags = [\"-O3\"]\n"),
                "`flags` under [target.'cfg(unix)'.build]",
            ),
            (
                format!("{cmake}{unix}link-flags = [\"-s\"]\n"),
                "`link-flags` under [target.'cfg(unix)'.build]",
            ),
            (
                "[exports]\nlibs = [\"zzz\"]\n".to_owned(),
                "`libs` under [exports] has no effect, because fracht compiles",
            ),
            (
                "[exports]\ninclude-dirs = [\"x\"]\n".to_owned(),
                "`include-dirs` under [exports] has no effect",
            ),
            (
                "[target.'cfg(unix)'.exports]\nlibs = [\"z\"]\n".to_owned(),
                "`libs` under [target.'cfg(unix)'.exports]",
            ),
            (
                "[build.cmake]\noptions = { A = \"ON\" }\n".to_owned(),
                "`options` under [build.cmake] has no",
            ),
            (
                "[build.cmake]\nminimum = \"3.5\"\n".to_owned(),
                "`minimum` under [build.cmake] has no",
            ),
            (
                "[target.'cfg(unix)'.build.cmake]\noptions = { A = \"ON\" }\n".to_owned(),
                "`options` under [target.'cfg(unix)'.build.cmake]",
            ),
            (
                format!("{named}link-flags = [\"-s\"]\n"),
                "`link-flags` under [build] has no effect, because this package names its `sources` under [build], so it has no programs",
            ),
            (
                format!("{named}[exports]\ninclude-dirs = [\"x\"]\n"),
                "`include-dirs` under [exports]",
            ),
            (
                format!("{recipe}[build]\ndefines = [\"A\"]\n"),
                "`defines` under [build] has no effect, because this recipe names no `sources`",
            ),
            (
                format!("{recipe}[build]\nprivate-include-dirs = [\"x\"]\n"),
                "`private-include-dirs` under [build] has no effect, because this recipe",
            ),
        ] {
            let error = parse_with(&tables).unwrap_err().to_string();
            assert!(error.starts_with(start), "{tables}\n{error}");
        }
        for fine in [
            format!(
                "{cmake}[build.cmake]\noptions = {{ A = \"ON\" }}\nminimum = \"3.5\"\n\
                     [exports]\nlibs = [\"a\"]\ninclude-dirs = [\"inc\"]\nflags = [\"-fa\"]\n"
            ),
            format!(
                "{named}include-dirs = [\"x\"]\nprivate-include-dirs = [\"y\"]\ndefines = [\"A\"]\nflags = [\"-O3\"]\n"
            ),
            "[build]\nlink-flags = [\"-s\"]\ndefines = [\"A\"]\n".to_owned(),
            format!("{recipe}[build]\ninclude-dirs = [\"x\"]\n[exports]\ndefines = [\"A\"]\n"),
        ] {
            parse_with(&fine).unwrap();
        }
    }

    #[test]
    fn empty_defines_and_flags_are_refused() {
        for (extra, message) in [
            ("[build]\ndefines = [\"\"]\n", "`defines` under [build] has an empty entry"),
            ("[build]\nflags = [\"-O1\", \"\"]\n", "`flags` under [build] has an empty entry"),
            ("[build.test]\nflags = [\"\"]\n", "`flags` under [build.test] has an empty entry"),
            ("[exports]\nlink-flags = [\"\"]\n", "`link-flags` under [exports] has an empty"),
            ("[profile.release]\ndefines = [\"\"]\n", "`defines` under [profile.release] has"),
            (
                "[target.'cfg(unix)'.build.test]\ndefines = [\"\"]\n",
                "`defines` under [target.'cfg(unix)'.build.test] has an empty entry",
            ),
            (
                "[target.'cfg(unix)'.exports]\nflags = [\"\"]\n",
                "`flags` under [target.'cfg(unix)'.exports] has an empty entry",
            ),
        ] {
            let error = parse_with(extra).unwrap_err().to_string();
            assert!(error.starts_with(message), "{extra}: {error}");
        }
    }

    #[test]
    fn bad_bin_and_test_tables_are_refused_with_a_reason() {
        for (extra, expected) in [
            (
                "[[bin]]\nname = \"Tool\"\nsources = [\"a.cpp\"]\n",
                "must start with a lowercase letter",
            ),
            ("[[bin]]\nname = \"tool\"\n", "missing field `sources`"),
            (
                "[[bin]]\nname = \"tool\"\nsources = [\"a.cpp\"]\nmain = \"a.cpp\"\n",
                "unknown field `main`",
            ),
            ("[[bin]]\nname = \"tool\"\nsources = [\"../a.cpp\"]\n", "leaves the package"),
            ("[[test]]\nname = \"long\"\nsources = [\"/abs/**\"]\n", "is not a relative path"),
        ] {
            let error = parse_with(extra).unwrap_err().to_string();
            assert!(error.contains(expected) && error.contains("line "), "{error}");
        }
        for (extra, expected) in [
            ("[[bin]]\nname = \"tool\"\nsources = []\n", "[[bin]] `tool` has no `sources`"),
            (
                "[[bin]]\nname = \"t\"\nsources = [\"a.cpp\"]\n[[bin]]\nname = \"t\"\nsources = [\"b.cpp\"]\n",
                "two [[bin]] tables are named `t`",
            ),
            (
                "[[test]]\nname = \"t\"\nsources = [\"tests/a.cpp\"]\n[[test]]\nname = \"t\"\nsources = [\"tests/b.cpp\"]\n",
                "two [[test]] tables are named `t`",
            ),
            (
                "[[test]]\nname = \"hello\"\nsources = [\"tests/a.cpp\"]\n",
                "[[test]] `hello` has the name of the package",
            ),
            (
                "[[test]]\nname = \"long\"\nsources = [\"tests/long/**\", \"slow/**\"]\n",
                "[[test]] `long` has the pattern `slow/**`, which is not below tests/",
            ),
            (
                "[[test]]\nname = \"long\"\nsources = [\"**/*_long.cpp\"]\n",
                "[[test]] `long` has the pattern `**/*_long.cpp`, which is not below tests/",
            ),
            (
                "[build]\nsources = [\"a.cc\"]\n[[bin]]\nname = \"t\"\nsources = [\"t.cc\"]\n",
                "[[bin]] needs the fixed layout, but this package names its `sources` under [build]",
            ),
            (
                "[build]\nsystem = \"cmake\"\n[[test]]\nname = \"t\"\nsources = [\"tests/t.cc\"]\n",
                "[[test]] needs the fixed layout, but this package is built with CMake",
            ),
        ] {
            let error = parse_with(extra).unwrap_err().to_string();
            assert!(error.starts_with(expected), "{error}");
        }
    }
}
