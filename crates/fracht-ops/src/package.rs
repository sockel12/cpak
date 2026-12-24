//! A package on disk: its manifest, its files and the layout rules.

use std::path::{Path, PathBuf};

use fracht_core::generate::{GenerateError, GenerateTable, Generator};
use fracht_core::layout::{self, AngleInclude, LayoutError, Sources};
use fracht_core::manifest::{BuildSystem, Manifest, ManifestError, Table};
use fracht_core::path::RelativePath;
use fracht_core::pkg_config::SystemFlags;
use fracht_core::placeholder::{Expandable, Facts};
use fracht_core::plan::{CMakeBuild, Unit};
use fracht_core::target::CfgFacts;
use fracht_core::{brand, cmake, generate};

use crate::fsx::{self, IoError};

/// Copies of dependency sources kept inside a project, relative to its root.
pub const VENDOR_DIR: &str = "vendor";
/// A directory with this name next to a recipe holds the code that the
/// recipe's `[source]` would otherwise download.
pub const UPSTREAM_DIR: &str = "upstream";
/// The top-level directories of a package that fracht fills itself.
pub const OWN_DIRS: [&str; 3] = [layout::BUILD_DIR, VENDOR_DIR, UPSTREAM_DIR];
/// The top-level files of a package that fracht writes.
pub const OWN_FILES: [&str; 1] = [brand::LOCK_FILE];

#[derive(Clone, Debug)]
pub struct Package {
    /// The directory of the manifest.
    pub root: PathBuf,
    /// The directory of the code: `root`, or what a recipe's `[source]` unpacks to.
    pub source_root: PathBuf,
    pub manifest: Manifest,
    /// What is compiled on every system.
    pub sources: Sources,
    /// The files that the `sources` of each target table name, in the order of the tables.
    conditional_sources: Vec<Vec<String>>,
    /// The `[[generate]]` steps with the files they read; their tools are not looked for yet.
    pub generators: Vec<Generator>,
    /// The steps of each target table, in the order of the tables; `for_target` keeps those of
    /// the tables that apply.
    conditional_generators: Vec<Vec<Generator>>,
    /// The symbolic links among the sources that lead out of the package and
    /// are not followed, relative to the source root, sorted.
    pub leading_out: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum PackageError {
    #[error(
        "no {manifest} in {} or any directory above it\n  \
         `{tool} new <name>` creates a package, `{tool} init` turns this directory into one",
        start.display(), manifest = brand::MANIFEST_FILE, tool = brand::TOOL_NAME
    )]
    NotFound { start: PathBuf },
    #[error("{}: {source}", path.display())]
    Manifest { path: PathBuf, source: ManifestError },
    #[error(
        "package `{name}` has no `{dir}/` directory\n  \
         a package keeps its files in include/, src/ and tests/; `{tool} init` creates what is missing",
        tool = brand::TOOL_NAME
    )]
    MissingDirectory { name: String, dir: &'static str },
    #[error(
        "`exclude` under {table} of package `{name}` has the pattern `{pattern}`, which matches none of its sources\n  \
         patterns are relative to {}, and only files that would be compiled on some system can be excluded; \
         correct the pattern or remove it",
        root.display()
    )]
    UnmatchedExclude { table: Table, name: String, pattern: String, root: PathBuf },
    #[error("package `{name}`: {source}")]
    Layout { name: String, source: LayoutError },
    #[error(
        "`sources` under [target.'{cfg}'.build] of package `{name}` has the entry `{entry}`, which matches no file\n  \
         entries are relative to {}, and must match a file on every system, so that a typo shows; \
         correct the entry or remove it",
        root.display()
    )]
    UnmatchedConditionalSource { cfg: String, name: String, entry: String, root: PathBuf },
    #[error("{}", describe(.0))]
    AngleIncludes(Vec<OwnHeaderInAngles>),
    #[error(transparent)]
    Inherit(Box<crate::workspace::InheritFailure>),
    /// Finding the workspace a member takes values from failed.
    #[error("{0}")]
    Workspace(String),
    #[error(transparent)]
    Generate(#[from] GenerateError),
    #[error(transparent)]
    Io(#[from] IoError),
}

#[derive(Debug)]
pub struct OwnHeaderInAngles {
    pub file: String,
    pub include: AngleInclude,
}

fn describe(found: &[OwnHeaderInAngles]) -> String {
    let mut text = String::from("headers of the package itself must be included with quotes");
    for OwnHeaderInAngles { file, include } in found {
        let AngleInclude { line, header } = include;
        text.push_str(&format!(
            "\n  {file}:{line}: write #include \"{header}\" instead of <{header}>"
        ));
    }
    text
}

/// `root` is the directory the patterns of the package are relative to.
fn layout_error(manifest: &Manifest, root: &Path, error: LayoutError) -> PackageError {
    let name = manifest.package.name.to_string();
    match error {
        LayoutError::UnmatchedExclude { table, pattern } => {
            PackageError::UnmatchedExclude { table, name, pattern, root: root.to_owned() }
        }
        source => PackageError::Layout { name, source },
    }
}

/// The directory of the nearest manifest at or above `start`.
pub fn locate(start: &Path) -> Result<PathBuf, PackageError> {
    start
        .ancestors()
        // A manifest that is not a file is reported when it cannot be read.
        .find(|dir| dir.join(brand::MANIFEST_FILE).exists())
        .map(Path::to_owned)
        .ok_or_else(|| PackageError::NotFound { start: start.to_owned() })
}

/// The manifest in `dir` whose text is `text`, with what it takes from its
/// workspace written out.
pub fn manifest_of(dir: &Path, text: &str) -> Result<Manifest, PackageError> {
    let text = crate::workspace::inherited_text(dir, text)?;
    let path = dir.join(brand::MANIFEST_FILE);
    Manifest::parse(&text).map_err(|source| PackageError::Manifest { path, source })
}

impl Package {
    pub fn load(root: &Path) -> Result<Self, PackageError> {
        let path = root.join(brand::MANIFEST_FILE);
        let manifest = manifest_of(root, &fsx::read_small_text(&path, fsx::Small::MANIFEST)?)?;

        let mut files = Vec::new();
        let mut leading_out = Vec::new();
        let sources = if manifest.uses_fixed_layout() {
            let mut add = |dir: &str, listing: fsx::Listing| {
                let prefix = |file: String| {
                    if dir.is_empty() { file } else { format!("{dir}/{file}") }
                };
                files.extend(listing.files.into_iter().map(prefix));
                leading_out.extend(listing.leading_out.into_iter().map(prefix));
            };
            for dir in layout::REQUIRED_DIRS {
                add(dir, fsx::listing_within(&root.join(dir), root, &[])?);
            }
            // Only where a `[[bin]]` pattern can match, and never into what fracht writes.
            let skipped: Vec<&str> = layout::REQUIRED_DIRS.into_iter().chain(OWN_DIRS).collect();
            for dir in layout::program_dirs(&manifest.programs) {
                let top = dir.split('/').next().unwrap_or_default();
                if dir.is_empty() {
                    add("", fsx::listing_within(root, root, &skipped)?);
                } else if !skipped.contains(&top) {
                    add(&dir, fsx::listing_within(&root.join(&dir), root, &[])?);
                }
            }
            files.sort();
            files.dedup();
            layout::arrange(&files, &manifest.layout_rules())
                .map_err(|error| layout_error(&manifest, root, error))?
        } else {
            Sources::default()
        };
        leading_out.sort();
        leading_out.dedup();
        let package = Self {
            root: root.to_owned(),
            source_root: root.to_owned(),
            manifest,
            sources,
            conditional_sources: Vec::new(),
            generators: Vec::new(),
            conditional_generators: Vec::new(),
            leading_out,
        };
        // The sources of a recipe are known once its code has been fetched.
        if package.manifest.source.is_some() { Ok(package) } else { package.with_source(root) }
    }

    /// Points a package that does not follow the fixed layout to its code.
    pub fn with_source(mut self, source_root: &Path) -> Result<Self, PackageError> {
        self.source_root = source_root.to_owned();
        (self.generators, self.conditional_generators) = self.match_generators()?;
        // A package in the fixed layout was arranged when it was loaded.
        if self.manifest.uses_fixed_layout() {
            return Ok(self);
        }
        let manifest = &self.manifest;
        let name = || manifest.package.name.to_string();
        let tables: Vec<_> = manifest.target.iter().collect();
        let conditional = tables.iter().flat_map(|table| &table.build.sources);
        let needs_files = conditional.clone().next().is_some()
            || manifest
                .build
                .sources
                .iter()
                .flatten()
                .any(|entry| layout::is_pattern(entry.as_str()));
        // The `build/` of a package fracht does not download holds what fracht wrote.
        let skipped: &[&str] = if manifest.source.is_none() { &[layout::BUILD_DIR] } else { &[] };
        let files = if needs_files {
            let listing = fsx::listing_within(source_root, source_root, skipped)?;
            self.leading_out = listing.leading_out;
            listing.files
        } else {
            Vec::new()
        };
        if let Some(entries) = &manifest.build.sources {
            self.sources.library = layout::select(entries, &files);
        }
        for table in &tables {
            let unmatched = table.build.sources.iter().find(|entry| {
                if layout::is_pattern(entry.as_str()) {
                    layout::select(std::slice::from_ref(entry), &files).is_empty()
                } else {
                    !files.iter().any(|file| file == entry.as_str())
                }
            });
            if let Some(entry) = unmatched {
                return Err(PackageError::UnmatchedConditionalSource {
                    cfg: table.cfg.to_string(),
                    name: name(),
                    entry: entry.as_str().to_owned(),
                    root: self.source_root.clone(),
                });
            }
        }
        let conditional_sources: Vec<Vec<String>> =
            tables.iter().map(|table| layout::select(&table.build.sources, &files)).collect();

        // Every pattern is checked against what any system compiles, so that a
        // typo shows on every system.
        let compiled: Vec<&str> = self
            .sources
            .compiled()
            .chain(conditional_sources.iter().flatten())
            .map(String::as_str)
            .collect();
        layout::check_excludes(&manifest.excludes(), &compiled)
            .map_err(|error| layout_error(manifest, &self.source_root, error))?;
        self.sources.exclude(&manifest.build.exclude);
        self.conditional_sources = conditional_sources;
        Ok(self)
    }

    /// Finds the files that each `[[generate]]` step reads.
    fn match_generators(&self) -> Result<(Vec<Generator>, Vec<Vec<Generator>>), PackageError> {
        let manifest = &self.manifest;
        if manifest.all_generate().next().is_none() {
            return Ok((Vec::new(), vec![Vec::new(); manifest.target.iter().count()]));
        }
        // What fracht writes into a package of the user is never an input.
        let skipped: &[&str] = if manifest.source.is_none() { &OWN_DIRS } else { &[] };
        let mut dirs: Vec<String> =
            manifest.all_generate().flat_map(|(_, step)| step.searched_dirs()).collect();
        dirs.sort();
        dirs.dedup();
        let mut files = Vec::new();
        for dir in dirs.iter().filter(|dir| !dirs.iter().any(|other| is_below(dir, other))) {
            if dir.is_empty() {
                files.extend(fsx::files_below_except(&self.source_root, skipped)?);
            } else if !skipped.contains(&dir.split('/').next().unwrap_or_default()) {
                let below = fsx::files_within(&self.source_root.join(dir), &self.source_root, &[])?;
                files.extend(below.into_iter().map(|file| format!("{dir}/{file}")));
            }
        }
        files.sort();
        let read = |file: &str| fsx::read(&self.source_root.join(file)).map_err(PackageError::Io);
        let matched = |step: &GenerateTable| {
            let runs = step.runs(&manifest.package.name, &files, read)?;
            Ok::<_, PackageError>(Generator::new(step, &self.root, runs))
        };
        let own = manifest.generate.iter().map(matched).collect::<Result<_, _>>()?;
        let conditional = manifest
            .target
            .iter()
            .map(|table| table.generate.iter().map(matched).collect::<Result<_, _>>())
            .collect::<Result<_, _>>()?;
        Ok((own, conditional))
    }

    /// The package as it is built where `facts` hold: with the settings and
    /// sources of the target tables that apply.
    pub fn for_target(&self, facts: &CfgFacts<'_>) -> Self {
        let manifest = self.manifest.for_target(facts);
        let mut sources = self.sources.clone();
        let tables = self.manifest.target.iter().zip(&self.conditional_sources);
        for (_, files) in tables.filter(|(table, _)| table.cfg.matches(facts)) {
            sources.library.extend(files.iter().cloned());
        }
        if sources.library.len() > self.sources.library.len() {
            sources.library.sort();
            sources.library.dedup();
        }
        sources.exclude(&manifest.build.exclude);
        let mut generators = self.generators.clone();
        let steps = self.manifest.target.iter().zip(&self.conditional_generators);
        for (_, matched) in steps.filter(|(table, _)| table.cfg.matches(facts)) {
            generators.extend(matched.iter().cloned());
        }
        Self {
            root: self.root.clone(),
            source_root: self.source_root.clone(),
            manifest,
            sources,
            conditional_sources: Vec::new(),
            generators,
            conditional_generators: Vec::new(),
            leading_out: self.leading_out.clone(),
        }
    }

    pub fn is_built_by_cmake(&self) -> bool {
        self.manifest.build.system == BuildSystem::Cmake
    }

    /// Where CMake finds the top-level `CMakeLists.txt` of a package it builds.
    pub fn cmake_source_dir(&self) -> PathBuf {
        // Collecting the components drops the `.` of a directory that is the root itself.
        self.source_root.join(self.manifest.build.cmake.source_dir()).components().collect()
    }

    /// The directory of a CMake project that lies below `build/`, as zstd's
    /// does in `build/cmake`, relative to the source root. Only what fracht
    /// writes into `build/` is then fracht's.
    pub fn cmake_project_in_build_dir(&self) -> Option<PathBuf> {
        let source_dir = self.cmake_source_dir();
        let project = source_dir.strip_prefix(&self.source_root).ok()?;
        let below_build = self.is_built_by_cmake() && project.starts_with(layout::BUILD_DIR);
        below_build.then(|| project.to_owned())
    }

    /// The files whose change calls for building again, for a package that
    /// another build system compiles. Relative to the source root.
    pub fn tracked_files(&self) -> Result<Vec<String>, IoError> {
        let mut files = fsx::files_below_except(&self.source_root, &[layout::BUILD_DIR])?;
        if let Some(project) = self.cmake_project_in_build_dir() {
            let below =
                fsx::files_within(&self.source_root.join(&project), &self.source_root, &[])?;
            let project = project.to_string_lossy();
            files.extend(below.into_iter().map(|file| format!("{project}/{file}")));
            files.sort();
        }
        Ok(files)
    }

    /// The rules for a package under development, for its headers, library
    /// and program. Packages from a registry passed them when they were published.
    pub fn check_layout(&self) -> Result<(), PackageError> {
        self.check_directories()?;
        if !self.manifest.uses_fixed_layout() {
            return Ok(());
        }
        let headers =
            self.sources.headers.iter().map(|header| format!("{}/{header}", layout::INCLUDE_DIR));
        let programs = self.sources.programs.iter().flat_map(|program| &program.sources);
        let sources = self.sources.library.iter().chain(&self.sources.main).chain(programs);
        self.check_includes(headers.chain(sources.cloned()))
    }

    /// The directories of the fixed layout, the part of [`Package::check_layout`]
    /// that reads no file.
    pub fn check_directories(&self) -> Result<(), PackageError> {
        if !self.manifest.uses_fixed_layout() {
            return Ok(());
        }
        for dir in layout::REQUIRED_DIRS {
            if !self.root.join(dir).is_dir() {
                let name = self.manifest.package.name.to_string();
                return Err(PackageError::MissingDirectory { name, dir });
            }
        }
        Ok(())
    }

    /// The include rule of [`Package::check_layout`] for the test sources,
    /// for the commands that compile them.
    pub fn check_tests(&self) -> Result<(), PackageError> {
        if !self.manifest.uses_fixed_layout() {
            return Ok(());
        }
        let programs = self.sources.test_programs.iter().flat_map(|program| &program.sources);
        self.check_includes(self.sources.tests.iter().chain(programs).cloned())
    }

    fn check_includes(&self, files: impl Iterator<Item = String>) -> Result<(), PackageError> {
        let mut found = Vec::new();
        for file in files {
            // Not every header is text a compiler would accept as UTF-8; such files are skipped.
            let Ok(text) = String::from_utf8(fsx::read(&self.root.join(&file))?) else { continue };
            let includes = layout::angle_includes_of_own_headers(&text, &self.sources.headers);
            found.extend(
                includes
                    .into_iter()
                    .map(|include| OwnHeaderInAngles { file: file.clone(), include }),
            );
        }
        if found.is_empty() { Ok(()) } else { Err(PackageError::AngleIncludes(found)) }
    }

    /// The package as the build planner sees it, without its dependencies,
    /// with the placeholders of its lists replaced by its own facts.
    pub fn unit(&self) -> Unit {
        let build = &self.manifest.build;
        // Collecting the components drops the `.` of an entry that names the root itself.
        let below_root = |dir: &str| self.source_root.join(dir).components().collect();
        let dirs = |dirs: &[RelativePath]| {
            dirs.iter().map(|dir| below_root(dir.as_str())).collect::<Vec<PathBuf>>()
        };
        let fixed = self.manifest.uses_fixed_layout();
        let exports = &self.manifest.exports;
        let default_include = || vec![RelativePath::include_dir()];
        let lists = self.cmake_source_dir().join(cmake::LISTS_FILE);
        let cmake_lists = lists.strip_prefix(&self.source_root).unwrap_or(&lists);
        let cmake = self.is_built_by_cmake().then(|| CMakeBuild {
            source_dir: self.cmake_source_dir(),
            options: build.cmake.options.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
            libs: exports.libs.iter().map(|lib| lib.as_str().to_owned()).collect(),
            include_dirs: exports
                .include_dirs
                .clone()
                .unwrap_or_else(default_include)
                .iter()
                .map(|dir| dir.as_str().to_owned())
                .collect(),
            pkg_config: exports.pkg_config.clone(),
            resolved: false,
            inputs: vec![cmake_lists.to_string_lossy().into_owned()],
        });
        let (include_dirs, private_include_dirs) = if cmake.is_some() {
            (Vec::new(), Vec::new())
        } else if fixed {
            (vec![below_root(layout::INCLUDE_DIR)], vec![below_root(layout::SOURCE_DIR)])
        } else {
            let public = build.include_dirs.clone().unwrap_or_else(default_include);
            (dirs(&public), dirs(&build.private_include_dirs))
        };
        let package_dir = self.root.to_string_lossy();
        let version = self.manifest.package.version.to_string();
        let facts = Facts {
            name: self.manifest.package.name.as_str(),
            version: &version,
            package_dir: &package_dir,
        };
        let expand = |entry: &Expandable| entry.expand(&facts);
        Unit {
            name: Some(self.manifest.package.name.clone()),
            root: self.source_root.clone(),
            library_sources: self.sources.library.clone(),
            main: self.sources.main.clone(),
            programs: self.sources.programs.clone(),
            test_sources: self.sources.tests.clone(),
            test_programs: self.sources.test_programs.clone(),
            test: build.test.lists.map(expand),
            include_dirs,
            private_include_dirs,
            quote_own_includes: fixed,
            is_recipe: self.manifest.source.is_some(),
            warnings: false,
            own: build.lists.map(expand),
            exported: exports.lists.map(expand),
            system_libs: exports.system_libs.iter().map(|lib| lib.as_str().to_owned()).collect(),
            system_dependencies: self.manifest.system_dependencies.clone(),
            system: SystemFlags::default(),
            cmake,
            out_dir: None,
            dependencies: Vec::new(),
            dev_dependencies: Vec::new(),
            c_std: self.manifest.package.c_std,
            cxx_std: self.manifest.package.cxx_std,
            generate: self.generators.clone(),
            // The root package decides, for the whole build.
            shared: None,
        }
    }

    /// Whether the package has code of its own to link on some target:
    /// sources, also those of a target table, generated sources, or
    /// libraries that its CMake build installs.
    pub fn may_have_code(&self) -> bool {
        if self.is_built_by_cmake() {
            return !self.manifest.exports.libs.is_empty()
                || !self.manifest.exports.pkg_config.is_empty();
        }
        !self.sources.library.is_empty()
            || self.conditional_sources.iter().any(|files| !files.is_empty())
            || generate::sources(&self.generators).next().is_some()
            || self
                .conditional_generators
                .iter()
                .any(|steps| generate::sources(steps).next().is_some())
    }
}

/// Whether `dir` lies below `other`, which is not the same directory; `` is the root.
fn is_below(dir: &str, other: &str) -> bool {
    dir != other
        && (other.is_empty() || dir.strip_prefix(other).is_some_and(|rest| rest.starts_with('/')))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(build: &str) -> Package {
        let manifest = Manifest::parse(&format!(
            "[package]\nname = \"z\"\nversion = \"1.0.0\"\ncxx-std = \"11\"\n{build}"
        ))
        .unwrap();
        let root = PathBuf::from("/p");
        let (source_root, sources) = (root.clone(), Sources::default());
        Package {
            root,
            source_root,
            manifest,
            sources,
            conditional_sources: Vec::new(),
            generators: Vec::new(),
            conditional_generators: Vec::new(),
            leading_out: Vec::new(),
        }
    }

    #[test]
    fn only_a_cmake_project_below_build_keeps_build_dir() {
        let below = "[build]\nsystem = \"cmake\"\n[build.cmake]\nsource-dir = \"build/cmake\"\n";
        assert_eq!(package(below).cmake_project_in_build_dir(), Some("build/cmake".into()));
        let elsewhere = "[build]\nsystem = \"cmake\"\n[build.cmake]\nsource-dir = \"cmake\"\n";
        assert_eq!(package(elsewhere).cmake_project_in_build_dir(), None);
        assert_eq!(package("[build]\nsystem = \"cmake\"\n").cmake_project_in_build_dir(), None);
        assert_eq!(package("").cmake_project_in_build_dir(), None);
    }
}
