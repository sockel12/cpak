//! The `[target.'cfg(…)']` tables and the manifest as it reads on a target.

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, Visitor};

use super::keyed::{Key, Unknown, conditional_table, keyed_table};
use super::tables::{DEFINES, FLAGS, LINK_FLAGS};
use super::{Lists, Manifest, Table};
use crate::cmake::OptionName;
use crate::name::{LibName, SystemLib};
use crate::path::RelativePath;
use crate::pkg_config::{ModuleName, SystemDependency};
use crate::placeholder::Expandable;
use crate::target::{Cfg, CfgFacts};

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
}

conditional_table!(
    TargetSettings, "",
    unconditional: [
        "package", "dependencies", "dev-dependencies", "build-dependencies", "profile", "tools",
        "source", "target", "features"
    ],
    { "build" => build, "exports" => exports, "system-dependencies" => system_dependencies }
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
                    let TargetSettings { build, exports, system_dependencies } =
                        map.next_value()?;
                    tables.push(TargetTable { cfg, build, exports, system_dependencies });
                }
                Ok(Targets(tables))
            }
        }
        deserializer.deserialize_map(Tables)
    }
}

impl Manifest {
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
        }
        manifest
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
                "[target.'cfg(unix)'.dependencies]\nfmt = \"10\"\n",
                5,
                "`dependencies` cannot be made conditional; [target.'cfg(…)'] takes `build`, `exports` and `system-dependencies`\n  \
                 dependencies are the same on every system; declare them under [dependencies]",
            ),
            ("[target.'cfg(unix)'.dev-dependencies]\n", 5, "declare them under [dev-dependencies]"),
            (
                "[target.'cfg(unix)'.build-dependencies]\n",
                5,
                "declare them under [build-dependencies]",
            ),
            (
                "[target.'cfg(unix)'.profile.release]\nopt-level = 3\n",
                5,
                "`profile` cannot be made conditional; [target.'cfg(…)'] takes `build`, `exports` and `system-dependencies`",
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
                "unknown key `export` under [target.'cfg(…)']; it takes `build`, `exports` and `system-dependencies`",
            ),
            (
                "[target.'cfg(os = \"mac\")'.build]\n",
                5,
                "unknown value \"mac\" for `os`; the values are \"linux\", \"macos\", \"windows\" and \"freebsd\"",
            ),
            ("[target.x86_64-pc-linux-gnu.build]\n", 5, "`x86_64-pc-linux-gnu` is not a condition"),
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
