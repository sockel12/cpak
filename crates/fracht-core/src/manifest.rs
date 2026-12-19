//! The contents of `Fracht.toml`. A manifest in a project describes a native
//! package; one with a `[source]` table is a recipe for someone else's code.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::checksum::Sha256;
use crate::cxx_std::CxxStd;
use crate::layout;
use crate::name::PackageName;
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
    #[serde(default)]
    pub tools: BTreeMap<String, VersionReq>,
    /// Programs besides `src/main.cpp` and `src/bin/`, from `[[bin]]`.
    #[serde(default, rename = "bin")]
    pub programs: Vec<Target>,
    /// Test programs besides the default one, from `[[test]]`.
    #[serde(default, rename = "test")]
    pub test_programs: Vec<Target>,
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
        "{table} needs the fixed layout, but this package {reason}\n  \
         programs and test programs are built only for a package in include/, src/ and tests/"
    )]
    TargetWithoutFixedLayout { table: &'static str, reason: &'static str },
    #[error(
        "{table} `{name}` has no `sources`\n  name its files, such as sources = [\"{example}\"]"
    )]
    TargetWithoutSources { table: &'static str, name: String, example: &'static str },
    #[error("two {table} tables are named `{name}`\n  every program needs a name of its own")]
    DuplicateTarget { table: &'static str, name: String },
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
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, ManifestError> {
        let manifest: Self = toml::from_str(text)?;
        let build = &manifest.build;
        if build.system == BuildSystem::Cmake && !build.exclude.is_empty() {
            return Err(ManifestError::ExcludeWithCMake);
        }
        if build.system != BuildSystem::Cmake && build.cmake.source_dir.is_some() {
            return Err(ManifestError::SourceDirWithoutCMake);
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
        Ok(manifest)
    }

    fn check_targets(&self) -> Result<(), ManifestError> {
        let tables = [
            ("[[bin]]", &self.programs, "tools/<name>/**"),
            ("[[test]]", &self.test_programs, "tests/<name>/**"),
        ];
        for (table, targets, example) in tables {
            if targets.is_empty() {
                continue;
            }
            if !self.uses_fixed_layout() {
                let reason = if self.source.is_some() {
                    "is a recipe"
                } else if self.build.system == BuildSystem::Cmake {
                    "is built with CMake"
                } else {
                    "names its `sources` under [build]"
                };
                return Err(ManifestError::TargetWithoutFixedLayout { table, reason });
            }
            let mut names = BTreeSet::new();
            for target in targets {
                let name = target.name.to_string();
                if target.sources.is_empty() {
                    return Err(ManifestError::TargetWithoutSources { table, name, example });
                }
                if !names.insert(&target.name) {
                    return Err(ManifestError::DuplicateTarget { table, name });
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
        }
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BuildSystem {
    #[default]
    Native,
    Cmake,
}

/// How the package itself is compiled.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Build {
    pub system: BuildSystem,
    /// Source files relative to the package root. Recipes only.
    pub sources: Option<Vec<String>>,
    /// Patterns of sources not to compile, relative to where `sources` are.
    pub exclude: Vec<RelativePath>,
    /// Public include directories. Recipes only; native packages use `include`.
    pub include_dirs: Option<Vec<String>>,
    pub private_include_dirs: Vec<String>,
    pub defines: Vec<String>,
    pub flags: Vec<String>,
    pub link_flags: Vec<String>,
    pub cmake: CMake,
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
pub struct Target {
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
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Exports {
    pub defines: Vec<String>,
    pub system_libs: Vec<SystemLib>,
    pub flags: Vec<String>,
    pub link_flags: Vec<String>,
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
    pub fn dir_name(self) -> &'static str {
        match self {
            Self::Dev => "dev",
            Self::Release => "release",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Profile {
    pub opt_level: OptLevel,
    pub debug: bool,
    pub link: LinkMode,
}

impl Profile {
    const DEV: Self = Self { opt_level: OptLevel::O0, debug: true, link: LinkMode::Dynamic };
    const RELEASE: Self = Self { opt_level: OptLevel::O2, debug: false, link: LinkMode::Dynamic };
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profiles {
    dev: ProfileOverrides,
    release: ProfileOverrides,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
struct ProfileOverrides {
    opt_level: Option<OptLevel>,
    debug: Option<bool>,
    link: Option<LinkMode>,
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
        assert_eq!(exports.flags, ["-ffp-contract=off", "-include", "cfg.h"]);
        assert_eq!(exports.link_flags, ["-framework", "Cocoa", "-framework", "Cocoa"]);
        let libs: Vec<&str> = exports.system_libs.iter().map(SystemLib::as_str).collect();
        assert_eq!(libs, ["dl", "m", "stdc++fs", "pthread"]);
        assert!(parse_with("").unwrap().exports.link_flags.is_empty());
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
}
