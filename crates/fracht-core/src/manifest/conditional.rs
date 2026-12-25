//! The `[target.'cfg(…)']` tables and the manifest as it reads on a target.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::Deserialize;
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, Visitor};

use super::keyed::{Key, Unknown, conditional_table, keyed_table};
use super::tables::{DEFINES, FLAGS, LINK_FLAGS};
use super::{Dependency, DependencyKind, Lists, Manifest, Table};
use crate::bundle::{BundleTable, CopyEntry};
use crate::cmake::OptionName;
use crate::conan::TargetConan;
use crate::generate::GenerateTable;
use crate::name::{LibName, PackageName, SystemLib};
use crate::path::RelativePath;
use crate::pkg_config::{ModuleName, SystemDependency};
use crate::placeholder::Expandable;
use crate::resolve::Requirement;
use crate::run_env::{BundleValue, RunValue, VariableName};
use crate::target::{Cfg, CfgFacts, DependencyCfg, Platform};

/// The `[target.'cfg(…)']` tables, in the order in which their conditions
/// first appear in the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Targets(Vec<TargetTable>);

impl Targets {
    pub fn iter(&self) -> std::slice::Iter<'_, TargetTable> {
        self.0.iter()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetTable {
    pub cfg: Cfg,
    pub build: TargetBuild,
    pub exports: TargetExports,
    /// Added to `[system-dependencies]`, replacing an entry of the same name.
    pub system_dependencies: BTreeMap<ModuleName, SystemDependency>,
    /// Added to `[run.env]`, replacing a variable of the same name.
    pub run: TargetRun,
    pub bundle: TargetBundle,
    /// Steps that exist only where the condition holds, after the unconditional ones.
    pub generate: Vec<GenerateTable>,
    /// The profiles that replace those of `[conan]`.
    pub conan: TargetConan,
    /// `dependencies`, `dev-dependencies` and `build-dependencies`, if any is written.
    pub dependencies: Option<TargetDependencies>,
}

/// The dependency tables of a `[target.'cfg(…)']` table. Every one of them
/// is resolved and locked on every system; it is built only where the
/// condition holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetDependencies {
    pub condition: DependencyCfg,
    pub dependencies: BTreeMap<PackageName, Dependency>,
    pub dev_dependencies: BTreeMap<PackageName, Dependency>,
    pub build_dependencies: BTreeMap<PackageName, Dependency>,
}

impl TargetDependencies {
    pub fn of(&self, kind: DependencyKind) -> &BTreeMap<PackageName, Dependency> {
        match kind {
            DependencyKind::Normal => &self.dependencies,
            DependencyKind::Dev => &self.dev_dependencies,
            DependencyKind::Build => &self.build_dependencies,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TargetRun {
    pub env: BTreeMap<VariableName, RunValue>,
}

/// `[[bundle.copy]]` entries are added to the unconditional ones, and
/// variables of `[bundle.env]` replace those of the same name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TargetBundle {
    pub copy: Vec<CopyEntry>,
    pub env: BTreeMap<VariableName, BundleValue>,
}

impl TargetTable {
    /// Whether the table sets nothing but `conan`.
    pub fn only_conan(&self) -> bool {
        self.build == TargetBuild::default()
            && self.exports == TargetExports::default()
            && self.system_dependencies.is_empty()
            && self.run == TargetRun::default()
            && self.bundle == TargetBundle::default()
            && self.generate.is_empty()
            && self.dependencies.is_none()
    }
}

/// The keys of `[build]` that can be conditional; all of them add to it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TargetBuild {
    pub lists: Lists<Expandable>,
    pub exclude: Vec<RelativePath>,
    pub sources: Vec<RelativePath>,
    pub cmake: TargetCMake,
    pub test: TargetBuildTest,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TargetBuildTest {
    pub lists: Lists<Expandable>,
}

/// Options here replace those of `[build.cmake]` with the same name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TargetCMake {
    pub options: BTreeMap<OptionName, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TargetExports {
    pub lists: Lists<Expandable>,
    pub system_libs: Vec<SystemLib>,
    pub libs: Vec<LibName>,
    pub pkg_config: Vec<ModuleName>,
}

#[derive(Default)]
struct TargetSettings {
    build: TargetBuild,
    exports: TargetExports,
    system_dependencies: BTreeMap<ModuleName, SystemDependency>,
    run: TargetRun,
    bundle: TargetBundle,
    generate: Vec<GenerateTable>,
    conan: TargetConan,
    dependencies: BTreeMap<PackageName, Dependency>,
    dev_dependencies: BTreeMap<PackageName, Dependency>,
    build_dependencies: BTreeMap<PackageName, Dependency>,
}

conditional_table!(
    TargetSettings, "",
    unconditional: ["package", "profile", "tools", "source", "target", "features"],
    {
        "build" => build,
        "exports" => exports,
        "system-dependencies" => system_dependencies,
        "run" => run,
        "bundle" => bundle,
        "generate" => generate,
        "conan" => conan,
        "dependencies" => dependencies,
        "dev-dependencies" => dev_dependencies,
        "build-dependencies" => build_dependencies,
    }
);
conditional_table!(
    TargetRun, ".run",
    unconditional: [],
    { "env" => env }
);
conditional_table!(
    TargetBundle, ".bundle",
    unconditional: [],
    { "copy" => copy, "env" => env }
);
conditional_table!(
    TargetConan, ".conan",
    unconditional: ["conanfile"],
    { "profile" => profile, "build-profile" => build_profile }
);
conditional_table!(
    TargetBuild, ".build",
    unconditional: ["system", "include-dirs", "private-include-dirs"],
    {
        DEFINES => lists.defines,
        FLAGS => lists.flags,
        LINK_FLAGS => lists.link_flags,
        "exclude" => exclude,
        "sources" => sources,
        "cmake" => cmake,
        "test" => test,
    }
);
conditional_table!(
    TargetBuildTest, ".build.test",
    unconditional: [],
    { DEFINES => lists.defines, FLAGS => lists.flags }
);
conditional_table!(
    TargetCMake, ".build.cmake",
    unconditional: ["minimum", "source-dir"],
    { "options" => options }
);
conditional_table!(
    TargetExports, ".exports",
    unconditional: ["include-dirs"],
    {
        DEFINES => lists.defines,
        FLAGS => lists.flags,
        LINK_FLAGS => lists.link_flags,
        "system-libs" => system_libs,
        "libs" => libs,
        "pkg-config" => pkg_config,
    }
);

struct Condition;

impl<'de> DeserializeSeed<'de> for Condition {
    type Value = Cfg;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Cfg, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(de::Error::custom)
    }
}

/// Reads the tables of one condition, so that a condition which its
/// dependency tables cannot take is refused at that table.
struct Settings<'a>(&'a Cfg);

impl<'de> DeserializeSeed<'de> for Settings<'_> {
    type Value = (TargetSettings, Option<DependencyCfg>);

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        let settings = TargetSettings::deserialize(deserializer)?;
        let tables =
            [&settings.dependencies, &settings.dev_dependencies, &settings.build_dependencies];
        let condition = match tables.iter().any(|table| !table.is_empty()) {
            true => Some(DependencyCfg::try_from(self.0).map_err(de::Error::custom)?),
            false => None,
        };
        Ok((settings, condition))
    }
}

impl<'de> Deserialize<'de> for Targets {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Tables;
        impl<'de> Visitor<'de> for Tables {
            type Value = Targets;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("tables such as [target.'cfg(unix)'.build]")
            }

            // In file order: the `preserve_order` feature of `toml` keeps it.
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Targets, A::Error> {
                let mut tables = Vec::new();
                while let Some(cfg) = map.next_key_seed(Condition)? {
                    let (settings, condition) = map.next_value_seed(Settings(&cfg))?;
                    let TargetSettings {
                        build,
                        exports,
                        system_dependencies,
                        run,
                        bundle,
                        generate,
                        conan,
                        dependencies,
                        dev_dependencies,
                        build_dependencies,
                    } = settings;
                    let dependencies = condition.map(|condition| TargetDependencies {
                        condition,
                        dependencies,
                        dev_dependencies,
                        build_dependencies,
                    });
                    tables.push(TargetTable {
                        cfg,
                        build,
                        exports,
                        system_dependencies,
                        run,
                        bundle,
                        generate,
                        conan,
                        dependencies,
                    });
                }
                Ok(Targets(tables))
            }
        }
        deserializer.deserialize_map(Tables)
    }
}

/// One entry of a dependency table, with the condition of its target table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DependencyEntry<'a> {
    pub name: &'a PackageName,
    pub dependency: &'a Dependency,
    pub condition: Option<&'a DependencyCfg>,
}

impl DependencyEntry<'_> {
    /// The table as it is written, such as `[target.'cfg(unix)'.dependencies]`.
    pub fn table(&self, kind: DependencyKind) -> String {
        match self.condition {
            Some(condition) => format!("[target.'{condition}'.{}]", kind.table()),
            None => format!("[{}]", kind.table()),
        }
    }

    pub fn requirement(&self) -> Requirement {
        Requirement {
            condition: self.condition.cloned(),
            ..Requirement::of(self.name, self.dependency)
        }
    }
}

/// A dependency that only target tables declare, as `fracht tree` and
/// `fracht metadata` show it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConditionalDependency<'a> {
    pub name: &'a PackageName,
    /// Of every entry, in file order.
    pub conditions: Vec<&'a DependencyCfg>,
    /// Whether one of them holds on the platform asked about.
    pub holds: bool,
}

impl Manifest {
    /// Every entry of the tables of `kind`: those of the unconditional
    /// table first, then those of the target tables in file order.
    pub fn dependency_entries(
        &self,
        kind: DependencyKind,
    ) -> impl Iterator<Item = DependencyEntry<'_>> {
        let unconditional = match kind {
            DependencyKind::Normal => &self.dependencies,
            DependencyKind::Dev => &self.dev_dependencies,
            DependencyKind::Build => &self.build_dependencies,
        };
        let own = unconditional.iter().map(|(name, dependency)| DependencyEntry {
            name,
            dependency,
            condition: None,
        });
        let conditional = self.target.iter().filter_map(|table| table.dependencies.as_ref());
        let conditional = conditional.flat_map(move |tables| {
            tables.of(kind).iter().map(|(name, dependency)| DependencyEntry {
                name,
                dependency,
                condition: Some(&tables.condition),
            })
        });
        own.chain(conditional)
    }

    /// The requirements of the entries of `kind`, each with its condition.
    pub fn requirements(&self, kind: DependencyKind) -> Vec<Requirement> {
        self.dependency_entries(kind).map(|entry| entry.requirement()).collect()
    }

    /// The first entry for `name` among the tables of `kind`.
    pub fn dependency_named(
        &self,
        kind: DependencyKind,
        name: &PackageName,
    ) -> Option<&Dependency> {
        self.dependency_entries(kind).find(|entry| entry.name == name).map(|entry| entry.dependency)
    }

    /// The names of `kind`, each once, sorted.
    pub fn dependency_names(&self, kind: DependencyKind) -> BTreeSet<&PackageName> {
        self.dependency_entries(kind).map(|entry| entry.name).collect()
    }

    /// The dependencies of `kind` that only target tables declare, sorted by
    /// name, with whether they count on `platform`.
    pub fn conditional_dependencies(
        &self,
        kind: DependencyKind,
        platform: &Platform,
    ) -> Vec<ConditionalDependency<'_>> {
        let mut found: BTreeMap<&PackageName, Option<Vec<&DependencyCfg>>> = BTreeMap::new();
        for entry in self.dependency_entries(kind) {
            let conditions = found.entry(entry.name).or_insert_with(|| Some(Vec::new()));
            match (entry.condition, conditions.as_mut()) {
                (Some(condition), Some(conditions)) => conditions.push(condition),
                _ => *conditions = None,
            }
        }
        found
            .into_iter()
            .filter_map(|(name, conditions)| {
                let conditions = conditions?;
                let holds = conditions.iter().any(|condition| condition.holds(platform));
                Some(ConditionalDependency { name, conditions, holds })
            })
            .collect()
    }

    /// Every `exclude` list, the unconditional one first, each with its table.
    pub fn excludes(&self) -> Vec<(Table, &[RelativePath])> {
        let conditional = self
            .target
            .iter()
            .map(|table| (Table::Build(Some(table.cfg.clone())), &table.build.exclude[..]));
        std::iter::once((Table::Build(None), &self.build.exclude[..])).chain(conditional).collect()
    }

    /// The manifest as it reads where `facts` hold: the lists of the target
    /// tables that apply are appended to the unconditional ones, in file
    /// order, and no target table is left.
    pub fn for_target(&self, facts: &CfgFacts<'_>) -> Self {
        let mut manifest = self.clone();
        manifest.target = Targets::default();
        let (build, exports) = (&mut manifest.build, &mut manifest.exports);
        for table in self.target.iter().filter(|table| table.cfg.matches(facts)) {
            let (more, more_exports) = (&table.build, &table.exports);
            build.lists.extend(&more.lists);
            build.exclude.extend(more.exclude.iter().cloned());
            if let Some(sources) = &mut build.sources {
                sources.extend(more.sources.iter().cloned());
            }
            build.cmake.options.extend(more.cmake.options.clone());
            build.test.lists.extend(&more.test.lists);
            exports.lists.extend(&more_exports.lists);
            exports.system_libs.extend(more_exports.system_libs.iter().cloned());
            exports.libs.extend(more_exports.libs.iter().cloned());
            exports.pkg_config.extend(more_exports.pkg_config.iter().cloned());
            manifest.system_dependencies.extend(table.system_dependencies.clone());
            manifest.run.env.extend(table.run.env.clone());
            manifest.bundle.copy.extend(table.bundle.copy.iter().cloned());
            manifest.bundle.env.extend(table.bundle.env.clone());
            manifest.generate.extend(table.generate.iter().cloned());
            if let Some(conan) = &mut manifest.conan {
                *conan = conan.with(&table.conan);
            }
        }
        manifest
    }

    /// `[run.env]` where `facts` hold: the variables of the target tables
    /// that apply replace those of the same name, the later table winning.
    pub fn run_env_on(&self, facts: &CfgFacts<'_>) -> BTreeMap<VariableName, RunValue> {
        let mut env = self.run.env.clone();
        for table in self.target.iter().filter(|table| table.cfg.matches(facts)) {
            env.extend(table.run.env.clone());
        }
        env
    }

    /// `[bundle]` where `facts` hold, combined as [`Manifest::for_target`] does.
    pub fn bundle_on(&self, facts: &CfgFacts<'_>) -> BundleTable {
        let mut bundle = self.bundle.clone();
        for table in self.target.iter().filter(|table| table.cfg.matches(facts)) {
            bundle.copy.extend(table.bundle.copy.iter().cloned());
            bundle.env.extend(table.bundle.env.clone());
        }
        bundle
    }

    /// The profiles of `[target.'cfg(…)'.conan]` that apply where `facts` hold, the later table winning.
    pub fn conan_profiles_on(&self, facts: &CfgFacts<'_>) -> TargetConan {
        let mut profiles = TargetConan::default();
        for table in self.target.iter().filter(|table| table.cfg.matches(facts)) {
            profiles.extend(&table.conan);
        }
        profiles
    }

    /// Every step of `[[generate]]` and of the target tables, the unconditional ones first, each
    /// with the condition of its table.
    pub fn all_generate(&self) -> impl Iterator<Item = (Option<&Cfg>, &GenerateTable)> {
        let own = self.generate.iter().map(|step| (None, step));
        let conditional = self
            .target
            .iter()
            .flat_map(|table| table.generate.iter().map(move |step| (Some(&table.cfg), step)));
        own.chain(conditional)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feature::FeatureSet;
    use crate::manifest::testing::parse_with;
    use crate::target::{CompilerKind, Target};

    const LINUX_GCC: (&str, CompilerKind) = ("x86_64-pc-linux-gnu", CompilerKind::Gcc);
    const MAC_CLANG: (&str, CompilerKind) = ("arm64-apple-darwin25.1.0", CompilerKind::Clang);
    const MINGW_GCC: (&str, CompilerKind) = ("x86_64-w64-mingw32", CompilerKind::Gcc);

    fn on(manifest: &Manifest, (triple, compiler): (&str, CompilerKind)) -> Manifest {
        with(manifest, (triple, compiler), &[])
    }

    fn with(
        manifest: &Manifest,
        (triple, compiler): (&str, CompilerKind),
        on: &[&str],
    ) -> Manifest {
        let target = Target::from_triple(triple);
        let features: FeatureSet = on.iter().map(|name| name.parse().unwrap()).collect();
        manifest.for_target(&CfgFacts { target: &target, compiler, features: &features })
    }

    const PER_PLATFORM: &str = "\
[build]
defines = [\"ALWAYS\"]
flags = [\"-fall\"]

[target.'cfg(windows)'.build]
defines = [\"NOMINMAX\"]

[target.'cfg(os = \"macos\")'.exports]
link-flags = [\"-framework\", \"Cocoa\"]

[target.'cfg(unix)'.build]
flags = [\"-funix\"]
link-flags = [\"-rdynamic\"]

[target.'cfg(os = \"linux\")'.exports]
system-libs = [\"dl\", \"m\"]

[target.'cfg(all(unix, compiler = \"gcc\"))'.build]
flags = [\"-fgcc-unix\"]
defines = [\"GCC_UNIX\"]

[target.'cfg(not(windows))'.build]
exclude = [\"src/**/*_win32.cpp\"]

[target.'cfg(windows)'.exports]
system-libs = [\"ws2_32\"]
defines = [\"WIN\"]
";

    #[test]
    fn target_tables_apply_where_their_condition_holds_in_file_order() {
        let manifest = parse_with(PER_PLATFORM).unwrap();
        let conditions: Vec<&str> =
            manifest.target.iter().map(|table| table.cfg.as_str()).collect();
        assert_eq!(
            conditions,
            [
                "cfg(windows)",
                "cfg(os = \"macos\")",
                "cfg(unix)",
                "cfg(os = \"linux\")",
                "cfg(all(unix, compiler = \"gcc\"))",
                "cfg(not(windows))",
            ],
            "tables of one condition are one table, in the order it first appears"
        );

        let linux = on(&manifest, LINUX_GCC);
        assert!(linux.target.iter().next().is_none());
        assert_eq!(linux.build.lists.defines, ["ALWAYS", "GCC_UNIX"]);
        assert_eq!(linux.build.lists.flags, ["-fall", "-funix", "-fgcc-unix"]);
        assert_eq!(linux.build.lists.link_flags, ["-rdynamic"]);
        let exclude: Vec<&str> = linux.build.exclude.iter().map(RelativePath::as_str).collect();
        assert_eq!(exclude, ["src/**/*_win32.cpp"]);
        let libs: Vec<&str> = linux.exports.system_libs.iter().map(SystemLib::as_str).collect();
        assert_eq!(libs, ["dl", "m"]);
        assert!(linux.exports.lists.link_flags.is_empty());

        let mac = on(&manifest, MAC_CLANG);
        assert_eq!(mac.build.lists.defines, ["ALWAYS"]);
        assert_eq!(mac.build.lists.flags, ["-fall", "-funix"]);
        assert_eq!(mac.exports.lists.link_flags, ["-framework", "Cocoa"]);
        assert!(mac.exports.system_libs.is_empty());

        let windows = on(&manifest, MINGW_GCC);
        assert_eq!(windows.build.lists.defines, ["ALWAYS", "NOMINMAX"]);
        assert_eq!(windows.build.lists.flags, ["-fall"]);
        assert!(windows.build.exclude.is_empty() && windows.build.lists.link_flags.is_empty());
        assert_eq!(windows.exports.lists.defines, ["WIN"]);
        assert_eq!(windows.exports.system_libs[0].as_str(), "ws2_32");

        let unknown = on(&manifest, ("riscv64-unknown-elf", CompilerKind::Gcc));
        assert_eq!(unknown.build.lists.flags, ["-fall"]);
        assert_eq!(unknown.build.exclude.len(), 1, "only `not(…)` holds on an unknown target");
    }

    #[test]
    fn conditional_cmake_options_override_in_file_order() {
        let manifest = parse_with(
            "[build]\nsystem = \"cmake\"\n[build.cmake]\noptions = { A = \"base\", B = \"base\" }\n\
             [target.'cfg(unix)'.build.cmake]\noptions = { A = \"unix\", C = \"unix\" }\n\
             [target.'cfg(os = \"linux\")'.build.cmake]\noptions = { C = \"linux\" }\n\
             [target.'cfg(unix)'.exports]\nlibs = [\"extra\"]\n",
        )
        .unwrap();
        let options = |manifest: &Manifest| {
            let options = manifest.build.cmake.options.iter();
            options.map(|(name, value)| format!("{name}={value}")).collect::<Vec<_>>()
        };
        assert_eq!(options(&on(&manifest, LINUX_GCC)), ["A=unix", "B=base", "C=linux"]);
        assert_eq!(options(&on(&manifest, MAC_CLANG)), ["A=unix", "B=base", "C=unix"]);
        assert_eq!(options(&on(&manifest, MINGW_GCC)), ["A=base", "B=base"]);
        assert_eq!(on(&manifest, MAC_CLANG).exports.libs, ["extra"]);
    }

    #[test]
    fn conditional_system_dependencies_add_to_and_replace_the_unconditional_ones() {
        let manifest = parse_with(
            "[features]\ngui = []\n[system-dependencies]\nzlib = \"1\"\nssl = \"1\"\n\
             [target.'cfg(os = \"linux\")'.system-dependencies]\nuuid = \"*\"\nssl = \"3\"\n\
             [target.'cfg(feature = \"gui\")'.system-dependencies]\nQt6Widgets = \"6\"\n",
        )
        .unwrap();
        let entries = |manifest: &Manifest| {
            let entries = manifest.system_dependencies.iter();
            entries
                .map(|(name, dependency)| format!("{name} {}", dependency.version))
                .collect::<Vec<_>>()
        };
        assert_eq!(entries(&on(&manifest, LINUX_GCC)), ["ssl ^3", "uuid *", "zlib ^1"]);
        assert_eq!(entries(&on(&manifest, MAC_CLANG)), ["ssl ^1", "zlib ^1"]);
        assert_eq!(
            entries(&with(&manifest, MAC_CLANG, &["gui"])),
            ["Qt6Widgets ^6", "ssl ^1", "zlib ^1"]
        );
        let error = parse_with("[target.'cfg(unix)'.system-dependencies]\nz = 1\n").unwrap_err();
        assert!(error.to_string().contains("a version requirement such as"), "{error}");
    }

    #[test]
    fn conditional_sources_add_to_the_sources_of_a_recipe() {
        let manifest = parse_with(
            "[build]\nsources = [\"src/*.c\"]\n\
             [target.'cfg(windows)'.build]\nsources = [\"src/win/*.c\"]\n\
             [target.'cfg(unix)'.build]\nsources = [\"src/unix/*.c\"]\n",
        )
        .unwrap();
        assert_eq!(on(&manifest, MINGW_GCC).build.sources.unwrap(), ["src/*.c", "src/win/*.c"]);
        assert_eq!(on(&manifest, LINUX_GCC).build.sources.unwrap(), ["src/*.c", "src/unix/*.c"]);

        let error = parse_with("[target.'cfg(windows)'.build]\nsources = [\"src/w.c\"]\n")
            .unwrap_err()
            .to_string();
        assert!(
            error.starts_with(
                "`sources` under [target.'cfg(windows)'.build] adds to `sources` under [build], \
                 which this package does not have"
            ),
            "{error}"
        );
    }

    #[test]
    fn conditional_exclude_is_refused_for_cmake_like_the_unconditional_one() {
        let error = parse_with(
            "[build]\nsystem = \"cmake\"\n[target.'cfg(unix)'.build]\nexclude = [\"a.c\"]\n",
        )
        .unwrap_err();
        assert!(error.to_string().starts_with("`exclude` under [build]"), "{error}");
        let error = parse_with("[target.'cfg(unix)'.build]\nexclude = [\"../a.c\"]\n").unwrap_err();
        assert!(error.to_string().contains("leaves the package through `..`"), "{error}");
    }

    #[test]
    fn what_cannot_be_conditional_is_named_at_its_line() {
        for (toml, line, message) in [
            (
                "[target.'cfg(unix)'.profile.release]\nopt-level = 3\n",
                5,
                "`profile` cannot be made conditional; [target.'cfg(…)'] takes `build`, `exports`, `system-dependencies`, `run`, `bundle`, `generate`, `conan`, `dependencies`, `dev-dependencies` and `build-dependencies`",
            ),
            (
                "[target.'cfg(unix)'.build]\nsystem = \"cmake\"\n",
                6,
                "`system` cannot be made conditional; [target.'cfg(…)'.build] takes `defines`, \
                 `flags`, `link-flags`, `exclude`, `sources`, `cmake` and `test`",
            ),
            (
                "[target.'cfg(unix)'.build]\ninclude-dirs = [\"x\"]\n",
                6,
                "`include-dirs` cannot be made conditional",
            ),
            (
                "[target.'cfg(unix)'.build.cmake]\nsource-dir = \"x\"\n",
                6,
                "`source-dir` cannot be made conditional; [target.'cfg(…)'.build.cmake] takes `options`",
            ),
            (
                "[target.'cfg(unix)'.build.cmake]\nminimum = \"3.5\"\n",
                6,
                "`minimum` cannot be made conditional",
            ),
            (
                "[target.'cfg(unix)'.exports]\ninclude-dirs = [\"x\"]\n",
                6,
                "`include-dirs` cannot be made conditional; [target.'cfg(…)'.exports] takes \
                 `defines`, `flags`, `link-flags`, `system-libs`, `libs` and `pkg-config`",
            ),
            (
                "[target.'cfg(unix)'.build]\ndefine = [\"X\"]\n",
                6,
                "unknown key `define` under [target.'cfg(…)'.build]; it takes `defines`",
            ),
            (
                "[target.'cfg(unix)'.export]\n",
                5,
                "unknown key `export` under [target.'cfg(…)']; it takes `build`, `exports`, `system-dependencies`, `run`, `bundle`, `generate`, `conan`, `dependencies`, `dev-dependencies` and `build-dependencies`",
            ),
            (
                "[target.'cfg(os = \"mac\")'.build]\n",
                5,
                "unknown value \"mac\" for `os`; the values are \"linux\", \"macos\", \"windows\" and \"freebsd\"",
            ),
            ("[target.x86_64-pc-linux-gnu.build]\n", 5, "`x86_64-pc-linux-gnu` is not a condition"),
            (
                "[target.'cfg(unix)'.dependencies]\nfmt = \"1\"\n\
                 [target.'cfg(feature = \"x\")'.dependencies]\nfmt = \"1\"\n",
                7,
                "names the feature `x`, but a dependency cannot depend on a feature",
            ),
            (
                "[target.'cfg(unix)'.exports]\nsystem-libs = [\"-ldl\"]\n",
                6,
                "write \"dl\" for -ldl",
            ),
        ] {
            let error = parse_with(toml).unwrap_err().to_string();
            assert!(error.contains(&format!("line {line}")), "{toml}: {error}");
            assert!(error.contains(message), "{toml}: {error}");
        }
    }

    #[test]
    fn test_settings_are_read_and_made_conditional() {
        let manifest = parse_with(
            "[build]\ndefines = [\"A\"]\n\
             [build.test]\ndefines = [\"DATA=\\\"${package-dir}/tests/data\\\"\"]\nflags = [\"-Wno-unused\"]\n\
             [target.'cfg(unix)'.build.test]\ndefines = [\"UNIX_TEST\"]\n\
             [target.'cfg(windows)'.build.test]\nflags = [\"-fwin\"]\n",
        )
        .unwrap();
        assert_eq!(manifest.build.test.lists.defines, ["DATA=\"${package-dir}/tests/data\""]);
        let linux = on(&manifest, LINUX_GCC);
        assert_eq!(
            linux.build.test.lists.defines,
            ["DATA=\"${package-dir}/tests/data\"", "UNIX_TEST"]
        );
        assert_eq!(linux.build.test.lists.flags, ["-Wno-unused"]);
        assert_eq!(linux.build.lists.defines, ["A"]);
        assert_eq!(on(&manifest, MINGW_GCC).build.test.lists.flags, ["-Wno-unused", "-fwin"]);

        for (toml, message) in [
            ("[build.test]\nlink-flags = [\"-x\"]\n", "unknown field `link-flags`"),
            (
                "[target.'cfg(unix)'.build.test]\nsources = [\"x\"]\n",
                "unknown key `sources` under [target.'cfg(…)'.build.test]; it takes `defines` and `flags`",
            ),
        ] {
            let error = parse_with(toml).unwrap_err().to_string();
            assert!(error.contains(message) && error.contains("line 6"), "{error}");
        }
        for (toml, reason) in [
            (
                "[build]\nsystem = \"cmake\"\n[build.test]\ndefines = [\"T\"]\n",
                "is built with CMake",
            ),
            (
                "[build]\nsources = [\"a.cc\"]\n[target.'cfg(unix)'.build.test]\nflags = [\"-x\"]\n",
                "names its `sources` under [build]",
            ),
        ] {
            let error = parse_with(toml).unwrap_err().to_string();
            let expected =
                format!("[build.test] needs the fixed layout, but this package {reason}");
            assert!(error.starts_with(&expected), "{error}");
        }
    }

    fn env_of(manifest: &Manifest) -> Vec<String> {
        manifest.run.env.iter().map(|(name, value)| format!("{name}={}", value.as_str())).collect()
    }

    #[test]
    fn conditional_run_env_adds_and_replaces_with_the_later_table_winning() {
        let manifest = parse_with(
            "[features]\ngui = []\n\
             [run.env]\nA = \"base\"\nB = \"base\"\n\
             [target.'cfg(unix)'.run.env]\nB = \"unix\"\nC = \"${package-dir}/unix\"\n\
             [target.'cfg(os = \"macos\")'.run.env]\nC = \"mac\"\n\
             [target.'cfg(feature = \"gui\")'.run.env]\nD = \"gui\"\n",
        )
        .unwrap();
        assert_eq!(env_of(&manifest), ["A=base", "B=base"], "the unconditional table is unchanged");
        assert_eq!(
            env_of(&on(&manifest, LINUX_GCC)),
            ["A=base", "B=unix", "C=${package-dir}/unix"]
        );
        assert_eq!(env_of(&on(&manifest, MAC_CLANG)), ["A=base", "B=unix", "C=mac"]);
        assert_eq!(env_of(&on(&manifest, MINGW_GCC)), ["A=base", "B=base"]);
        assert_eq!(
            env_of(&with(&manifest, MINGW_GCC, &["gui"])),
            ["A=base", "B=base", "D=gui"],
            "a feature condition follows the features that are on"
        );
        let target = Target::from_triple(MAC_CLANG.0);
        let features: FeatureSet = ["gui"].iter().map(|name| name.parse().unwrap()).collect();
        let facts = CfgFacts { target: &target, compiler: MAC_CLANG.1, features: &features };
        let alone: Vec<String> = manifest
            .run_env_on(&facts)
            .iter()
            .map(|(name, value)| format!("{name}={}", value.as_str()))
            .collect();
        assert_eq!(alone, env_of(&manifest.for_target(&facts)));

        for (toml, message) in [
            (
                "[target.'cfg(unix)'.run.env]\nA = \"${HOME}\"\n",
                "the only placeholder under [run.env] is `${package-dir}`",
            ),
            (
                "[target.'cfg(unix)'.run.env]\n1A = \"x\"\n",
                "is not the name of an environment variable",
            ),
            (
                "[target.'cfg(unix)'.run]\nenvs = {}\n",
                "unknown key `envs` under [target.'cfg(…)'.run]; it takes `env`",
            ),
        ] {
            let error = parse_with(toml).unwrap_err().to_string();
            assert!(error.contains(message), "{toml}: {error}");
        }
    }

    #[test]
    fn conditional_bundle_adds_copies_and_replaces_variables() {
        let manifest = parse_with(
            "[[bundle.copy]]\nfrom = \"assets\"\nto = \"share/assets\"\n\
             [bundle.env]\nDATA = \"${bundle-dir}/share\"\nKEEP = \"k\"\n\
             [[target.'cfg(os = \"linux\")'.bundle.copy]]\nfrom = \"assets/linux\"\nto = \"share/linux\"\n\
             [target.'cfg(os = \"linux\")'.bundle.env]\nDATA = \"${bundle-dir}/share/linux\"\n\
             [[target.'cfg(unix)'.bundle.copy]]\nfrom = \"assets/unix\"\nto = \"share/unix\"\n",
        )
        .unwrap();
        let copies = |manifest: &Manifest| -> Vec<String> {
            manifest.bundle.copy.iter().map(|entry| entry.from.to_string()).collect()
        };
        assert_eq!(copies(&manifest), ["assets"]);
        let linux = on(&manifest, LINUX_GCC);
        assert_eq!(copies(&linux), ["assets", "assets/linux", "assets/unix"]);
        let data = |manifest: &Manifest| -> Vec<String> {
            manifest.bundle.env.values().map(|value| value.as_str().to_owned()).collect()
        };
        assert_eq!(data(&linux), ["${bundle-dir}/share/linux", "k"]);
        let mac = on(&manifest, MAC_CLANG);
        assert_eq!(copies(&mac), ["assets", "assets/unix"]);
        assert_eq!(data(&mac), ["${bundle-dir}/share", "k"]);
        assert_eq!(copies(&on(&manifest, MINGW_GCC)), ["assets"]);
        let target = Target::from_triple(LINUX_GCC.0);
        let features = FeatureSet::default();
        let facts = CfgFacts { target: &target, compiler: LINUX_GCC.1, features: &features };
        assert_eq!(manifest.bundle_on(&facts), linux.bundle);

        for (toml, message) in [
            (
                "[[target.'cfg(unix)'.bundle.copy]]\nfrom = \"../x\"\nto = \"y\"\n",
                "leaves the package through `..`",
            ),
            (
                "[target.'cfg(unix)'.bundle.env]\nA = \"${HOME}\"\n",
                "the only placeholder under [bundle.env] is `${bundle-dir}`",
            ),
            (
                "[target.'cfg(unix)'.bundle]\nmode = 1\n",
                "unknown key `mode` under [target.'cfg(…)'.bundle]; it takes `copy` and `env`",
            ),
        ] {
            let error = parse_with(toml).unwrap_err().to_string();
            assert!(error.contains(message), "{toml}: {error}");
        }
    }

    const STEP: &str = "name = \"plist\"\ntool = \"tools/make\"\ninputs = [\"Info.plist.in\"]\n\
                        args = [\"${output}\"]\noutputs = [\"Info.plist.h\"]\n";

    fn steps(manifest: &Manifest) -> Vec<String> {
        manifest.generate.iter().map(|step| step.name.to_string()).collect()
    }

    #[test]
    fn conditional_generate_steps_exist_where_their_condition_holds() {
        let manifest = parse_with(&format!(
            "[features]\ngui = []\n\
             [[generate]]\nname = \"base\"\ntool = \"t\"\ninputs = []\noutputs = [\"b.h\"]\n\
             [[target.'cfg(os = \"macos\")'.generate]]\n{STEP}public = true\n\
             [[target.'cfg(feature = \"gui\")'.generate]]\n{}",
            STEP.replace("plist", "gui").replace("Info.plist.h", "gui.h")
        ))
        .unwrap();
        assert_eq!(steps(&manifest), ["base"]);
        assert_eq!(steps(&on(&manifest, LINUX_GCC)), ["base"]);
        assert_eq!(steps(&on(&manifest, MAC_CLANG)), ["base", "plist"]);
        assert!(on(&manifest, MAC_CLANG).generate[1].public);
        assert_eq!(steps(&with(&manifest, LINUX_GCC, &["gui"])), ["base", "gui"]);
        assert_eq!(steps(&with(&manifest, MAC_CLANG, &["gui"])), ["base", "plist", "gui"]);
        let all: Vec<_> = manifest
            .all_generate()
            .map(|(cfg, step)| (cfg.map(Cfg::as_str), step.name.as_str()))
            .collect();
        assert_eq!(
            all,
            [
                (None, "base"),
                (Some("cfg(os = \"macos\")"), "plist"),
                (Some("cfg(feature = \"gui\")"), "gui")
            ]
        );
    }

    #[test]
    fn step_names_are_unique_across_the_package_whatever_the_conditions() {
        let step = |name: &str| {
            format!("name = \"{name}\"\ntool = \"t\"\ninputs = []\noutputs = [\"{name}.h\"]\n")
        };
        for (toml, first, second) in [
            (
                format!(
                    "[[generate]]\n{}[[target.'cfg(os = \"macos\")'.generate]]\n{}",
                    step("x"),
                    step("x")
                ),
                "[[generate]]",
                "[[target.'cfg(os = \"macos\")'.generate]]",
            ),
            (
                format!(
                    "[[target.'cfg(os = \"macos\")'.generate]]\n{}[[target.'cfg(os = \"linux\")'.generate]]\n{}",
                    step("x"),
                    step("x")
                ),
                "[[target.'cfg(os = \"macos\")'.generate]]",
                "[[target.'cfg(os = \"linux\")'.generate]]",
            ),
        ] {
            let error = parse_with(&toml).unwrap_err().to_string();
            assert!(
                error.starts_with(&format!(
                    "[[generate]] `x` is declared under {first} and under {second}\n  every step needs a name of its own across the package, also when the conditions exclude each other"
                )),
                "{error}"
            );
        }
        let error = parse_with(&format!("[[generate]]\n{}[[generate]]\n{}", step("x"), step("x")))
            .unwrap_err()
            .to_string();
        assert!(error.starts_with("two [[generate]] tables are named `x`"), "{error}");
    }

    #[test]
    fn a_conditional_step_is_checked_like_an_unconditional_one() {
        let error = parse_with(
            "[[target.'cfg(unix)'.generate]]\nname = \"g\"\ntool = \"${bin:gen}\"\ninputs = []\noutputs = [\"a.h\"]\n",
        )
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("names `gen`, but the package has no [build-dependencies]"),
            "{error}"
        );
        let error = parse_with(
            "[build]\nsystem = \"cmake\"\n\
             [[target.'cfg(unix)'.generate]]\nname = \"g\"\ntool = \"t\"\ninputs = []\noutputs = [\"a.h\"]\n",
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("[[generate]] `g` is in a package that CMake builds"), "{error}");
        let error = parse_with(
            "[[target.'cfg(unix)'.generate]]\nname = \"g\"\ntool = \"${pkg-config:zlib:x}\"\ninputs = []\noutputs = [\"a.h\"]\n",
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("zlib"), "{error}");
    }

    #[test]
    fn conditional_conan_profiles_replace_those_of_conan() {
        let manifest = parse_with(
            "[conan]\nconanfile = \"conanfile.txt\"\nprofile = \"base\"\nbuild-profile = \"native\"\n\
             [target.'cfg(arch = \"aarch64\")'.conan]\nprofile = \"profiles/aarch64\"\n\
             [target.'cfg(unix)'.conan]\nprofile = \"profiles/unix\"\nbuild-profile = \"profiles/x86_64\"\n",
        )
        .unwrap();
        let shown = |manifest: &Manifest| manifest.conan.as_ref().unwrap().to_string();
        assert_eq!(shown(&manifest), "conanfile.txt with profile base and build profile native");
        assert_eq!(
            shown(&on(&manifest, LINUX_GCC)),
            "conanfile.txt with profile profiles/unix and build profile profiles/x86_64"
        );
        let arm = ("aarch64-linux-gnu", CompilerKind::Gcc);
        assert_eq!(
            shown(&on(&manifest, arm)),
            "conanfile.txt with profile profiles/unix and build profile profiles/x86_64",
            "of two tables that hold and set one key, the later wins"
        );
        assert_eq!(shown(&on(&manifest, MINGW_GCC)), shown(&manifest));
        let target = Target::from_triple(arm.0);
        let features = FeatureSet::default();
        let facts = CfgFacts { target: &target, compiler: arm.1, features: &features };
        let profiles = manifest.conan_profiles_on(&facts);
        assert_eq!(profiles.profile.unwrap().as_str(), "profiles/unix");

        let aarch64_only = parse_with(
            "[conan]\nconanfile = \"c.txt\"\n[target.'cfg(arch = \"aarch64\")'.conan]\nprofile = \"p\"\n",
        )
        .unwrap();
        assert_eq!(shown(&on(&aarch64_only, arm)), "c.txt with profile p");
        assert_eq!(shown(&on(&aarch64_only, LINUX_GCC)), "c.txt");
    }

    #[test]
    fn only_the_profiles_of_conan_can_be_conditional_and_conan_must_exist() {
        for (toml, message) in [
            (
                "[conan]\nconanfile = \"a.txt\"\n[target.'cfg(unix)'.conan]\nconanfile = \"b.txt\"\n",
                "`conanfile` cannot be made conditional; [target.'cfg(…)'.conan] takes `profile` and `build-profile`",
            ),
            (
                "[conan]\nconanfile = \"a.txt\"\n[target.'cfg(unix)'.conan]\nprofiles = \"b\"\n",
                "unknown key `profiles` under [target.'cfg(…)'.conan]; it takes `profile` and `build-profile`",
            ),
            (
                "[target.'cfg(unix)'.conan]\nprofile = \"p\"\n",
                "[target.'cfg(unix)'.conan] has no [conan] to change\n  `conanfile` cannot be conditional: write [conan] with it",
            ),
            (
                "[conan]\nconanfile = \"a.txt\"\n[target.'cfg(unix)'.conan]\nprofile = \"\"\n",
                "profile",
            ),
        ] {
            let error = parse_with(toml).unwrap_err().to_string();
            assert!(error.contains(message), "{toml}: {error}");
        }
    }

    #[test]
    fn feature_tables_apply_where_the_feature_is_on() {
        let manifest = parse_with(
            "[features]\ndefault = [\"tls\"]\ntls = []\ncompress = []\n\
             [build.cmake]\n\
             [target.'cfg(feature = \"tls\")'.exports]\ndefines = [\"HTTP_TLS\"]\n\
             [target.'cfg(not(feature = \"tls\"))'.build]\nexclude = [\"src/tls/**\"]\n\
             [target.'cfg(all(unix, feature = \"compress\"))'.build]\ndefines = [\"ZIP\"]\n",
        )
        .unwrap();
        let tls = with(&manifest, LINUX_GCC, &["default", "tls"]);
        assert_eq!(tls.exports.lists.defines, ["HTTP_TLS"]);
        assert!(tls.build.exclude.is_empty() && tls.build.lists.defines.is_empty());
        let plain = with(&manifest, LINUX_GCC, &["compress"]);
        assert!(plain.exports.lists.defines.is_empty());
        assert_eq!(plain.build.exclude.len(), 1);
        assert_eq!(plain.build.lists.defines, ["ZIP"]);
        assert!(with(&manifest, MINGW_GCC, &["compress"]).build.lists.defines.is_empty());
    }

    #[test]
    fn a_condition_on_an_undeclared_feature_lists_the_declared_ones() {
        let error = parse_with(
            "[features]\ntls = []\ncompress = []\n[target.'cfg(any(unix, feature = \"tsl\"))'.build]\n",
        )
        .unwrap_err()
        .to_string();
        assert_eq!(
            error,
            "[target.'cfg(any(unix, feature = \"tsl\"))'] names the feature `tsl`, which this \
             package does not declare, so the table would never apply\n  \
             its features are `compress` and `tls`; correct the name or declare the feature \
             under [features]"
        );
        let error = parse_with("[target.'cfg(feature = \"tls\")'.exports]\n").unwrap_err();
        assert!(
            error.to_string().ends_with(
                "would never apply\n  it has no [features] table; declare the feature there"
            ),
            "{error}"
        );
        let error = parse_with("[target.'cfg(unix)'.features]\n").unwrap_err().to_string();
        assert!(error.contains("`features` cannot be made conditional"), "{error}");
    }

    #[test]
    fn target_tables_survive_a_package_without_them_unchanged() {
        let manifest = parse_with("[build]\ndefines = [\"A\"]\n").unwrap();
        assert_eq!(on(&manifest, LINUX_GCC), manifest);
    }
}
