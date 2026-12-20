//! The contents of `Fracht.toml`. A manifest in a project describes a native
//! package; one with a `[source]` table is a recipe for someone else's code.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::Deserialize;
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, Visitor};

use crate::checksum::Sha256;
use crate::cxx_std::CxxStd;
use crate::layout;
use crate::name::PackageName;
use crate::placeholder::Expandable;
use crate::target::{Cfg, CompilerKind, Os, Target};
use crate::version::{Version, VersionReq};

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
        manifest.check_empty_entries()?;
        Ok(manifest)
    }

    /// Defines, flags and link flags are passed one argument per entry, and
    /// an empty `-D` would swallow the argument after it.
    fn check_empty_entries(&self) -> Result<(), ManifestError> {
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
    fn check_effects(&self) -> Result<(), ManifestError> {
        const BY_CMAKE: &str = "CMake builds this package";
        const BY_FRACHT: &str = "fracht compiles this package itself, not CMake";
        const TO_OPTIONS: &str = "set it in the CMake project, or through `options` under \
                                  [build.cmake], such as CMAKE_CXX_FLAGS; what the users of \
                                  the package need belongs in [exports]";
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
        }
        let build = &self.build;
        let mut sections = vec![Section {
            cfg: None,
            lists: &build.lists,
            sources: build.sources.is_some(),
            options: !build.cmake.options.is_empty(),
            libs: !self.exports.libs.is_empty(),
        }];
        sections.extend(self.target.iter().map(|table| Section {
            cfg: Some(&table.cfg),
            lists: &table.build.lists,
            sources: !table.build.sources.is_empty(),
            options: !table.build.cmake.options.is_empty(),
            libs: !table.exports.libs.is_empty(),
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

    fn check_targets(&self) -> Result<(), ManifestError> {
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

    pub fn profile(&self, kind: ProfileKind) -> Profile {
        let (defaults, overrides) = match kind {
            ProfileKind::Dev => (Profile::DEV, &self.profile.dev),
            ProfileKind::Release => (Profile::RELEASE, &self.profile.release),
        };
        Profile {
            opt_level: overrides.opt_level.unwrap_or(defaults.opt_level),
            debug: overrides.debug.unwrap_or(defaults.debug),
            link: overrides.link.unwrap_or(defaults.link),
            lists: overrides.lists.clone(),
        }
    }

    /// Every `exclude` list, the unconditional one first, each with its table.
    pub fn excludes(&self) -> Vec<(Table, &[RelativePath])> {
        let conditional = self
            .target
            .iter()
            .map(|table| (Table::Build(Some(table.cfg.clone())), &table.build.exclude[..]));
        std::iter::once((Table::Build(None), &self.build.exclude[..])).chain(conditional).collect()
    }

    /// The manifest as it reads on `target` with a compiler of the kind
    /// `compiler`: the lists of the target tables that apply are appended to
    /// the unconditional ones, in file order, and no target table is left.
    pub fn for_target(&self, target: &Target, compiler: CompilerKind) -> Self {
        let mut manifest = self.clone();
        manifest.target = Targets::default();
        let (build, exports) = (&mut manifest.build, &mut manifest.exports);
        for table in self.target.iter().filter(|table| table.cfg.matches(target, compiler)) {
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
        }
        manifest
    }

    /// A native package follows the fixed `include/`, `src/`, `tests/` layout.
    /// Recipes name their sources because upstream projects are laid out freely.
    pub fn uses_fixed_layout(&self) -> bool {
        self.source.is_none()
            && self.build.system == BuildSystem::Native
            && self.build.sources.is_none()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Package {
    pub name: PackageName,
    pub version: Version,
    /// The oldest C++ standard the package compiles with.
    pub cxx_std: CxxStd,
    pub description: Option<String>,
    pub license: Option<String>,
    /// The upstream version when it is not valid SemVer, e.g. `1.1.1w`.
    pub upstream_version: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "RawDependency")]
pub enum Dependency {
    Registry { req: VersionReq, registry: Option<String> },
    Path { path: String, req: Option<VersionReq> },
    Git { url: String, reference: GitReference, req: Option<VersionReq> },
    Url { url: String, sha256: Sha256 },
}

impl Dependency {
    /// The versions the dependent accepts. A dependency pinned to a place
    /// without naming versions accepts whatever is there.
    pub fn requirement(&self) -> VersionReq {
        match self {
            Self::Registry { req, .. } => req.clone(),
            Self::Path { req, .. } | Self::Git { req, .. } => {
                req.clone().unwrap_or(VersionReq::STAR)
            }
            Self::Url { .. } => VersionReq::STAR,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitReference {
    Tag(String),
    Rev(String),
    Branch(String),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawDependency {
    Requirement(VersionReq),
    Table(DependencyTable),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DependencyTable {
    version: Option<VersionReq>,
    registry: Option<String>,
    path: Option<String>,
    git: Option<String>,
    tag: Option<String>,
    rev: Option<String>,
    branch: Option<String>,
    url: Option<String>,
    sha256: Option<Sha256>,
}

impl TryFrom<RawDependency> for Dependency {
    type Error = String;

    fn try_from(raw: RawDependency) -> Result<Self, Self::Error> {
        let table = match raw {
            RawDependency::Requirement(req) => {
                return Ok(Self::Registry { req, registry: None });
            }
            RawDependency::Table(table) => table,
        };
        let DependencyTable { version, registry, path, git, tag, rev, branch, url, sha256 } = table;
        let has_reference = tag.is_some() || rev.is_some() || branch.is_some();

        match (path, git, url) {
            (None, None, None) => {
                let req = version.ok_or("a dependency needs `version`, `path`, `git` or `url`")?;
                reject(has_reference, "`tag`, `rev` and `branch` need `git`")?;
                reject(sha256.is_some(), "`sha256` needs `url`")?;
                Ok(Self::Registry { req, registry })
            }
            (Some(path), None, None) => {
                reject(
                    has_reference || sha256.is_some() || registry.is_some(),
                    "`path` only combines with `version`",
                )?;
                Ok(Self::Path { path, req: version })
            }
            (None, Some(url), None) => {
                reject(
                    sha256.is_some() || registry.is_some(),
                    "`git` only combines with `version` and a reference",
                )?;
                let reference = match (tag, rev, branch) {
                    (Some(tag), None, None) => GitReference::Tag(tag),
                    (None, Some(rev), None) => GitReference::Rev(rev),
                    (None, None, Some(branch)) => GitReference::Branch(branch),
                    _ => {
                        return Err(
                            "a git dependency needs exactly one of `tag`, `rev` or `branch`"
                                .to_owned(),
                        );
                    }
                };
                Ok(Self::Git { url, reference, req: version })
            }
            (None, None, Some(url)) => {
                reject(
                    has_reference || version.is_some() || registry.is_some(),
                    "`url` only combines with `sha256`",
                )?;
                let sha256 = sha256.ok_or("a `url` dependency needs `sha256`")?;
                Ok(Self::Url { url, sha256 })
            }
            _ => Err("`path`, `git` and `url` exclude each other".to_owned()),
        }
    }
}

fn reject(condition: bool, message: &str) -> Result<(), String> {
    if condition { Err(message.to_owned()) } else { Ok(()) }
}

/// A table of the manifest that error messages name. A table that can be
/// conditional has the condition of its `[target.'cfg(…)']` table, if any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Table {
    Build(Option<Cfg>),
    BuildTest(Option<Cfg>),
    BuildCMake(Option<Cfg>),
    Exports(Option<Cfg>),
    Profile(ProfileKind),
}

impl fmt::Display for Table {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (cfg, name) = match self {
            Self::Build(cfg) => (cfg, "build"),
            Self::BuildTest(cfg) => (cfg, "build.test"),
            Self::BuildCMake(cfg) => (cfg, "build.cmake"),
            Self::Exports(cfg) => (cfg, "exports"),
            Self::Profile(kind) => return write!(f, "[profile.{}]", kind.dir_name()),
        };
        match cfg {
            Some(cfg) => write!(f, "[target.'{cfg}'.{name}]"),
            None => write!(f, "[{name}]"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BuildSystem {
    #[default]
    Native,
    Cmake,
}

/// Defines, flags and link flags: the lists that become command-line
/// arguments, one per entry. `[build.test]` has no link flags.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lists<T> {
    pub defines: Vec<T>,
    pub flags: Vec<T>,
    pub link_flags: Vec<T>,
}

impl<T> Default for Lists<T> {
    fn default() -> Self {
        Self::new()
    }
}

const DEFINES: &str = "defines";
const FLAGS: &str = "flags";
const LINK_FLAGS: &str = "link-flags";

impl<T> Lists<T> {
    pub const fn new() -> Self {
        Self { defines: Vec::new(), flags: Vec::new(), link_flags: Vec::new() }
    }

    /// Every list with its key.
    pub fn named(&self) -> [(&'static str, &[T]); 3] {
        let [defines, flags] = self.for_compiling();
        [defines, flags, (LINK_FLAGS, &self.link_flags)]
    }

    /// The lists that go to the compiler, with their keys.
    pub fn for_compiling(&self) -> [(&'static str, &[T]); 2] {
        [(DEFINES, &self.defines), (FLAGS, &self.flags)]
    }

    pub fn is_empty(&self) -> bool {
        self.named().iter().all(|(_, list)| list.is_empty())
    }

    pub fn map<U>(&self, mut entry: impl FnMut(&T) -> U) -> Lists<U> {
        let mut each = |list: &[T]| list.iter().map(&mut entry).collect();
        Lists {
            defines: each(&self.defines),
            flags: each(&self.flags),
            link_flags: each(&self.link_flags),
        }
    }
}

impl<T: Clone> Lists<T> {
    /// Appends `more` list by list.
    pub fn extend(&mut self, more: &Self) {
        self.defines.extend_from_slice(&more.defines);
        self.flags.extend_from_slice(&more.flags);
        self.link_flags.extend_from_slice(&more.link_flags);
    }
}

/// How the package itself is compiled.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Build {
    pub system: BuildSystem,
    /// Source files relative to the package root. Recipes only.
    pub sources: Option<Vec<String>>,
    /// Patterns of sources not to compile, relative to where `sources` are.
    pub exclude: Vec<RelativePath>,
    /// Public include directories. Recipes only; native packages use `include`.
    pub include_dirs: Option<Vec<String>>,
    pub private_include_dirs: Vec<String>,
    pub lists: Lists<Expandable>,
    pub cmake: CMake,
    pub test: BuildTest,
}

/// Settings for compiling the package's own test sources only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuildTest {
    pub lists: Lists<Expandable>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct CMake {
    pub options: BTreeMap<String, String>,
    pub minimum: Option<String>,
    /// The directory with the top-level `CMakeLists.txt`, if not the root.
    pub source_dir: Option<RelativePath>,
}

impl CMake {
    pub fn source_dir(&self) -> &str {
        self.source_dir.as_ref().map_or(".", RelativePath::as_str)
    }
}

/// A program or test program named in `[[bin]]` or `[[test]]`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgramTable {
    pub name: PackageName,
    /// Paths and patterns relative to the package root.
    pub sources: Vec<RelativePath>,
}

/// A path or pattern inside the package, with `/` separators.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct RelativePath(String);

impl RelativePath {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for RelativePath {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for RelativePath {
    type Error = String;

    fn try_from(path: String) -> Result<Self, Self::Error> {
        if path.is_empty() {
            return Err("an empty path names nothing; write `.` for the package root".to_owned());
        }
        if path.starts_with('/') || path.contains('\\') {
            return Err(format!(
                "`{path}` is not a relative path with `/` separators; \
                 write it relative to the package root, such as `build/cmake`"
            ));
        }
        if path.split('/').any(|part| part == "..") {
            return Err(format!("`{path}` leaves the package through `..`"));
        }
        Ok(Self(path))
    }
}

/// What packages depending on this one get, beyond its headers and library.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Exports {
    pub lists: Lists<Expandable>,
    pub system_libs: Vec<SystemLib>,
    /// Names of the libraries a CMake build installs, in link order.
    pub libs: Vec<String>,
    /// Include directories below a CMake build's install prefix.
    pub include_dirs: Option<Vec<String>>,
}

/// A library that is linked as `-l<name>`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct SystemLib(String);

impl SystemLib {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for SystemLib {
    type Error = String;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        let problem = if name.is_empty() {
            "is empty"
        } else if name.chars().any(char::is_whitespace) {
            "contains whitespace"
        } else if name.starts_with('-') {
            "starts with `-`"
        } else if name.contains(['/', '\\']) {
            "contains a path separator"
        } else {
            return Ok(Self(name));
        };
        let instead = match name.strip_prefix("-l").map(|lib| Self::try_from(lib.to_owned())) {
            Some(Ok(lib)) => format!("write {:?} for -l{}", lib.0, lib.0),
            _ => "put other linker arguments into `exports.link-flags`, one argument per entry, \
                  such as link-flags = [\"-framework\", \"Cocoa\"]"
                .to_owned(),
        };
        Err(format!(
            "the entry {name:?} of `exports.system-libs` {problem}; \
             it takes library names such as \"m\", which become -l<name>\n  {instead}"
        ))
    }
}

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
}

/// The keys of `[build]` that can be conditional; all of them add to it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TargetBuild {
    pub lists: Lists<Expandable>,
    pub exclude: Vec<RelativePath>,
    pub sources: Vec<String>,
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
    pub options: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TargetExports {
    pub lists: Lists<Expandable>,
    pub system_libs: Vec<SystemLib>,
    pub libs: Vec<String>,
}

#[derive(Default)]
struct TargetSettings {
    build: TargetBuild,
    exports: TargetExports,
}

/// What a table says to a key it does not have.
#[derive(Clone, Copy)]
enum Unknown {
    /// What serde says for a struct.
    Field,
    /// A table below `[target.'cfg(…)']`, named by what follows that,
    /// and the keys its unconditional table has.
    Conditional { table: &'static str, unconditional: &'static [&'static str] },
}

/// A key of a table. Anything not in `allowed` is refused at the key's line.
#[derive(Clone, Copy)]
struct Key {
    allowed: &'static [&'static str],
    unknown: Unknown,
}

impl<'de> DeserializeSeed<'de> for Key {
    type Value = &'static str;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        let key = String::deserialize(deserializer)?;
        if let Some(allowed) = self.allowed.iter().find(|allowed| **allowed == key) {
            return Ok(allowed);
        }
        let Unknown::Conditional { table, unconditional } = self.unknown else {
            return Err(de::Error::unknown_field(&key, self.allowed));
        };
        let table = format!("[target.'cfg(…)'{table}]");
        let keys: Vec<String> = self.allowed.iter().map(|key| format!("`{key}`")).collect();
        let keys = match keys.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
            _ => keys.concat(),
        };
        let mut message = if unconditional.contains(&key.as_str()) {
            format!("`{key}` cannot be made conditional; {table} takes {keys}")
        } else {
            format!("unknown key `{key}` under {table}; it takes {keys}")
        };
        if key.ends_with("dependencies") {
            message.push_str(&format!(
                "\n  dependencies are the same on every system; declare them under [{key}]"
            ));
        }
        Err(de::Error::custom(message))
    }
}

/// Deserializes a table key by key, so that the lists of a [`Lists`] can be
/// keys of the table itself: `#[serde(flatten)]` would lose the line of an
/// error in them, and refuses no unknown key. Every key is optional.
macro_rules! keyed_table {
    (
        $type:ty, $expecting:expr, $unknown:expr,
        { $($key:expr => $($field:ident).+),* $(,)? }
    ) => {
        impl<'de> Deserialize<'de> for $type {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                const KEYS: &[&str] = &[$($key),*];
                struct Fields;
                impl<'de> Visitor<'de> for Fields {
                    type Value = $type;

                    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                        f.write_str($expecting)
                    }

                    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<$type, A::Error> {
                        let mut table = <$type>::default();
                        let seed = Key { allowed: KEYS, unknown: $unknown };
                        while let Some(key) = map.next_key_seed(seed)? {
                            $(if key == $key {
                                table.$($field).+ = map.next_value()?;
                                continue;
                            })*
                            map.next_value::<IgnoredAny>()?;
                        }
                        Ok(table)
                    }
                }
                deserializer.deserialize_map(Fields)
            }
        }
    };
}

/// Deserializes a table below `[target.'cfg(…)']`. `$table` is its name after that.
macro_rules! conditional_table {
    (
        $type:ty, $table:literal,
        unconditional: [$($unconditional:literal),*],
        { $($key:expr => $($field:ident).+),* $(,)? }
    ) => {
        keyed_table!(
            $type,
            concat!("the table [target.'cfg(…)'", $table, "]"),
            Unknown::Conditional { table: $table, unconditional: &[$($unconditional),*] },
            { $($key => $($field).+),* }
        );
    };
}

keyed_table!(
    Build, "struct Build", Unknown::Field,
    {
        "system" => system,
        "sources" => sources,
        "exclude" => exclude,
        "include-dirs" => include_dirs,
        "private-include-dirs" => private_include_dirs,
        DEFINES => lists.defines,
        FLAGS => lists.flags,
        LINK_FLAGS => lists.link_flags,
        "cmake" => cmake,
        "test" => test,
    }
);
keyed_table!(
    BuildTest, "struct BuildTest", Unknown::Field,
    { DEFINES => lists.defines, FLAGS => lists.flags }
);
keyed_table!(
    Exports, "struct Exports", Unknown::Field,
    {
        DEFINES => lists.defines,
        "system-libs" => system_libs,
        FLAGS => lists.flags,
        LINK_FLAGS => lists.link_flags,
        "libs" => libs,
        "include-dirs" => include_dirs,
    }
);
keyed_table!(
    ProfileOverrides, "struct ProfileOverrides", Unknown::Field,
    {
        "opt-level" => opt_level,
        "debug" => debug,
        "link" => link,
        DEFINES => lists.defines,
        FLAGS => lists.flags,
        LINK_FLAGS => lists.link_flags,
    }
);

conditional_table!(
    TargetSettings, "",
    unconditional: [
        "package", "dependencies", "dev-dependencies", "profile", "tools", "source", "target"
    ],
    { "build" => build, "exports" => exports }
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
                    let TargetSettings { build, exports } = map.next_value()?;
                    tables.push(TargetTable { cfg, build, exports });
                }
                Ok(Targets(tables))
            }
        }
        deserializer.deserialize_map(Tables)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Source {
    pub url: String,
    pub sha256: Sha256,
    /// Leading directory inside the archive to drop, e.g. `fmt-10.2.1`.
    pub strip_prefix: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileKind {
    Dev,
    Release,
}

impl ProfileKind {
    pub const fn dir_name(self) -> &'static str {
        match self {
            Self::Dev => "dev",
            Self::Release => "release",
        }
    }
}

/// The settings of one profile. They come from the root package and apply
/// to every package of the build, so all of them are part of what names the
/// build directory of a dependency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub opt_level: OptLevel,
    pub debug: bool,
    pub link: LinkMode,
    /// Taken as written: profiles have no placeholders.
    pub lists: Lists<String>,
}

impl Profile {
    const DEV: Self =
        Self { opt_level: OptLevel::O0, debug: true, link: LinkMode::Dynamic, lists: Lists::new() };
    const RELEASE: Self = Self {
        opt_level: OptLevel::O2,
        debug: false,
        link: LinkMode::Dynamic,
        lists: Lists::new(),
    };
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profiles {
    dev: ProfileOverrides,
    release: ProfileOverrides,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ProfileOverrides {
    opt_level: Option<OptLevel>,
    debug: Option<bool>,
    link: Option<LinkMode>,
    lists: Lists<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "toml::Value")]
pub enum OptLevel {
    O0,
    O1,
    O2,
    O3,
    Size,
}

impl TryFrom<toml::Value> for OptLevel {
    type Error = &'static str;

    fn try_from(value: toml::Value) -> Result<Self, Self::Error> {
        match (value.as_integer(), value.as_str()) {
            (Some(0), _) => Ok(Self::O0),
            (Some(1), _) => Ok(Self::O1),
            (Some(2), _) => Ok(Self::O2),
            (Some(3), _) => Ok(Self::O3),
            (_, Some("s")) => Ok(Self::Size),
            _ => Err("opt-level must be 0, 1, 2, 3 or \"s\""),
        }
    }
}

/// Why the settings of a profile cannot be used for a target.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProfileError {
    #[error(
        "`link = \"static-runtime\"` under [profile.{}] is for GNU toolchains, \
         but this build is for macOS\n  \
         macOS has no static C++ runtime to link; remove the setting, \
         or build with it on Linux",
        kind.dir_name()
    )]
    StaticRuntimeOnMacos { kind: ProfileKind },
}

impl Profile {
    /// Refuses settings of the profile, which is the profile `kind`, that
    /// cannot be used for `target`.
    pub fn check_target(&self, target: &Target, kind: ProfileKind) -> Result<(), ProfileError> {
        if self.link == LinkMode::StaticRuntime && target.os == Some(Os::Macos) {
            return Err(ProfileError::StaticRuntimeOnMacos { kind });
        }
        Ok(())
    }
}

/// How much of the C and C++ runtime is linked into executables.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LinkMode {
    Dynamic,
    /// The C++ runtime is static; libc stays dynamic. For glibc systems.
    StaticRuntime,
    /// Fully static. Reliable only with musl.
    Static,
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = "[package]\nname = \"hello\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n";

    fn parse_with(extra: &str) -> Result<Manifest, ManifestError> {
        Manifest::parse(&format!("{MINIMAL}{extra}"))
    }

    fn dependency(spec: &str) -> Result<Dependency, ManifestError> {
        let manifest = parse_with(&format!("[dependencies]\ndep = {spec}\n"))?;
        Ok(manifest.dependencies.into_values().next().unwrap())
    }

    #[test]
    fn minimal_manifest_is_a_native_package_with_default_profiles() {
        let manifest = parse_with("").unwrap();
        assert_eq!(manifest.package.name.as_str(), "hello");
        assert_eq!(manifest.package.cxx_std, CxxStd::Cxx17);
        assert!(manifest.uses_fixed_layout());
        assert_eq!(manifest.profile(ProfileKind::Dev).opt_level, OptLevel::O0);
        assert!(!manifest.profile(ProfileKind::Release).debug);
    }

    #[test]
    fn profile_settings_override_defaults_one_by_one() {
        let manifest =
            parse_with("[profile.release]\nlink = \"static\"\nopt-level = \"s\"\n").unwrap();
        let release = manifest.profile(ProfileKind::Release);
        assert_eq!(
            (release.link, release.opt_level, release.debug),
            (LinkMode::Static, OptLevel::Size, false)
        );
    }

    #[test]
    fn static_runtime_is_refused_for_macos_only() {
        let manifest = parse_with("[profile.release]\nlink = \"static-runtime\"\n").unwrap();
        let release = manifest.profile(ProfileKind::Release);
        let macos = Target::from_triple("arm64-apple-darwin25.1.0");
        let problem = release.check_target(&macos, ProfileKind::Release).unwrap_err().to_string();
        assert!(problem.starts_with("`link = \"static-runtime\"` under [profile.release]"));
        let linux = Target::from_triple("x86_64-pc-linux-gnu");
        assert_eq!(release.check_target(&linux, ProfileKind::Release), Ok(()));
        let dev = manifest.profile(ProfileKind::Dev);
        assert_eq!(dev.check_target(&macos, ProfileKind::Dev), Ok(()));
    }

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
    fn lists_are_named_by_their_keys_and_extended_list_by_list() {
        let mut lists = Lists { defines: vec!["A"], flags: vec![], link_flags: vec!["-s"] };
        assert_eq!(
            lists.named(),
            [("defines", &["A"][..]), ("flags", &[]), ("link-flags", &["-s"])]
        );
        assert_eq!(lists.for_compiling().map(|(key, _)| key), ["defines", "flags"]);
        lists.extend(&Lists { defines: vec!["B"], flags: vec!["-f"], link_flags: vec![] });
        assert_eq!(
            lists,
            Lists { defines: vec!["A", "B"], flags: vec!["-f"], link_flags: vec!["-s"] }
        );
        assert!(!lists.is_empty() && Lists::<&str>::new().is_empty());
    }

    #[test]
    fn tables_are_named_as_they_are_written() {
        let unix: Cfg = "cfg(unix)".parse().unwrap();
        assert_eq!(Table::Build(None).to_string(), "[build]");
        assert_eq!(Table::BuildCMake(None).to_string(), "[build.cmake]");
        assert_eq!(
            Table::BuildTest(Some(unix.clone())).to_string(),
            "[target.'cfg(unix)'.build.test]"
        );
        assert_eq!(Table::Exports(Some(unix)).to_string(), "[target.'cfg(unix)'.exports]");
        assert_eq!(Table::Profile(ProfileKind::Release).to_string(), "[profile.release]");
    }

    #[test]
    fn dependency_forms() {
        let registry = dependency("\"10.2\"").unwrap();
        assert!(matches!(registry, Dependency::Registry { registry: None, .. }));
        let named = dependency("{ version = \">=1.12, <2\", registry = \"company\" }").unwrap();
        assert!(matches!(named, Dependency::Registry { registry: Some(_), .. }));
        assert!(matches!(dependency("{ path = \"../dep\" }").unwrap(), Dependency::Path { .. }));
        let git = dependency("{ git = \"https://example.com/dep.git\", tag = \"v1\" }").unwrap();
        assert!(matches!(git, Dependency::Git { reference: GitReference::Tag(_), .. }));
        let digest = "ab".repeat(32);
        let url = dependency(&format!(
            "{{ url = \"https://example.com/d.tar.gz\", sha256 = \"{digest}\" }}"
        ));
        assert!(matches!(url.unwrap(), Dependency::Url { .. }));
    }

    #[test]
    fn contradictory_dependency_is_rejected_with_a_reason() {
        let error =
            dependency("{ git = \"https://example.com/dep.git\" }").unwrap_err().to_string();
        assert!(error.contains("exactly one of `tag`, `rev` or `branch`"), "{error}");
        let error = dependency("{ path = \"x\", url = \"y\" }").unwrap_err().to_string();
        assert!(error.contains("exclude each other"), "{error}");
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
    fn paths_outside_the_package_are_refused() {
        for (path, reason) in [
            ("", "an empty path names nothing"),
            ("/opt/zstd", "`/opt/zstd` is not a relative path"),
            ("build\\\\cmake", "is not a relative path with `/` separators"),
            ("../zstd", "`../zstd` leaves the package through `..`"),
            ("build/../../x", "leaves the package"),
        ] {
            let source_dir =
                format!("[build]\nsystem = \"cmake\"\n[build.cmake]\nsource-dir = \"{path}\"\n");
            let exclude = format!("[build]\nexclude = [\"{path}\"]\n");
            for extra in [source_dir, exclude] {
                let error = parse_with(&extra).unwrap_err().to_string();
                assert!(error.contains(reason) && error.contains("line "), "{error}");
            }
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
    fn exports_take_flags_and_link_flags_verbatim_and_in_order() {
        let manifest = parse_with(
            "[exports]\nflags = [\"-ffp-contract=off\", \"-include\", \"cfg.h\"]\n\
             link-flags = [\"-framework\", \"Cocoa\", \"-framework\", \"Cocoa\"]\n\
             system-libs = [\"dl\", \"m\", \"stdc++fs\", \"pthread\"]\n",
        )
        .unwrap();
        let exports = manifest.exports;
        assert_eq!(exports.lists.flags, ["-ffp-contract=off", "-include", "cfg.h"]);
        assert_eq!(exports.lists.link_flags, ["-framework", "Cocoa", "-framework", "Cocoa"]);
        let libs: Vec<&str> = exports.system_libs.iter().map(SystemLib::as_str).collect();
        assert_eq!(libs, ["dl", "m", "stdc++fs", "pthread"]);
        assert!(parse_with("").unwrap().exports.lists.link_flags.is_empty());
    }

    #[test]
    fn system_lib_that_is_not_a_library_name_points_to_link_flags() {
        for (entry, problem) in [
            ("framework Cocoa", "contains whitespace"),
            ("", "is empty"),
            ("-pthread", "starts with `-`"),
            ("/usr/lib/libz.a", "contains a path separator"),
            ("a\\b", "contains a path separator"),
        ] {
            let toml = format!("[exports]\nsystem-libs = [\"m\", {entry:?}]\n");
            let error = parse_with(&toml).unwrap_err().to_string();
            let expected = format!("the entry {entry:?} of `exports.system-libs` {problem}");
            assert!(error.contains(&expected), "{error}");
            assert!(error.contains("line 6"), "{error}");
            assert!(error.contains("`exports.link-flags`"), "{error}");
        }
        let error = parse_with("[exports]\nsystem-libs = [\"-lz\"]\n").unwrap_err().to_string();
        assert!(error.contains("write \"z\" for -lz"), "{error}");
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

    const LINUX_GCC: (&str, CompilerKind) = ("x86_64-pc-linux-gnu", CompilerKind::Gcc);
    const MAC_CLANG: (&str, CompilerKind) = ("arm64-apple-darwin25.1.0", CompilerKind::Clang);
    const MINGW_GCC: (&str, CompilerKind) = ("x86_64-w64-mingw32", CompilerKind::Gcc);

    fn on(manifest: &Manifest, (triple, compiler): (&str, CompilerKind)) -> Manifest {
        manifest.for_target(&Target::from_triple(triple), compiler)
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
                "`dependencies` cannot be made conditional; [target.'cfg(…)'] takes `build` and `exports`\n  \
                 dependencies are the same on every system; declare them under [dependencies]",
            ),
            ("[target.'cfg(unix)'.dev-dependencies]\n", 5, "declare them under [dev-dependencies]"),
            (
                "[target.'cfg(unix)'.profile.release]\nopt-level = 3\n",
                5,
                "`profile` cannot be made conditional; [target.'cfg(…)'] takes `build` and `exports`",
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
                 `defines`, `flags`, `link-flags`, `system-libs` and `libs`",
            ),
            (
                "[target.'cfg(unix)'.build]\ndefine = [\"X\"]\n",
                6,
                "unknown key `define` under [target.'cfg(…)'.build]; it takes `defines`",
            ),
            (
                "[target.'cfg(unix)'.export]\n",
                5,
                "unknown key `export` under [target.'cfg(…)']; it takes `build` and `exports`",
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
    fn placeholders_are_checked_in_every_list_that_takes_them_when_the_manifest_is_read() {
        let manifest = parse_with(
            "[build]\ndefines = [\"V=\\\"${version}\\\"\"]\nlink-flags = [\"-L${package-dir}/lib\"]\n\
             [exports]\nflags = [\"-include\", \"${package-dir}/cfg.h\"]\n",
        )
        .unwrap();
        assert_eq!(manifest.build.lists.defines, ["V=\"${version}\""]);
        for (table, key) in [
            ("[build]", "defines"),
            ("[build]", "flags"),
            ("[build]", "link-flags"),
            ("[build.test]", "defines"),
            ("[build.test]", "flags"),
            ("[exports]", "defines"),
            ("[exports]", "flags"),
            ("[exports]", "link-flags"),
            ("[target.'cfg(windows)'.build]", "flags"),
            ("[target.'cfg(windows)'.build.test]", "defines"),
            ("[target.'cfg(windows)'.exports]", "link-flags"),
        ] {
            let error = parse_with(&format!("{table}\n{key} = [\"ok\", \"${{nmae}}\"]\n"))
                .unwrap_err()
                .to_string();
            assert!(error.contains("line 6"), "{table} {key}: {error}");
            assert!(
                error.contains(
                    "unknown placeholder `${nmae}` in \"${nmae}\"; the placeholders are \
                     `${name}`, `${version}` and `${package-dir}`"
                ),
                "{table} {key}: {error}"
            );
        }
        let error = parse_with("[exports]\ndefines = [\"V=${version\"]\n").unwrap_err();
        assert!(error.to_string().contains("`${` without a closing `}`"), "{error}");
        let error = parse_with("[profile.dev]\nflags = [\"-x\"]\nsanitize = true\n").unwrap_err();
        assert!(error.to_string().contains("unknown field `sanitize`"), "{error}");
    }

    #[test]
    fn profiles_take_defines_flags_and_link_flags_as_written() {
        let manifest = parse_with(
            "[profile.dev]\ndefines = [\"_GLIBCXX_ASSERTIONS\"]\n\
             flags = [\"-fsanitize=address\", \"${name}\"]\nlink-flags = [\"-fsanitize=address\"]\n",
        )
        .unwrap();
        let dev = manifest.profile(ProfileKind::Dev);
        assert_eq!(dev.lists.defines, ["_GLIBCXX_ASSERTIONS"]);
        assert_eq!(
            dev.lists.flags,
            ["-fsanitize=address", "${name}"],
            "no placeholders in profiles"
        );
        assert_eq!(dev.lists.link_flags, ["-fsanitize=address"]);
        assert_eq!((dev.opt_level, dev.debug), (OptLevel::O0, true));
        let release = manifest.profile(ProfileKind::Release);
        assert!(release.lists.defines.is_empty() && release.lists.flags.is_empty());
        assert!(release.lists.link_flags.is_empty());
    }

    #[test]
    fn target_tables_survive_a_package_without_them_unchanged() {
        let manifest = parse_with("[build]\ndefines = [\"A\"]\n").unwrap();
        assert_eq!(on(&manifest, LINUX_GCC), manifest);
    }
}
