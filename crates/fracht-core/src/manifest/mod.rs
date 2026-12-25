//! The contents of `Fracht.toml`. A manifest in a project describes a native
//! package; one with a `[source]` table is a recipe for someone else's code.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::bundle::BundleTable;
use crate::c_std::CStd;
use crate::checksum::Sha256;
use crate::conan::ConanTable;
use crate::cxx_std::CxxStandard;
use crate::feature::{FeatureEntry, Features, listed};
use crate::generate::{BinRef, GenerateTable};
use crate::layout;
use crate::libraries::{LibrariesTable, LibraryKind};
use crate::name::PackageName;
use crate::pkg_config::{ModuleName, SystemDependency};
use crate::run_env::RunTable;
use crate::target::Cfg;
use crate::version::{Version, VersionReq};

mod check;
mod conditional;
mod dependency;
mod keyed;
mod patch;
mod profile;
mod tables;

pub use self::conditional::{
    ConditionalDependency, DependencyEntry, TargetBuild, TargetBuildTest, TargetBundle,
    TargetCMake, TargetDependencies, TargetExports, TargetRun, TargetTable, Targets,
};
pub use self::dependency::{Dependency, DependencyKind, DependencySource, GitReference};
pub use self::patch::{Override, Patch, PatchError, Replacements};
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
    /// Packages whose programs the `[[generate]]` steps run; never linked.
    #[serde(default)]
    pub build_dependencies: BTreeMap<PackageName, Dependency>,
    /// Libraries already on the machine, by pkg-config module.
    #[serde(default)]
    pub system_dependencies: BTreeMap<ModuleName, SystemDependency>,
    /// Where the root package's system dependencies come from, if Conan installs them.
    pub conan: Option<ConanTable>,
    /// Which packages the root package has built as shared libraries.
    pub libraries: Option<LibrariesTable>,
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
    /// Programs that write sources before the package is compiled, from `[[generate]]`.
    #[serde(default)]
    pub generate: Vec<GenerateTable>,
    #[serde(default)]
    pub target: Targets,
    #[serde(default)]
    pub features: Features,
    /// What the programs that fracht starts get, such as variables.
    #[serde(default)]
    pub run: RunTable,
    /// What `fracht bundle` copies and sets besides the programs and their libraries.
    #[serde(default)]
    pub bundle: BundleTable,
    /// Where packages of the graph come from instead, by name. Only the top
    /// manifest's counts; that of a dependency is ignored.
    #[serde(default)]
    pub patch: BTreeMap<PackageName, Patch>,
    /// Requirements that replace every requirement on a package in the
    /// graph. Only the top manifest's counts.
    #[serde(default, rename = "override")]
    pub overrides: BTreeMap<PackageName, Override>,
    /// The `[workspace]` of a top manifest that is also a package, read by
    /// [`crate::workspace::WorkspaceTable::parse`].
    #[serde(default, rename = "workspace")]
    pub workspace_table: Option<serde::de::IgnoredAny>,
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
    #[error(
        "`{name}` under [dev-dependencies] is optional, but only [dependencies] can be\n  \
         a dev-dependency is there for the tests alone; remove `optional = true`, \
         or move `{name}` to [dependencies]"
    )]
    OptionalDevDependency { name: PackageName },
    #[error(
        "`{name}` under [build-dependencies] is optional, but only [dependencies] can be\n  \
         a build-dependency is there for the [[generate]] steps, which run on every build; \
         remove `optional = true`"
    )]
    OptionalBuildDependency { name: PackageName },
    #[error(
        "`{name}` under [build-dependencies] is the package itself\n  \
         its steps run before it is compiled, so none of its programs can be a tool; \
         move the tool into a package of its own and name that package instead"
    )]
    BuildDependsOnItself { name: PackageName },
    #[error(
        "the feature `{feature}` under [features] lists `dep:{name}`, but `{name}` is not optional\n  \
         it is always on; add `optional = true` to it under [dependencies], or remove `dep:{name}`"
    )]
    RequiredDependencyEntry { feature: String, name: PackageName },
    #[error(
        "the feature `{feature}` under [features] lists `{entry}`, but `{name}` is not under \
         [dependencies]\n  {declared}"
    )]
    UnknownDependencyEntry { feature: String, entry: String, name: PackageName, declared: String },
    #[error(
        "`{name}` under [dependencies] is optional, but no feature switches it on\n  \
         list `dep:{name}` in a feature under [features], or remove `optional = true`"
    )]
    UnreachableOptional { name: PackageName },
    #[error("two [[generate]] tables are named `{name}`\n  every step needs a name of its own")]
    DuplicateGenerate { name: String },
    #[error(
        "[[generate]] `{name}` is declared under {first} and under {second}\n  \
         every step needs a name of its own across the package, also when the conditions \
         exclude each other; give one of them another name"
    )]
    DuplicateConditionalGenerate { name: String, first: String, second: String },
    #[error(
        "[target.'{cfg}'.conan] has no [conan] to change\n  \
         `conanfile` cannot be conditional: write [conan] with it, and put only `profile` \
         and `build-profile` under the condition"
    )]
    ConditionalConanWithoutConan { cfg: String },
    #[error(
        "[[generate]] `{name}` is in a package that CMake builds\n  \
         CMake's own build runs the generators of such a package; \
         have its CMakeLists.txt run the tool, or remove `system = \"cmake\"` to build the package with fracht"
    )]
    GenerateWithCMake { name: String },
    #[error(
        "`tool` of [[generate]] `{name}` reads pkg-config module `{module}`, which is not under [system-dependencies]\n  \
         add it there, such as {module} = \"*\" or with the versions that work, \
         so that fracht finds it and checks its version"
    )]
    GenerateModuleNotDeclared { name: String, module: String },
    #[error("{placeholder} in `{field}` of [[generate]] `{step}` names {found}\n  {advice}")]
    GenerateBinUnknown {
        step: String,
        field: &'static str,
        placeholder: String,
        found: String,
        advice: String,
    },
    #[error(
        "`{name}` under [{table}] is this package itself\n  \
         [{table}] is about the packages it depends on; remove the entry"
    )]
    ReplacesItself { table: &'static str, name: PackageName },
    #[error(
        "`{name}` is under {first} and under {second} with another {what}\n  \
         every entry of one dependency names the same source and version requirement and agrees \
         on `optional`; only `features` and `default-features` may differ, and where several \
         entries apply their features add up"
    )]
    DifferingEntries {
        name: PackageName,
        what: &'static str,
        first: String,
        second: String,
        /// The table of the second entry and its condition, for its place.
        kind: DependencyKind,
        condition: Option<String>,
    },
    #[error("{0}")]
    Workspace(String),
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, ManifestError> {
        let manifest: Self = toml::from_str(text)?;
        if manifest.workspace_table.is_some() {
            crate::workspace::WorkspaceTable::parse(text).map_err(|error| match error {
                crate::workspace::WorkspaceError::Syntax(error) => ManifestError::Syntax(error),
                other => ManifestError::Workspace(other.to_string()),
            })?;
        }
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
        manifest.check_same_names()?;
        manifest.check_optional()?;
        manifest.check_empty_entries()?;
        manifest.check_generate()?;
        manifest.check_replacements()?;
        Ok(manifest)
    }

    fn check_replacements(&self) -> Result<(), ManifestError> {
        let own = &self.package.name;
        for (table, named) in [
            ("patch", self.patch.contains_key(own)),
            ("override", self.overrides.contains_key(own)),
        ] {
            if named {
                return Err(ManifestError::ReplacesItself { table, name: own.clone() });
            }
        }
        Ok(())
    }

    fn check_generate(&self) -> Result<(), ManifestError> {
        if self.conan.is_none()
            && let Some(table) = self.target.iter().find(|table| !table.conan.is_empty())
        {
            return Err(ManifestError::ConditionalConanWithoutConan { cfg: table.cfg.to_string() });
        }
        let steps: Vec<_> = self.all_generate().collect();
        let place = |cfg: Option<&Cfg>| match cfg {
            Some(cfg) => format!("[[target.'{cfg}'.generate]]"),
            None => "[[generate]]".to_owned(),
        };
        for (at, (cfg, step)) in steps.iter().enumerate() {
            let name = step.name.to_string();
            if let Some((earlier, _)) =
                steps[..at].iter().find(|(_, other)| other.name == step.name)
            {
                return Err(match (earlier, cfg) {
                    (None, None) => ManifestError::DuplicateGenerate { name },
                    _ => ManifestError::DuplicateConditionalGenerate {
                        name,
                        first: place(*earlier),
                        second: place(*cfg),
                    },
                });
            }
            if self.build.system == BuildSystem::Cmake {
                return Err(ManifestError::GenerateWithCMake { name });
            }
            let declared = |module: &ModuleName| {
                self.system_dependencies.contains_key(module)
                    || self
                        .target
                        .iter()
                        .any(|table| table.system_dependencies.contains_key(module))
            };
            if let Some((module, _)) = step.tool.variables().find(|(module, _)| !declared(module)) {
                return Err(ManifestError::GenerateModuleNotDeclared {
                    name,
                    module: module.to_string(),
                });
            }
            for (field, bin) in step.bins() {
                self.check_bin(&name, field, bin)?;
            }
        }
        Ok(())
    }

    /// A `${bin:…}` must name a build-dependency of the package.
    fn check_bin(
        &self,
        step: &str,
        field: &'static str,
        bin: &BinRef,
    ) -> Result<(), ManifestError> {
        let name = &bin.package;
        let build_dependencies = self.dependency_names(DependencyKind::Build);
        if build_dependencies.contains(name) {
            return Ok(());
        }
        let own = &self.package.name;
        let in_table = |table: &str| {
            format!("`{name}`, which is under [{table}], not under [build-dependencies]")
        };
        let (found, advice) = if name == own {
            (
                "the package itself".to_owned(),
                "the steps run before the package is compiled, so none of its programs can be a tool; \
                 move the tool into a package of its own and add that under [build-dependencies]"
                    .to_owned(),
            )
        } else if let Some(kind) = [DependencyKind::Normal, DependencyKind::Dev]
            .into_iter()
            .find(|kind| self.dependency_named(*kind, name).is_some())
        {
            let table =
                if kind == DependencyKind::Normal { "dependencies" } else { "dev-dependencies" };
            (
                in_table(table),
                format!(
                    "a step runs the programs of build-dependencies only; \
                     add `{name}` under [build-dependencies] too, with the same entry"
                ),
            )
        } else if build_dependencies.is_empty() {
            (
                format!("`{name}`, but the package has no [build-dependencies]"),
                format!(
                    "add `{name}` under [build-dependencies], such as {name} = {{ path = \"../{name}\" }} \
                     or {name} = \"1\""
                ),
            )
        } else {
            let known = listed(build_dependencies.iter().map(|name| name.as_str()));
            (
                format!("`{name}`, which is not under [build-dependencies]"),
                format!(
                    "its build-dependencies are {known}; correct the name, \
                     or add `{name}` under [build-dependencies]"
                ),
            )
        };
        Err(ManifestError::GenerateBinUnknown {
            step: step.to_owned(),
            field,
            placeholder: format!("`{bin}`"),
            found,
            advice,
        })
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

    /// The entries of one name in the tables of one kind agree on where
    /// it comes from, which versions and whether it is optional.
    fn check_same_names(&self) -> Result<(), ManifestError> {
        for kind in DependencyKind::ALL {
            let entries: Vec<DependencyEntry<'_>> = self.dependency_entries(kind).collect();
            for (at, entry) in entries.iter().enumerate() {
                let Some(first) = entries[..at].iter().find(|first| first.name == entry.name)
                else {
                    continue;
                };
                let (one, other) = (&first.dependency.source, &entry.dependency.source);
                let what = if one != other {
                    if one.same_place(other) { "version requirement" } else { "source" }
                } else if first.dependency.optional != entry.dependency.optional {
                    "`optional`"
                } else {
                    continue;
                };
                return Err(ManifestError::DifferingEntries {
                    name: entry.name.clone(),
                    what,
                    first: first.table(kind),
                    second: entry.table(kind),
                    kind,
                    condition: entry.condition.map(ToString::to_string),
                });
            }
        }
        Ok(())
    }

    fn check_optional(&self) -> Result<(), ManifestError> {
        let optional = |kind| self.dependency_entries(kind).find(|entry| entry.dependency.optional);
        if let Some(entry) = optional(DependencyKind::Dev) {
            return Err(ManifestError::OptionalDevDependency { name: entry.name.clone() });
        }
        if let Some(entry) = optional(DependencyKind::Build) {
            return Err(ManifestError::OptionalBuildDependency { name: entry.name.clone() });
        }
        if self.dependency_names(DependencyKind::Build).contains(&self.package.name) {
            let name = self.package.name.clone();
            return Err(ManifestError::BuildDependsOnItself { name });
        }
        let dependencies = self.dependency_names(DependencyKind::Normal);
        for (feature, entry) in self.features.entries() {
            let Some(name) = entry.dependency() else { continue };
            match self.dependency_named(DependencyKind::Normal, name) {
                None => {
                    let declared = if self.dependency_named(DependencyKind::Dev, name).is_some() {
                        format!(
                            "a feature cannot switch on anything of a dev-dependency; \
                             move `{name}` to [dependencies], or remove `{entry}`"
                        )
                    } else if self.dependency_named(DependencyKind::Build, name).is_some() {
                        format!(
                            "a feature cannot switch on anything of a build-dependency; \
                             ask for its features under [build-dependencies], or remove `{entry}`"
                        )
                    } else if dependencies.is_empty() {
                        format!(
                            "this package has no dependencies; add `{name}` under [dependencies]"
                        )
                    } else {
                        let names = listed(dependencies.iter().map(|name| name.as_str()));
                        format!(
                            "its dependencies are {names}; correct the name or add the dependency"
                        )
                    };
                    return Err(ManifestError::UnknownDependencyEntry {
                        feature: feature.to_string(),
                        entry: entry.to_string(),
                        name: name.clone(),
                        declared,
                    });
                }
                Some(dependency) if !dependency.optional => {
                    if let FeatureEntry::Dependency(name) = entry {
                        return Err(ManifestError::RequiredDependencyEntry {
                            feature: feature.to_string(),
                            name: name.clone(),
                        });
                    }
                }
                Some(_) => {}
            }
        }
        let switched: Vec<&PackageName> =
            self.features.entries().filter_map(|(_, entry)| entry.dependency()).collect();
        let unreachable = self
            .dependency_entries(DependencyKind::Normal)
            .find(|entry| entry.dependency.optional && !switched.contains(&entry.name));
        if let Some(entry) = unreachable {
            return Err(ManifestError::UnreachableOptional { name: entry.name.clone() });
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
        [DependencyKind::Normal, DependencyKind::Dev].into_iter().any(|kind| {
            self.dependency_entries(kind).any(|entry| entry.name.as_str() == GOOGLETEST)
        })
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
    /// How the package is built when the root package does not say.
    pub library: Option<LibraryKind>,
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
    fn build_dependencies_are_read_and_a_step_runs_their_programs() {
        let manifest = parse_with(
            "[build-dependencies]\nschemac = { path = \"../schemac\" }\ngen = \"1.4\"\n\
             [[generate]]\nname = \"schema\"\ntool = \"${bin:schemac}\"\ninputs = [\"a.schema\"]\n\
             args = [\"--plugin=${bin:gen:gen-x}\", \"a.schema\"]\noutputs = [\"a.hpp\"]\n",
        )
        .unwrap();
        let names: Vec<&str> =
            manifest.build_dependencies.keys().map(PackageName::as_str).collect();
        assert_eq!(names, ["gen", "schemac"]);
        let bins: Vec<String> =
            manifest.generate[0].bins().map(|(field, bin)| format!("{field} {bin}")).collect();
        assert_eq!(bins, ["tool ${bin:schemac}", "args ${bin:gen:gen-x}"]);
    }

    #[test]
    fn a_build_dependency_is_neither_optional_nor_the_package_itself() {
        let error =
            parse_with("[build-dependencies]\ngen = { version = \"1\", optional = true }\n")
                .unwrap_err();
        assert!(matches!(error, ManifestError::OptionalBuildDependency { .. }), "{error}");
        let error = parse_with("[build-dependencies]\nhello = { path = \".\" }\n").unwrap_err();
        assert!(matches!(error, ManifestError::BuildDependsOnItself { .. }), "{error}");
        let error =
            parse_with("[features]\nfast = [\"gen/fast\"]\n[build-dependencies]\ngen = \"1\"\n")
                .unwrap_err();
        assert!(
            error.to_string().contains("ask for its features under [build-dependencies]"),
            "{error}"
        );
    }

    #[test]
    fn a_program_placeholder_names_a_build_dependency_of_the_package() {
        let step = |tool: &str| {
            format!(
                "[[generate]]\nname = \"s\"\ntool = \"{tool}\"\ninputs = [\"a\"]\noutputs = [\"a.h\"]\n"
            )
        };
        for (extra, expected) in [
            (
                step("${bin:hello}"),
                "`${bin:hello}` in `tool` of [[generate]] `s` names the package itself\n  the steps run before",
            ),
            (
                format!("[dependencies]\ngen = \"1\"\n{}", step("${bin:gen}")),
                "names `gen`, which is under [dependencies], not under [build-dependencies]\n  \
                 a step runs the programs of build-dependencies only",
            ),
            (
                step("${bin:gen}"),
                "names `gen`, but the package has no [build-dependencies]\n  add `gen` under [build-dependencies]",
            ),
            (
                format!("[build-dependencies]\nother = \"1\"\n{}", step("${bin:gen}")),
                "names `gen`, which is not under [build-dependencies]\n  its build-dependencies are `other`",
            ),
        ] {
            let error = parse_with(&extra).unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
        }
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
    fn optional_dependencies_are_switched_on_by_features_alone() {
        let manifest = parse_with(
            "[features]\ntls = [\"dep:ssl\", \"zip/fast\"]\n\
             [dependencies]\nssl = { version = \"3\", optional = true }\nzip = \"1\"\n",
        )
        .unwrap();
        assert!(manifest.dependencies.values().next().unwrap().optional);
        for (extra, expected) in [
            (
                "[dev-dependencies]\nmock = { version = \"1\", optional = true }\n",
                "`mock` under [dev-dependencies] is optional, but only [dependencies] can be",
            ),
            (
                "[features]\ntls = [\"dep:zip\"]\n[dependencies]\nzip = \"1\"\n",
                "lists `dep:zip`, but `zip` is not optional",
            ),
            (
                "[features]\ntls = [\"dep:ssl\"]\n[dependencies]\nzip = \"1\"\n",
                "lists `dep:ssl`, but `ssl` is not under [dependencies]\n  its dependencies are `zip`",
            ),
            ("[features]\ntls = [\"ssl/x\"]\n", "this package has no dependencies; add `ssl`"),
            (
                "[features]\ntls = [\"mock/x\"]\n[dev-dependencies]\nmock = \"1\"\n",
                "a feature cannot switch on anything of a dev-dependency",
            ),
            (
                "[dependencies]\nssl = { version = \"3\", optional = true }\n",
                "`ssl` under [dependencies] is optional, but no feature switches it on",
            ),
        ] {
            let error = parse_with(extra).unwrap_err().to_string();
            assert!(error.contains(expected), "{extra}: {error}");
        }
    }

    #[test]
    fn target_tables_hold_dependencies_of_every_kind_with_their_condition() {
        let manifest = parse_with(
            "[dependencies]\nfmt = \"10\"\n\
             [target.'cfg(os = \"linux\")'.dependencies]\nepoll = \"1\"\n\
             [target.'cfg(windows)'.dev-dependencies]\nwinmock = \"2\"\n\
             [target.'cfg(unix)'.build-dependencies]\nschemac = \"1\"\n",
        )
        .unwrap();
        let entries = |kind| -> Vec<String> {
            manifest
                .dependency_entries(kind)
                .map(|entry| format!("{} {}", entry.name, entry.table(kind)))
                .collect()
        };
        assert_eq!(
            entries(DependencyKind::Normal),
            ["fmt [dependencies]", "epoll [target.'cfg(os = \"linux\")'.dependencies]"]
        );
        assert_eq!(
            entries(DependencyKind::Dev),
            ["winmock [target.'cfg(windows)'.dev-dependencies]"]
        );
        assert_eq!(
            entries(DependencyKind::Build),
            ["schemac [target.'cfg(unix)'.build-dependencies]"]
        );
        let condition = |kind, name: &str| {
            let requirements = manifest.requirements(kind);
            let found = requirements.iter().find(|r| r.name.as_str() == name).unwrap();
            found.condition.as_ref().map(ToString::to_string)
        };
        assert_eq!(condition(DependencyKind::Normal, "fmt"), None);
        assert_eq!(
            condition(DependencyKind::Normal, "epoll").as_deref(),
            Some("cfg(os = \"linux\")")
        );
    }

    #[test]
    fn a_dependency_in_several_tables_names_one_source_and_requirement() {
        let manifest = parse_with(
            "[dependencies]\nssl = { version = \"3\", features = [\"a\"] }\n\
             [target.'cfg(unix)'.dependencies]\nssl = { version = \"3\", features = [\"b\"], default-features = false }\n\
             [target.'cfg(windows)'.dependencies]\nssl = \"3\"\n",
        )
        .unwrap();
        assert_eq!(manifest.dependency_entries(DependencyKind::Normal).count(), 3);
        for (extra, expected) in [
            (
                "[dependencies]\nssl = \"3\"\n[target.'cfg(unix)'.dependencies]\nssl = \"2\"\n",
                "`ssl` is under [dependencies] and under [target.'cfg(unix)'.dependencies] with \
                 another version requirement",
            ),
            (
                "[target.'cfg(unix)'.dependencies]\nssl = \"3\"\n\
                 [target.'cfg(windows)'.dependencies]\nssl = { version = \"3\", path = \"../ssl\" }\n",
                "`ssl` is under [target.'cfg(unix)'.dependencies] and under \
                 [target.'cfg(windows)'.dependencies] with another source",
            ),
            (
                "[features]\ntls = [\"dep:ssl\"]\n[dependencies]\nssl = { version = \"3\", optional = true }\n\
                 [target.'cfg(unix)'.dependencies]\nssl = \"3\"\n",
                "with another `optional`",
            ),
            (
                "[target.'cfg(feature = \"tls\")'.dependencies]\nssl = \"3\"\n",
                "names the feature `tls`, but a dependency cannot depend on a feature",
            ),
        ] {
            let error = parse_with(extra).unwrap_err().to_string();
            assert!(error.contains(expected), "{extra}: {error}");
        }
        let error = parse_with(
            "[dependencies]\nssl = \"3\"\n[target.'cfg(unix)'.dependencies]\nssl = \"2\"\n",
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("only `features` and `default-features` may differ"), "{error}");
    }

    #[test]
    fn a_dependency_only_target_tables_declare_is_conditional() {
        use crate::target::{CompilerKind, Platform, Target};
        let manifest = parse_with(
            "[dependencies]\nfmt = \"10\"\n\
             [target.'cfg(unix)'.dependencies]\nfmt = \"10\"\nepoll = \"1\"\n\
             [target.'cfg(windows)'.dependencies]\nepoll = \"1\"\nwinsock = \"1\"\n",
        )
        .unwrap();
        let linux = Platform {
            target: Target::from_triple("x86_64-pc-linux-gnu"),
            compiler: CompilerKind::Gcc,
        };
        let shown: Vec<String> = manifest
            .conditional_dependencies(DependencyKind::Normal, &linux)
            .iter()
            .map(|dependency| {
                let conditions: Vec<String> =
                    dependency.conditions.iter().map(ToString::to_string).collect();
                format!("{} {} {}", dependency.name, conditions.join(" or "), dependency.holds)
            })
            .collect();
        assert_eq!(shown, ["epoll cfg(unix) or cfg(windows) true", "winsock cfg(windows) false"]);
    }

    #[test]
    fn system_dependencies_take_a_requirement_or_a_table_with_alternatives() {
        let manifest = parse_with(
            "[system-dependencies]\nzlib = \">=1.2\"\nQt6Widgets = \"6\"\n\
             boost-filesystem = { version = \">=1.80\", pkg-config = [\"boost-filesystem\", \"boost_filesystem\"] }\n",
        )
        .unwrap();
        let keys: Vec<&str> = manifest.system_dependencies.keys().map(ModuleName::as_str).collect();
        assert_eq!(keys, ["Qt6Widgets", "boost-filesystem", "zlib"]);
        let boost = &manifest.system_dependencies["boost-filesystem"];
        assert_eq!(boost.version.to_string(), ">=1.80");
        let key: ModuleName = "boost-filesystem".parse().unwrap();
        let candidates: Vec<&str> =
            boost.candidates(&key).iter().map(|name| name.as_str()).collect();
        assert_eq!(candidates, ["boost-filesystem", "boost_filesystem"]);
        let zlib: ModuleName = "zlib".parse().unwrap();
        assert_eq!(manifest.system_dependencies["zlib"].candidates(&zlib), [&zlib]);
        for (extra, expected) in [
            ("[system-dependencies]\n\"zlib.pc\" = \"1\"\n", "so write `zlib`"),
            ("[system-dependencies]\nz = \"one\"\n", "unexpected character"),
            ("[system-dependencies]\nz = { pkg-config = [\"z\"] }\n", "missing field `version`"),
            (
                "[system-dependencies]\nz = { version = \"1\", pkg-config = [] }\n",
                "`pkg-config` lists no module",
            ),
            (
                "[system-dependencies]\nz = { version = \"1\", path = \"/x\" }\n",
                "unknown field `path`",
            ),
            (
                "[system-dependencies]\nz = { version = \"1\", pkg-config = [\"a b\"] }\n",
                "contains whitespace",
            ),
        ] {
            let error = parse_with(extra).unwrap_err().to_string();
            assert!(error.contains(expected), "{extra}: {error}");
            assert!(error.contains("line 6"), "{extra}: {error}");
        }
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
