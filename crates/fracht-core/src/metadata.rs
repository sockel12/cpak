//! What `fracht metadata` prints: the package, where a build puts its
//! programs and test programs, and the dependencies `Fracht.lock` records,
//! as JSON for editors and other tools.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::brand;
use crate::c_std::CStd;
use crate::cxx_std::CxxStandard;
use crate::feature::{FeatureName, FeatureSet, Features};
use crate::generate::{GENERATED_DIR, Generator, StepTool};
use crate::layout::{self, Linked, Sources};
use crate::libraries::{self, Decision, LibrariesTable, LibraryKind, Reason, Soversion};
use crate::lockfile::Lockfile;
use crate::manifest::{
    BuildSystem, DependencyEntry, DependencyKind, DependencySource, Manifest, ProfileKind,
};
use crate::name::PackageName;
use crate::pkg_config::{self, Found, ModuleName};
use crate::target::{Os, Platform, TargetName};

/// Raised when a key changes its meaning or disappears; new keys leave it alone.
pub const FORMAT: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Metadata {
    pub format: u32,
    pub fracht: String,
    pub package: Package,
    pub build: Build,
    pub programs: Vec<Program>,
    pub tests: Vec<Test>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dependencies: Option<Vec<LockedDependency>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub system_dependencies: Vec<SystemDependency>,
    /// The variables that `fracht run` and `fracht test` start programs and
    /// test programs with besides their own.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub run_environment: BTreeMap<String, String>,
    /// The `[[generate]]` steps, in the order of the manifest.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub generate: Vec<GenerateStep>,
    /// The workspace the package is a member of, if it is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<Workspace>,
}

/// A workspace: its top, where its members build, and its members.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Workspace {
    pub directory: String,
    pub manifest: String,
    pub build_directory: String,
    pub compile_commands: String,
    pub members: Vec<Member>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Member {
    pub name: String,
    pub directory: String,
}

/// What `fracht metadata` says at the top of a workspace that is no package.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct WorkspaceMetadata {
    pub format: u32,
    pub fracht: String,
    pub workspace: Workspace,
}

/// The top of a workspace and its members, by name and directory.
pub struct WorkspaceInput<'a> {
    pub root: &'a Path,
    pub members: &'a [(String, PathBuf)],
    /// The `[libraries]` of the top, which decides for every member.
    pub libraries: Option<&'a LibrariesTable>,
}

pub fn describe_workspace(input: &WorkspaceInput<'_>) -> Result<Workspace, NotUtf8> {
    let members = input
        .members
        .iter()
        .map(|(name, dir)| Ok(Member { name: name.clone(), directory: text(dir)? }))
        .collect::<Result<_, NotUtf8>>()?;
    Ok(Workspace {
        directory: text(input.root)?,
        manifest: text(&input.root.join(brand::MANIFEST_FILE))?,
        build_directory: text(&input.root.join(layout::BUILD_DIR))?,
        compile_commands: text(&layout::compile_commands_file(input.root))?,
        members,
    })
}

impl WorkspaceMetadata {
    pub fn new(workspace: Workspace) -> Self {
        Self { format: FORMAT, fracht: brand::RELEASE.to_owned(), workspace }
    }

    /// The JSON document with a newline at its end.
    pub fn render(&self) -> String {
        // Every value is a string, a number or a list of them, which cannot fail.
        let json = serde_json::to_string_pretty(self).unwrap_or_default();
        format!("{json}\n")
    }
}

/// A `[[generate]]` step, its tool and the files it writes in a build of the profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct GenerateStep {
    pub name: String,
    /// As written.
    pub tool: String,
    /// The program found for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// The build-dependency that fracht builds it from, if it does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub built_from: Option<String>,
    /// Why it cannot run, if it cannot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    pub directory: String,
    pub outputs: Vec<String>,
    /// Whether the headers are on the include path of the packages that use this one.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub public: bool,
}

/// An entry of `[system-dependencies]` and what this machine has for it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct SystemDependency {
    pub name: String,
    pub version: String,
    /// The modules tried, in order.
    pub pkg_config: Vec<String>,
    /// The condition of its `[target.'cfg(…)'.system-dependencies]` table.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub found: Option<FoundModule>,
    /// Why it cannot be used, if it cannot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct FoundModule {
    pub module: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub file: String,
}

/// Every entry of `[system-dependencies]`, the unconditional ones first,
/// each with what `check` finds for it.
pub fn system_dependencies(
    manifest: &Manifest,
    mut check: impl FnMut(&ModuleName, &pkg_config::SystemDependency) -> Result<Found, String>,
) -> Vec<SystemDependency> {
    let unconditional = manifest.system_dependencies.iter().map(|entry| (None, entry));
    let conditional = manifest.target.iter().flat_map(|table| {
        table.system_dependencies.iter().map(|entry| (Some(table.cfg.to_string()), entry))
    });
    unconditional
        .chain(conditional)
        .map(|(target, (key, dependency))| {
            let checked = check(key, dependency);
            let found = checked.as_ref().ok().map(|found| FoundModule {
                module: found.module.clone(),
                version: found.version.clone(),
                file: found.path.to_string_lossy().into_owned(),
            });
            SystemDependency {
                name: key.to_string(),
                version: dependency.version.to_string(),
                pkg_config: dependency.candidates(key).iter().map(ToString::to_string).collect(),
                target,
                found,
                problem: checked.err(),
            }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Package {
    pub name: String,
    pub version: String,
    pub directory: String,
    pub manifest: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cxx_std: Option<CxxStandard>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub c_std: Option<CStd>,
    /// `[features]` as written, if the package has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub features: Option<Features>,
    /// How its own code is built, if it has any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library: Option<Library>,
}

/// Whether a package is a static or a shared library, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Library {
    pub kind: &'static str,
    /// `listed` in `[libraries]` of the root, its `own` `library`, the
    /// root's `default`, or `unset`.
    pub reason: &'static str,
    /// The file a build writes; only for the package itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

impl Library {
    fn of(decision: Decision, path: Option<String>) -> Self {
        let reason = match decision.reason {
            Reason::Listed => "listed",
            Reason::Own => "own",
            Reason::Default => "default",
            Reason::Unset => "unset",
        };
        Self { kind: decision.kind.as_str(), reason, path }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Build {
    pub profile: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub directory: String,
    pub compile_commands: String,
    /// The features that are on, if the package declares any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub features: Option<Vec<FeatureName>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Program {
    pub name: String,
    pub path: String,
    pub sources: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Test {
    pub name: String,
    pub path: String,
    pub sources: Vec<String>,
    pub googletest: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct LockedDependency {
    pub name: String,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// How it is built, where the graph could be loaded and it has code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library: Option<Library>,
    /// The conditions of the package's own entries for it, if only
    /// `[target.'cfg(…)']` tables declare it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub targets: Option<Vec<String>>,
    /// With `targets`: whether one of them holds for the target described.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_target: Option<bool>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "the path {} is not valid UTF-8, which JSON cannot hold\n  \
     move the package to a directory whose path is valid UTF-8",
    .0.display()
)]
pub struct NotUtf8(pub PathBuf);

/// The package in `root`, in the fixed layout or not, as it was loaded.
pub struct Input<'a> {
    pub root: &'a Path,
    pub manifest: &'a Manifest,
    /// What is compiled on every system: the `exclude` of `[target]` tables is not applied.
    pub sources: &'a Sources,
    pub profile: ProfileKind,
    pub target: Option<&'a TargetName>,
    /// The features the command line switches on.
    pub features: &'a FeatureSet,
    pub lockfile: Option<&'a Lockfile>,
    /// See [`system_dependencies`].
    pub system_dependencies: &'a [SystemDependency],
    pub run_environment: &'a [(String, String)],
    /// The steps, each with the program found for it or why none was.
    pub generate: &'a [(Generator, Result<StepTool, String>)],
    /// The workspace the package is a member of, which it builds into.
    pub workspace: Option<&'a WorkspaceInput<'a>>,
    /// The system the build is for, which names shared libraries.
    pub os: Option<Os>,
    /// How each dependency with code of its own is built, by name, where
    /// the graph could be loaded.
    pub libraries: &'a BTreeMap<String, Decision>,
    /// What the conditions of dependencies are evaluated against.
    pub platform: &'a Platform,
}

pub fn describe(input: &Input<'_>) -> Result<Metadata, NotUtf8> {
    let Input {
        root,
        manifest,
        sources,
        profile,
        target,
        features,
        lockfile,
        system_dependencies,
        run_environment,
        generate,
        workspace,
        os,
        libraries,
        platform,
    } = *input;
    let declared = (!manifest.features.is_empty()).then_some(&manifest.features);
    let name = manifest.package.name.as_str();
    let (out_dir, top) = match workspace {
        None => (layout::out_dir(root, target, profile), root),
        Some(workspace) => {
            let dir =
                layout::member_out_dir(workspace.root, target, profile, &manifest.package.name);
            (dir, workspace.root)
        }
    };
    let path = |linked: &Linked<'_>| text(&layout::executable_path(&out_dir, &linked.file));
    let programs = layout::programs(name, sources.main.as_ref(), &sources.programs)
        .iter()
        .map(|program| {
            Ok(Program {
                name: program.name.to_owned(),
                path: path(program)?,
                sources: program.sources.to_vec(),
            })
        })
        .collect::<Result<_, NotUtf8>>()?;
    let library = has_code(manifest, sources, generate)
        .then(|| {
            let table = match workspace {
                Some(workspace) => workspace.libraries.cloned(),
                None => manifest.libraries.clone(),
            };
            let table = table.unwrap_or_default();
            let package = &manifest.package;
            let decision = table.decide(&package.name, package.library, false);
            let file = match decision.kind {
                LibraryKind::Static => layout::static_library(name),
                LibraryKind::Shared => {
                    libraries::shared_library(name, &Soversion::of(&package.version), os)
                }
            };
            text(&out_dir.join("lib").join(file)).map(|path| Library::of(decision, Some(path)))
        })
        .transpose()?;
    let googletest = manifest.uses_googletest();
    let tests = layout::test_programs(name, &sources.tests, &sources.test_programs)
        .iter()
        .map(|test| {
            Ok(Test {
                name: test.name.to_owned(),
                path: path(test)?,
                sources: test.sources.to_vec(),
                googletest,
            })
        })
        .collect::<Result<_, NotUtf8>>()?;
    Ok(Metadata {
        format: FORMAT,
        fracht: brand::RELEASE.to_owned(),
        package: Package {
            name: name.to_owned(),
            version: manifest.package.version.to_string(),
            directory: text(root)?,
            manifest: text(&root.join(brand::MANIFEST_FILE))?,
            cxx_std: manifest.package.cxx_std,
            c_std: manifest.package.c_std,
            features: declared.cloned(),
            library,
        },
        build: Build {
            profile: profile.dir_name(),
            target: target.map(ToString::to_string),
            directory: text(&out_dir)?,
            compile_commands: text(&layout::compile_commands_file(top))?,
            features: declared.map(|_| features.iter().cloned().collect()),
        },
        programs,
        tests,
        dependencies: dependencies(manifest, lockfile, libraries, platform),
        system_dependencies: system_dependencies.to_vec(),
        run_environment: run_environment.iter().cloned().collect(),
        generate: generate
            .iter()
            .map(|(generator, program)| {
                let dir = out_dir.join(GENERATED_DIR).join(name).join(generator.name.as_str());
                let outputs = generator.runs.iter().flat_map(|run| &run.outputs);
                Ok(GenerateStep {
                    name: generator.name.to_string(),
                    tool: generator.tool.to_string(),
                    program: match program {
                        Ok(StepTool::Found(path)) => Some(text(path)?),
                        _ => None,
                    },
                    built_from: match program {
                        Ok(StepTool::Built { package }) => Some(package.clone()),
                        _ => None,
                    },
                    problem: program.as_ref().err().cloned(),
                    directory: text(&dir)?,
                    outputs: outputs
                        .map(|output| text(&dir.join(output)))
                        .collect::<Result<_, _>>()?,
                    public: generator.public,
                })
            })
            .collect::<Result<_, NotUtf8>>()?,
        workspace: workspace.map(describe_workspace).transpose()?,
    })
}

/// What the lockfile records, if it is there and records every direct
/// dependency in a version the manifest accepts. Nothing is resolved, so
/// what it records for the dependencies of dependencies is taken as it is.
fn dependencies(
    manifest: &Manifest,
    lockfile: Option<&Lockfile>,
    libraries: &BTreeMap<String, Decision>,
    platform: &Platform,
) -> Option<Vec<LockedDependency>> {
    let mut direct = DependencyKind::ALL
        .into_iter()
        .flat_map(|kind| manifest.dependency_entries(kind))
        .peekable();
    let Some(lockfile) = lockfile else {
        return direct.peek().is_none().then(Vec::new);
    };
    let versions = lockfile.versions();
    let recorded = |entry: DependencyEntry<'_>| {
        let version = versions.get(entry.name);
        match &entry.dependency.source {
            DependencySource::Registry { req, .. } => {
                version.is_some_and(|version| req.matches(version))
            }
            _ => version.is_some(),
        }
    };
    if !direct.all(recorded) {
        return None;
    }
    let mut conditional: BTreeMap<&PackageName, (Vec<String>, bool)> = BTreeMap::new();
    for kind in DependencyKind::ALL {
        for found in manifest.conditional_dependencies(kind, platform) {
            let (targets, holds) = conditional.entry(found.name).or_default();
            for condition in found.conditions {
                let condition = condition.to_string();
                if !targets.contains(&condition) {
                    targets.push(condition);
                }
            }
            *holds |= found.holds;
        }
    }
    // A package declared unconditionally in another table is a dependency everywhere.
    for kind in DependencyKind::ALL {
        for entry in manifest.dependency_entries(kind).filter(|entry| entry.condition.is_none()) {
            conditional.remove(entry.name);
        }
    }
    let locked = lockfile.packages.iter().map(|package| {
        let condition = conditional.get(&package.name);
        LockedDependency {
            name: package.name.to_string(),
            version: package.version.to_string(),
            source: package.source.as_ref().map(ToString::to_string),
            library: libraries
                .get(package.name.as_str())
                .map(|decision| Library::of(*decision, None)),
            targets: condition.map(|(targets, _)| targets.clone()),
            on_target: condition.map(|(_, holds)| *holds),
        }
    });
    Some(locked.collect())
}

/// Whether the package compiles code of its own into a library.
fn has_code(
    manifest: &Manifest,
    sources: &Sources,
    generate: &[(Generator, Result<StepTool, String>)],
) -> bool {
    match manifest.build.system {
        BuildSystem::Cmake => {
            !manifest.exports.libs.is_empty() || !manifest.exports.pkg_config.is_empty()
        }
        BuildSystem::Native => {
            !sources.library.is_empty()
                || generate.iter().any(|(generator, _)| generator.sources().next().is_some())
        }
    }
}

fn text(path: &Path) -> Result<String, NotUtf8> {
    path.to_str().map(str::to_owned).ok_or_else(|| NotUtf8(path.to_owned()))
}

impl Metadata {
    /// The JSON document with a newline at its end.
    pub fn render(&self) -> String {
        // Every value is a string, a number, a boolean or a list of them, which cannot fail.
        let json = serde_json::to_string_pretty(self).unwrap_or_default();
        format!("{json}\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n";

    fn manifest(extra: &str) -> Manifest {
        Manifest::parse(&format!("{MANIFEST}{extra}")).unwrap()
    }

    fn arranged(manifest: &Manifest, files: &[&str]) -> Sources {
        let files: Vec<String> = files.iter().map(|file| (*file).to_owned()).collect();
        layout::arrange(&files, &manifest.layout_rules()).unwrap()
    }

    fn input<'a>(manifest: &'a Manifest, sources: &'a Sources) -> Input<'a> {
        Input {
            root: Path::new("/work/app"),
            manifest,
            sources,
            profile: ProfileKind::Dev,
            target: None,
            features: &NO_FEATURES,
            lockfile: None,
            system_dependencies: &[],
            run_environment: &[],
            generate: &[],
            workspace: None,
            os: Some(Os::Linux),
            libraries: &NO_LIBRARIES,
            platform: &LINUX,
        }
    }

    static NO_LIBRARIES: BTreeMap<String, Decision> = BTreeMap::new();
    const LINUX: Platform = Platform {
        target: crate::target::Target {
            os: Some(Os::Linux),
            arch: Some(crate::target::Arch::X86_64),
        },
        compiler: crate::target::CompilerKind::Gcc,
    };

    #[test]
    fn a_member_of_a_workspace_builds_below_the_top_and_names_it() {
        let manifest = manifest("");
        let sources = arranged(&manifest, &["src/app.cpp", "src/main.cpp"]);
        let members = [
            ("app".to_owned(), PathBuf::from("/w/app")),
            ("core".to_owned(), PathBuf::from("/w/core")),
        ];
        let shared = crate::manifest::testing::parse_with("[libraries]\nshared = [\"app\"]\n")
            .unwrap()
            .libraries
            .unwrap();
        let workspace =
            WorkspaceInput { root: Path::new("/w"), members: &members, libraries: Some(&shared) };
        let input = Input {
            root: Path::new("/w/app"),
            workspace: Some(&workspace),
            ..input(&manifest, &sources)
        };
        let json: serde_json::Value =
            serde_json::from_str(&describe(&input).unwrap().render()).unwrap();
        assert_eq!(json["build"]["directory"], "/w/build/dev/app");
        assert_eq!(json["build"]["compile-commands"], "/w/build/compile_commands.json");
        assert_eq!(json["programs"][0]["path"], "/w/build/dev/app/bin/app");
        assert_eq!(json["package"]["library"]["kind"], "shared", "the top's [libraries] decides");
        assert_eq!(
            json["workspace"],
            serde_json::json!({
                "directory": "/w",
                "manifest": "/w/Fracht.toml",
                "build-directory": "/w/build",
                "compile-commands": "/w/build/compile_commands.json",
                "members": [{"name": "app", "directory": "/w/app"}, {"name": "core", "directory": "/w/core"}]
            })
        );
        let top = WorkspaceMetadata::new(describe_workspace(&workspace).unwrap()).render();
        assert!(top.starts_with("{\n  \"format\": 1,"), "{top}");
    }

    static NO_FEATURES: FeatureSet = FeatureSet::new();

    #[test]
    fn small_package_renders_exactly_so() {
        let manifest = manifest(
            "c-std = \"gnu11\"\n\n[dev-dependencies]\ngoogletest = \"1\"\n\n\
             [[test]]\nname = \"long\"\nsources = [\"tests/long/**\"]\n",
        );
        let sources = arranged(
            &manifest,
            &[
                "include/app/app.hpp",
                "src/app.cpp",
                "src/main.cpp",
                "src/bin/zip.cpp",
                "tests/app_test.cpp",
                "tests/long/long_test.cpp",
            ],
        );
        let lockfile = Lockfile::parse(
            "version = 1\n\n[[package]]\nname = \"googletest\"\nversion = \"1.18.0\"\n\
             source = \"builtin\"\n",
        )
        .unwrap();
        let mut metadata =
            describe(&Input { lockfile: Some(&lockfile), ..input(&manifest, &sources) }).unwrap();
        metadata.fracht = "0.0.0".to_owned();
        let expected = r#"{
  "format": 1,
  "fracht": "0.0.0",
  "package": {
    "name": "app",
    "version": "0.1.0",
    "directory": "/work/app",
    "manifest": "/work/app/Fracht.toml",
    "cxx-std": "17",
    "c-std": "gnu11",
    "library": {
      "kind": "static",
      "reason": "unset",
      "path": "/work/app/build/dev/lib/libapp.a"
    }
  },
  "build": {
    "profile": "dev",
    "directory": "/work/app/build/dev",
    "compile-commands": "/work/app/build/compile_commands.json"
  },
  "programs": [
    {
      "name": "app",
      "path": "/work/app/build/dev/bin/app",
      "sources": [
        "src/main.cpp"
      ]
    },
    {
      "name": "zip",
      "path": "/work/app/build/dev/bin/zip",
      "sources": [
        "src/bin/zip.cpp"
      ]
    }
  ],
  "tests": [
    {
      "name": "app",
      "path": "/work/app/build/dev/bin/app-tests",
      "sources": [
        "tests/app_test.cpp"
      ],
      "googletest": true
    },
    {
      "name": "long",
      "path": "/work/app/build/dev/bin/app-long-tests",
      "sources": [
        "tests/long/long_test.cpp"
      ],
      "googletest": true
    }
  ],
  "dependencies": [
    {
      "name": "googletest",
      "version": "1.18.0",
      "source": "builtin"
    }
  ]
}
"#;
        assert_eq!(metadata.render(), expected);
    }

    #[test]
    fn the_package_s_library_and_those_of_its_dependencies_say_how_they_are_built() {
        let manifest = manifest(
            "library = \"shared\"\n[libraries]\nstatic = [\"zlib\"]\n\
             [dependencies]\nzlib = \"1\"\nfmt = \"10\"\n",
        );
        let sources = arranged(&manifest, &["src/app.cpp", "src/main.cpp"]);
        let lockfile = Lockfile::parse(
            "version = 1\n\n[[package]]\nname = \"fmt\"\nversion = \"10.2.1\"\n\n\
             [[package]]\nname = \"zlib\"\nversion = \"1.3.1\"\n",
        )
        .unwrap();
        let table = manifest.libraries.clone().unwrap();
        let decisions: BTreeMap<String, Decision> = [
            (
                "fmt".to_owned(),
                table.decide(&"fmt".parse().unwrap(), Some(LibraryKind::Shared), false),
            ),
            ("zlib".to_owned(), table.decide(&"zlib".parse().unwrap(), None, false)),
        ]
        .into();
        let with_lockfile = Input {
            lockfile: Some(&lockfile),
            libraries: &decisions,
            ..input(&manifest, &sources)
        };
        let json: serde_json::Value =
            serde_json::from_str(&describe(&with_lockfile).unwrap().render()).unwrap();
        assert_eq!(
            json["package"]["library"],
            serde_json::json!({
                "kind": "shared",
                "reason": "own",
                "path": "/work/app/build/dev/lib/libapp.so.0.1"
            })
        );
        assert_eq!(
            json["dependencies"][0]["library"],
            serde_json::json!({ "kind": "shared", "reason": "own" })
        );
        assert_eq!(
            json["dependencies"][1]["library"],
            serde_json::json!({ "kind": "static", "reason": "listed" })
        );
        let macos = Input { os: Some(Os::Macos), ..with_lockfile };
        let json: serde_json::Value =
            serde_json::from_str(&describe(&macos).unwrap().render()).unwrap();
        assert_eq!(json["package"]["library"]["path"], "/work/app/build/dev/lib/libapp.0.1.dylib");

        let headers = arranged(&manifest, &["src/main.cpp"]);
        let json: serde_json::Value =
            serde_json::from_str(&describe(&input(&manifest, &headers)).unwrap().render()).unwrap();
        assert!(json["package"].get("library").is_none(), "no code, no library");
    }

    #[test]
    fn release_and_target_choose_the_directory_that_a_build_uses() {
        let manifest = manifest("");
        let sources = arranged(&manifest, &["src/main.cpp", "tests/a.cpp"]);
        let target: TargetName = "aarch64-linux-gnu".parse().unwrap();
        let metadata = describe(&Input {
            profile: ProfileKind::Release,
            target: Some(&target),
            ..input(&manifest, &sources)
        })
        .unwrap();
        assert_eq!(metadata.build.profile, "release");
        assert_eq!(metadata.build.target.as_deref(), Some("aarch64-linux-gnu"));
        let out_dir = "/work/app/build/target/aarch64-linux-gnu/release";
        assert_eq!(metadata.build.directory, out_dir);
        assert_eq!(metadata.programs[0].path, format!("{out_dir}/bin/app"));
        assert_eq!(metadata.tests[0].path, format!("{out_dir}/bin/app-tests"));
        assert!(!metadata.tests[0].googletest);
        assert!(!metadata.render().contains("\"c-std\""));
    }

    #[test]
    fn declared_features_and_those_on_are_reported_where_there_are_any() {
        let manifest = manifest("[features]\ndefault = [\"tls\"]\ntls = []\nzip = []\n");
        let sources = arranged(&manifest, &["src/main.cpp"]);
        let on: FeatureSet = ["zip".parse().unwrap()].into();
        let metadata = describe(&Input { features: &on, ..input(&manifest, &sources) }).unwrap();
        let json: serde_json::Value = serde_json::from_str(&metadata.render()).unwrap();
        assert_eq!(
            json["package"]["features"],
            serde_json::json!({ "default": ["tls"], "tls": [], "zip": [] })
        );
        assert_eq!(json["build"]["features"], serde_json::json!(["zip"]));
        let none: FeatureSet = FeatureSet::new();
        let metadata = describe(&Input { features: &none, ..input(&manifest, &sources) }).unwrap();
        assert!(metadata.render().contains("\"features\": []"));
    }

    #[test]
    fn programs_follow_the_order_of_the_plan() {
        let manifest = manifest("\n[[bin]]\nname = \"pe_pack\"\nsources = [\"tools/pack/**\"]\n");
        let sources = arranged(
            &manifest,
            &["src/bin/zip.cpp", "src/bin/b/main.cpp", "src/main.cpp", "tools/pack/main.cpp"],
        );
        let metadata = describe(&input(&manifest, &sources)).unwrap();
        let names: Vec<&str> = metadata.programs.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["app", "b", "zip", "pe_pack"]);
        assert!(metadata.tests.is_empty());
    }

    #[test]
    fn system_dependencies_are_listed_with_their_condition_and_what_was_found() {
        let manifest = manifest(
            "[system-dependencies]\nzlib = \">=1.2\"\n\
             boost = { version = \"1\", pkg-config = [\"boost-filesystem\", \"boost_filesystem\"] }\n\
             [target.'cfg(unix)'.system-dependencies]\nuuid = \"*\"\n",
        );
        let listed = system_dependencies(&manifest, |key, _| match key.as_str() {
            "zlib" => Ok(Found {
                key: key.clone(),
                module: "zlib".to_owned(),
                version: Some("1.3.1".to_owned()),
                path: "/usr/lib/pkgconfig/zlib.pc".into(),
            }),
            _ => Err(format!("{key} is missing")),
        });
        let sources = Sources::default();
        let metadata =
            describe(&Input { system_dependencies: &listed, ..input(&manifest, &sources) })
                .unwrap();
        let json: serde_json::Value = serde_json::from_str(&metadata.render()).unwrap();
        assert_eq!(
            json["system-dependencies"],
            serde_json::json!([
                {"name": "boost", "version": "^1", "pkg-config": ["boost-filesystem", "boost_filesystem"], "problem": "boost is missing"},
                {"name": "zlib", "version": ">=1.2", "pkg-config": ["zlib"],
                 "found": {"module": "zlib", "version": "1.3.1", "file": "/usr/lib/pkgconfig/zlib.pc"}},
                {"name": "uuid", "version": "*", "pkg-config": ["uuid"], "target": "cfg(unix)", "problem": "uuid is missing"},
            ])
        );
        let plain = describe(&input(&manifest, &sources)).unwrap().render();
        assert!(!plain.contains("system-dependencies"), "left out when there are none");
    }

    #[test]
    fn the_run_environment_is_listed_by_name_when_there_is_one() {
        let manifest = manifest("");
        let sources = Sources::default();
        let variables = [
            ("QT_PLUGIN_PATH".to_owned(), "/qt/plugins".to_owned()),
            ("LD_LIBRARY_PATH".to_owned(), "/qt/lib".to_owned()),
        ];
        let metadata =
            describe(&Input { run_environment: &variables, ..input(&manifest, &sources) }).unwrap();
        let rendered = metadata.render();
        assert!(
            rendered.ends_with(
                "  \"run-environment\": {\n    \"LD_LIBRARY_PATH\": \"/qt/lib\",\n    \
                 \"QT_PLUGIN_PATH\": \"/qt/plugins\"\n  }\n}\n"
            ),
            "{rendered}"
        );
        let plain = describe(&input(&manifest, &sources)).unwrap().render();
        assert!(!plain.contains("run-environment"), "left out when there is none");
    }

    #[test]
    fn generate_steps_list_their_tool_and_the_files_they_write() {
        let manifest = manifest(
            "[[generate]]\nname = \"moc\"\ntool = \"moc\"\nfor-each = \"include/*.hpp\"\n\
             outputs = [\"moc_${stem}.cpp\"]\n\
             [[generate]]\nname = \"rcc\"\ntool = \"rcc\"\ninputs = [\"app.qrc\"]\n\
             outputs = [\"qrc_app.cpp\"]\n",
        );
        let files = ["include/a.hpp".to_owned(), "app.qrc".to_owned()];
        let generators: Vec<Generator> = manifest
            .generate
            .iter()
            .map(|table| {
                let runs = table.runs(&manifest.package.name, &files, |_| {
                    Ok::<_, crate::generate::GenerateError>(Vec::new())
                });
                Generator::new(table, Path::new("/work/app"), runs.unwrap())
            })
            .collect();
        let found = [
            (generators[0].clone(), Ok(StepTool::Found(PathBuf::from("/usr/bin/moc")))),
            (generators[1].clone(), Err("rcc was not found".to_owned())),
        ];
        let sources = Sources::default();
        let metadata = describe(&Input { generate: &found, ..input(&manifest, &sources) }).unwrap();
        let rendered = metadata.render();
        assert!(
            rendered.ends_with(
                "  \"generate\": [\n    {\n      \"name\": \"moc\",\n      \"tool\": \"moc\",\n      \
                 \"program\": \"/usr/bin/moc\",\n      \
                 \"directory\": \"/work/app/build/dev/generated/app/moc\",\n      \
                 \"outputs\": [\n        \"/work/app/build/dev/generated/app/moc/include/moc_a.cpp\"\n      ]\n    },\n    \
                 {\n      \"name\": \"rcc\",\n      \"tool\": \"rcc\",\n      \
                 \"problem\": \"rcc was not found\",\n      \
                 \"directory\": \"/work/app/build/dev/generated/app/rcc\",\n      \
                 \"outputs\": [\n        \"/work/app/build/dev/generated/app/rcc/qrc_app.cpp\"\n      ]\n    }\n  ]\n}\n"
            ),
            "{rendered}"
        );
        let plain = describe(&input(&manifest, &sources)).unwrap().render();
        assert!(!plain.contains("\"generate\""), "left out when there are none");
    }

    #[test]
    fn dependencies_are_known_only_from_a_lockfile_that_covers_the_manifest() {
        let lockfile = |version: &str| {
            Lockfile::parse(&format!(
                "version = 1\n\n[[package]]\nname = \"fmt\"\nversion = \"{version}\"\n\
                 source = \"default\"\n\n[[package]]\nname = \"local\"\nversion = \"0.1.0\"\n"
            ))
            .unwrap()
        };
        let with_deps = manifest("[dependencies]\nfmt = \"10\"\nlocal = { path = \"../local\" }\n");
        let current = lockfile("10.2.1");
        let listed = dependencies(&with_deps, Some(&current), &NO_LIBRARIES, &LINUX).unwrap();
        assert_eq!(listed[0].source.as_deref(), Some("default"));
        assert_eq!(listed[1].source, None, "a path dependency has no source");
        assert_eq!(dependencies(&with_deps, Some(&lockfile("9.1.0")), &NO_LIBRARIES, &LINUX), None);
        assert_eq!(dependencies(&with_deps, None, &NO_LIBRARIES, &LINUX), None);
        let more = manifest("[dependencies]\nfmt = \"10\"\nzlib = \"1\"\n");
        assert_eq!(dependencies(&more, Some(&current), &NO_LIBRARIES, &LINUX), None);
        assert_eq!(dependencies(&manifest(""), None, &NO_LIBRARIES, &LINUX), Some(Vec::new()));
    }

    #[test]
    fn a_dependency_only_target_tables_declare_names_its_conditions() {
        let lockfile = Lockfile::parse(
            "version = 1\n\n[[package]]\nname = \"epoll\"\nversion = \"1.0.0\"\nsource = \"default\"\n\n\
             [[package]]\nname = \"fmt\"\nversion = \"10.2.1\"\nsource = \"default\"\n\n\
             [[package]]\nname = \"winsock\"\nversion = \"2.0.0\"\nsource = \"default\"\n",
        )
        .unwrap();
        let manifest = manifest(
            "[dependencies]\nfmt = \"10\"\n\
             [target.'cfg(windows)'.dependencies]\nwinsock = \"2\"\nepoll = \"1\"\n\
             [target.'cfg(os = \"linux\")'.dev-dependencies]\nepoll = \"1\"\n\
             [target.'cfg(unix)'.build-dependencies]\nfmt = \"10\"\n",
        );
        let listed = dependencies(&manifest, Some(&lockfile), &NO_LIBRARIES, &LINUX).unwrap();
        let shown: Vec<String> = listed
            .iter()
            .map(|dependency| {
                let json = serde_json::to_value(dependency).unwrap();
                format!("{} {} {}", json["name"], json["targets"], json["on-target"])
            })
            .collect();
        assert_eq!(
            shown,
            [
                r#""epoll" ["cfg(windows)","cfg(os = \"linux\")"] true"#,
                r#""fmt" null null"#,
                r#""winsock" ["cfg(windows)"] false"#,
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn path_that_is_not_utf8_is_an_error() {
        use std::os::unix::ffi::OsStrExt;
        let root = Path::new(std::ffi::OsStr::from_bytes(b"/work/\xff"));
        let manifest = manifest("");
        let sources = Sources::default();
        let error = describe(&Input { root, ..input(&manifest, &sources) }).unwrap_err();
        assert!(error.to_string().starts_with("the path /work/"), "{error}");
    }
}
