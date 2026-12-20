//! The contents of `Fracht.toml`. A manifest in a project describes a native
//! package; one with a `[source]` table is a recipe for someone else's code.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::c_std::CStd;
use crate::checksum::Sha256;
use crate::cxx_std::CxxStandard;
use crate::feature::Features;
use crate::layout;
use crate::name::PackageName;
use crate::version::{Version, VersionReq};

mod check;
mod conditional;
mod dependency;
mod keyed;
mod profile;
mod tables;

pub use self::conditional::{
    TargetBuild, TargetBuildTest, TargetCMake, TargetExports, TargetTable, Targets,
};
pub use self::dependency::{Dependency, GitReference};
pub use self::profile::{LinkMode, OptLevel, Profile, ProfileError, ProfileKind, Profiles};
pub use self::tables::{Build, BuildSystem, BuildTest, CMake, Exports, Lists, ProgramTable, Table};
pub use crate::name::SystemLib;
pub use crate::path::RelativePath;

const GOOGLETEST: &str = "googletest";

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Manifest {
    pub package: Package,
    #[serde(default)]
    pub dependencies: BTreeMap<PackageName, Dependency>,
    #[serde(default)]
    pub dev_dependencies: BTreeMap<PackageName, Dependency>,
    #[serde(default)]
    pub build: Build,
    #[serde(default)]
    pub exports: Exports,
    pub source: Option<Source>,
    #[serde(default)]
    pub profile: Profiles,
    /// Required versions of external tools such as clang-format, by program name.
    #[serde(default, deserialize_with = "crate::tools::requirements")]
    pub tools: BTreeMap<String, VersionReq>,
    /// Programs besides `src/main.cpp` and `src/bin/`, from `[[bin]]`.
    #[serde(default, rename = "bin")]
    pub programs: Vec<ProgramTable>,
    /// Test programs besides the default one, from `[[test]]`.
    #[serde(default, rename = "test")]
    pub test_programs: Vec<ProgramTable>,
    #[serde(default)]
    pub target: Targets,
    #[serde(default)]
    pub features: Features,
}

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("{0}")]
    Syntax(#[from] toml::de::Error),
    #[error(
        "`{key}` under [build] is for recipes, which name their `sources`; this package uses the fixed layout\n  \
         its public headers belong in include/, private ones next to the sources in src/"
    )]
    RecipeOnly { key: &'static str },
    #[error("`{key}` under {table} has no effect, because {reason}\n  {advice}")]
    NoEffect { key: &'static str, table: Table, reason: String, advice: &'static str },
    #[error(
        "`{list}` under {table} has an empty entry\n  \
         on the command line it would take the next argument with it; remove the entry"
    )]
    EmptyEntry { list: &'static str, table: Table },
    #[error(
        "`exclude` under [build] chooses among the files fracht compiles, but CMake builds this package\n  \
         leave the files out in its CMakeLists.txt or switch them off through `options` under [build.cmake]"
    )]
    ExcludeWithCMake,
    #[error(
        "`source-dir` under [build.cmake] needs `system = \"cmake\"` under [build]\n  \
         it names the directory with the top-level CMakeLists.txt of a package that CMake builds"
    )]
    SourceDirWithoutCMake,
    #[error(
        "`source-dir` under [build.cmake] is `{dir}`, inside `{build}/{output}`, which fracht \
         replaces when it builds and removes in `fracht clean`\n  \
         keep the CMake project elsewhere in the package, such as in `{build}/cmake`",
        build = layout::BUILD_DIR
    )]
    SourceDirInBuildOutput { dir: String, output: &'static str },
    #[error(
        "{table} needs the fixed layout, but this package {reason}\n  \
         programs and test programs are built only for a package in include/, src/ and tests/"
    )]
    ProgramWithoutFixedLayout { table: &'static str, reason: &'static str },
    #[error(
        "{table} `{name}` has no `sources`\n  name its files, such as sources = [\"{example}\"]"
    )]
    ProgramWithoutSources { table: &'static str, name: String, example: &'static str },
    #[error("two {table} tables are named `{name}`\n  every program needs a name of its own")]
    DuplicateProgram { table: &'static str, name: String },
    #[error(
        "[[test]] `{name}` has the name of the package\n  \
         that is the name of the default test program, made from the tests no [[test]] claims; \
         choose another name"
    )]
    TestNamedLikePackage { name: String },
    #[error(
        "[[test]] `{name}` has the pattern `{pattern}`, which is not below tests/\n  \
         test sources live in tests/; write the pattern relative to the package root, \
         such as `tests/{name}/**`"
    )]
    TestOutsideTests { name: String, pattern: String },
    #[error(
        "`sources` under [target.'{cfg}'.build] adds to `sources` under [build], which this package does not have\n  \
         a package in the fixed layout compiles what is in src/ and tests/; \
         leave files out on some systems with `exclude` under [target.'cfg(…)'.build]"
    )]
    TargetSourcesWithoutSources { cfg: String },
    #[error(
        "[target.'{cfg}'] names the feature `{feature}`, which this package does not declare, \
         so the table would never apply\n  {declared}"
    )]
    UnknownCfgFeature { cfg: String, feature: String, declared: String },
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, ManifestError> {
        let manifest: Self = toml::from_str(text)?;
        let build = &manifest.build;
        let conditional = manifest.target.iter().map(|table| &table.build);
        let excludes = conditional.clone().any(|build| !build.exclude.is_empty());
        if build.system == BuildSystem::Cmake && (!build.exclude.is_empty() || excludes) {
            return Err(ManifestError::ExcludeWithCMake);
        }
        manifest.check_effects()?;
        if build.sources.is_none()
            && let Some(table) =
                manifest.target.iter().find(|table| !table.build.sources.is_empty())
        {
            return Err(ManifestError::TargetSourcesWithoutSources { cfg: table.cfg.to_string() });
        }
        if build.system != BuildSystem::Cmake && build.cmake.source_dir.is_some() {
            return Err(ManifestError::SourceDirWithoutCMake);
        }
        if let Some(dir) = &build.cmake.source_dir {
            let mut parts = dir.as_str().split('/').filter(|part| *part != ".");
            let output = (parts.next() == Some(layout::BUILD_DIR))
                .then(|| parts.next())
                .flatten()
                .and_then(|part| layout::BUILD_OUTPUTS.into_iter().find(|output| *output == part));
            if let Some(output) = output {
                return Err(ManifestError::SourceDirInBuildOutput {
                    dir: dir.as_str().to_owned(),
                    output,
                });
            }
        }
        if manifest.uses_fixed_layout() {
            let set = [
                ("include-dirs", build.include_dirs.is_some()),
                ("private-include-dirs", !build.private_include_dirs.is_empty()),
            ];
            if let Some((key, _)) = set.into_iter().find(|(_, is_set)| *is_set) {
                return Err(ManifestError::RecipeOnly { key });
            }
        }
        manifest.check_targets()?;
        manifest.check_cfg_features()?;
        manifest.check_empty_entries()?;
        Ok(manifest)
    }

    fn check_cfg_features(&self) -> Result<(), ManifestError> {
        for table in self.target.iter() {
            let unknown =
                table.cfg.features().into_iter().find(|name| !self.features.contains(name));
            if let Some(feature) = unknown {
                let declared = if self.features.is_empty() {
                    "it has no [features] table; declare the feature there".to_owned()
                } else {
                    format!(
                        "its features are {}; correct the name or declare the feature under [features]",
                        self.features.listed()
                    )
                };
                return Err(ManifestError::UnknownCfgFeature {
                    cfg: table.cfg.to_string(),
                    feature: feature.to_owned(),
                    declared,
                });
            }
        }
        Ok(())
    }

    /// A native package follows the fixed `include/`, `src/`, `tests/` layout.
    /// Recipes name their sources because upstream projects are laid out freely.
    pub fn uses_fixed_layout(&self) -> bool {
        self.source.is_none()
            && self.build.system == BuildSystem::Native
            && self.build.sources.is_none()
    }

    /// Whether the test programs take a googletest filter. Other frameworks,
    /// such as Catch2 and doctest, take a test spec as a positional argument
    /// and refuse `--gtest_filter`.
    pub fn uses_googletest(&self) -> bool {
        let mut dependencies = self.dependencies.keys().chain(self.dev_dependencies.keys());
        dependencies.any(|name| name.as_str() == GOOGLETEST)
    }

    /// What arranges the files of a package in the fixed layout.
    pub fn layout_rules(&self) -> layout::Rules<'_> {
        layout::Rules {
            package: &self.package.name,
            exclude: &self.build.exclude,
            excludes: self.excludes(),
            programs: &self.programs,
            test_programs: &self.test_programs,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Package {
    pub name: PackageName,
    pub version: Version,
    /// The oldest C++ standard the package compiles with, and the dialect of
    /// its own C++ sources. Required if it has C++ sources.
    pub cxx_std: Option<CxxStandard>,
    /// The standard its C sources are compiled with. Required if it has C sources.
    pub c_std: Option<CStd>,
    pub description: Option<String>,
    pub license: Option<String>,
    /// The upstream version when it is not valid SemVer, e.g. `1.1.1w`.
    pub upstream_version: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Source {
    pub url: String,
    pub sha256: Sha256,
    /// Leading directory inside the archive to drop, e.g. `fmt-10.2.1`.
    pub strip_prefix: Option<String>,
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    pub(crate) const MINIMAL: &str =
        "[package]\nname = \"hello\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n";

    pub(crate) fn parse_with(extra: &str) -> Result<Manifest, ManifestError> {
        Manifest::parse(&format!("{MINIMAL}{extra}"))
    }
}

#[cfg(test)]
mod tests {
    use super::testing::parse_with;
    use super::*;
    use crate::cxx_std::CxxStd;

    #[test]
    fn minimal_manifest_is_a_native_package_with_default_profiles() {
        let manifest = parse_with("").unwrap();
        assert_eq!(manifest.package.name.as_str(), "hello");
        assert_eq!(manifest.package.cxx_std, Some(CxxStd::Cxx17.into()));
        assert_eq!(manifest.package.c_std, None);
        assert!(manifest.uses_fixed_layout());
        assert_eq!(manifest.profile(ProfileKind::Dev).opt_level, OptLevel::O0);
        assert!(!manifest.profile(ProfileKind::Release).debug);
    }

    #[test]
    fn googletest_counts_as_a_dependency_of_either_kind() {
        assert!(parse_with("[dev-dependencies]\ngoogletest = \"1\"\n").unwrap().uses_googletest());
        assert!(parse_with("[dependencies]\ngoogletest = \"1\"\n").unwrap().uses_googletest());
        assert!(!parse_with("[dev-dependencies]\ncatch2 = \"3\"\n").unwrap().uses_googletest());
        assert!(!parse_with("").unwrap().uses_googletest());
    }

    #[test]
    fn error_points_at_the_offending_line() {
        let error =
            Manifest::parse("[package]\nname = \"Hello\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n")
                .unwrap_err()
                .to_string();
        assert!(error.contains("line 2"), "{error}");
        assert!(error.contains("must start with a lowercase letter"), "{error}");
    }

    #[test]
    fn unknown_key_is_an_error() {
        let error = parse_with("[pakage]\n").unwrap_err().to_string();
        assert!(error.contains("pakage"), "{error}");
    }

    #[test]
    fn recipe_is_exempt_from_the_fixed_layout() {
        let digest = "cd".repeat(32);
        let recipe = parse_with(&format!(
            "[source]\nurl = \"https://example.com/x.tar.gz\"\nsha256 = \"{digest}\"\n[build]\nsources = [\"a.cc\"]\n"
        ))
        .unwrap();
        assert!(!recipe.uses_fixed_layout());
    }

    #[test]
    fn exclude_keeps_the_fixed_layout() {
        let manifest =
            parse_with("[build]\nexclude = [\"src/legacy/**\", \"tests/slow_test.cpp\"]\n")
                .unwrap();
        assert!(manifest.uses_fixed_layout());
        let exclude: Vec<&str> = manifest.build.exclude.iter().map(RelativePath::as_str).collect();
        assert_eq!(exclude, ["src/legacy/**", "tests/slow_test.cpp"]);
    }

    #[test]
    fn cmake_source_dir_defaults_to_the_root() {
        let cmake = "[build]\nsystem = \"cmake\"\n";
        assert_eq!(parse_with(cmake).unwrap().build.cmake.source_dir(), ".");
        let manifest =
            parse_with(&format!("{cmake}[build.cmake]\nsource-dir = \"build/cmake\"\n")).unwrap();
        assert_eq!(manifest.build.cmake.source_dir(), "build/cmake");
        for dir in ["build/dev/cmake", "./build/release", "build/package"] {
            let error = parse_with(&format!("{cmake}[build.cmake]\nsource-dir = \"{dir}\"\n"))
                .unwrap_err()
                .to_string();
            assert!(error.contains("which fracht replaces when it builds"), "{error}");
        }
    }

    #[test]
    fn source_choices_are_refused_where_they_would_be_ignored() {
        let error =
            parse_with("[build]\nsystem = \"cmake\"\nexclude = [\"src/a.cpp\"]\n").unwrap_err();
        assert!(error.to_string().starts_with("`exclude` under [build]"), "{error}");
        let error = parse_with("[build.cmake]\nsource-dir = \"build/cmake\"\n").unwrap_err();
        assert!(error.to_string().starts_with("`source-dir` under [build.cmake]"), "{error}");
    }

    #[test]
    fn include_dirs_are_refused_where_they_would_be_ignored() {
        for key in ["include-dirs", "private-include-dirs"] {
            let error = parse_with(&format!("[build]\n{key} = [\"extra\"]\n")).unwrap_err();
            assert!(error.to_string().starts_with(&format!("`{key}` under [build]")), "{error}");
        }
    }

    #[test]
    fn bin_and_test_tables_are_read_in_order() {
        let manifest = parse_with(
            "[[bin]]\nname = \"pe_pack\"\nsources = [\"tools/pack/**\"]\n\
             [[test]]\nname = \"long\"\nsources = [\"tests/long/**\"]\n\
             [[test]]\nname = \"io\"\nsources = [\"./tests/io.cpp\"]\n",
        )
        .unwrap();
        assert_eq!(manifest.programs.len(), 1);
        assert_eq!(manifest.programs[0].name.as_str(), "pe_pack");
        assert_eq!(manifest.programs[0].sources[0].as_str(), "tools/pack/**");
        let tests: Vec<&str> = manifest.test_programs.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(tests, ["long", "io"]);
        assert!(parse_with("").unwrap().programs.is_empty());
    }
}
