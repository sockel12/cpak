//! A package on disk: its manifest, its files and the layout rules.

use std::path::{Path, PathBuf};

use fracht_core::layout::{self, AngleInclude, LayoutError, Rules, Sources};
use fracht_core::manifest::{BuildSystem, Manifest, ManifestError};
use fracht_core::plan::{CMakeBuild, Unit};
use fracht_core::{brand, cmake};

use crate::fsx::{self, IoError};
use crate::graph::{UPSTREAM_DIR, VENDOR_DIR};

#[derive(Clone, Debug)]
pub struct Package {
    /// The directory of the manifest.
    pub root: PathBuf,
    /// The directory of the code: `root`, or what a recipe's `[source]` unpacks to.
    pub source_root: PathBuf,
    pub manifest: Manifest,
    pub sources: Sources,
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
        "`exclude` under [build] of package `{name}` has the pattern `{pattern}`, which matches none of its sources\n  \
         patterns are relative to {}, and only files that would be compiled can be excluded; \
         correct the pattern or remove it",
        root.display()
    )]
    UnmatchedExclude { name: String, pattern: String, root: PathBuf },
    #[error("package `{name}`: {source}")]
    Layout { name: String, source: LayoutError },
    #[error("{}", describe(.0))]
    AngleIncludes(Vec<OwnHeaderInAngles>),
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

/// The directory of the nearest manifest at or above `start`.
pub fn locate(start: &Path) -> Result<PathBuf, PackageError> {
    start
        .ancestors()
        .find(|dir| dir.join(brand::MANIFEST_FILE).is_file())
        .map(Path::to_owned)
        .ok_or_else(|| PackageError::NotFound { start: start.to_owned() })
}

impl Package {
    pub fn load(root: &Path) -> Result<Self, PackageError> {
        let path = root.join(brand::MANIFEST_FILE);
        let manifest = Manifest::parse(&fsx::read_to_string(&path)?)
            .map_err(|source| PackageError::Manifest { path, source })?;

        let sources = if manifest.uses_fixed_layout() {
            let mut files = Vec::new();
            for dir in layout::REQUIRED_DIRS {
                let below = fsx::files_below(&root.join(dir))?;
                files.extend(below.into_iter().map(|file| format!("{dir}/{file}")));
            }
            if !manifest.programs.is_empty() {
                let skipped = [layout::BUILD_DIR, VENDOR_DIR, UPSTREAM_DIR];
                let elsewhere = |file: &String| {
                    let top = file.split_once('/').map(|(top, _)| top);
                    !top.is_some_and(|top| {
                        layout::REQUIRED_DIRS.contains(&top) || skipped.contains(&top)
                    })
                };
                files.extend(fsx::files_below(root)?.into_iter().filter(elsewhere));
            }
            let rules = Rules {
                package: &manifest.package.name,
                exclude: &manifest.build.exclude,
                programs: &manifest.programs,
                test_programs: &manifest.test_programs,
            };
            layout::arrange(&files, &rules).map_err(|error| {
                let name = manifest.package.name.to_string();
                match error {
                    LayoutError::UnmatchedExclude { pattern } => {
                        PackageError::UnmatchedExclude { name, pattern, root: root.to_owned() }
                    }
                    source => PackageError::Layout { name, source },
                }
            })?
        } else {
            Sources::default()
        };
        let package =
            Self { root: root.to_owned(), source_root: root.to_owned(), manifest, sources };
        // The sources of a recipe are known once its code has been fetched.
        if package.manifest.source.is_some() { Ok(package) } else { package.with_source(root) }
    }

    /// Points a package that does not follow the fixed layout to its code.
    pub fn with_source(mut self, source_root: &Path) -> Result<Self, PackageError> {
        self.source_root = source_root.to_owned();
        if self.manifest.uses_fixed_layout() {
            return Ok(self);
        }
        if let Some(entries) = &self.manifest.build.sources {
            let files = if entries.iter().any(|entry| layout::is_pattern(entry)) {
                fsx::files_below(source_root)?
            } else {
                Vec::new()
            };
            self.sources.library = layout::select(entries, &files);
        }
        let exclude = &self.manifest.build.exclude;
        let compiled: Vec<&str> = self.sources.compiled().map(String::as_str).collect();
        if let Some(pattern) = layout::unmatched(exclude, &compiled) {
            return Err(PackageError::UnmatchedExclude {
                name: self.manifest.package.name.to_string(),
                pattern: pattern.to_owned(),
                root: self.source_root.clone(),
            });
        }
        self.sources.exclude(exclude);
        Ok(self)
    }

    pub fn is_built_by_cmake(&self) -> bool {
        self.manifest.build.system == BuildSystem::Cmake
    }

    /// Where CMake finds the top-level `CMakeLists.txt` of a package it builds.
    pub fn cmake_source_dir(&self) -> PathBuf {
        // Collecting the components drops the `.` of a directory that is the root itself.
        self.source_root.join(self.manifest.build.cmake.source_dir()).components().collect()
    }

    /// The files whose change calls for building again, for a package that
    /// another build system compiles. Relative to the source root.
    pub fn tracked_files(&self) -> Result<Vec<String>, IoError> {
        let own_output = format!("{}/", layout::BUILD_DIR);
        // A CMake project may lie below `build/`, as zstd's does in `build/cmake`.
        let source_dir = self.cmake_source_dir();
        let source_dir = source_dir.strip_prefix(&self.source_root).unwrap_or(&source_dir);
        let project = format!("{}/", source_dir.to_string_lossy());
        let files = fsx::files_below(&self.source_root)?;
        let tracked = |file: &String| !file.starts_with(&own_output) || file.starts_with(&project);
        Ok(files.into_iter().filter(tracked).collect())
    }

    /// The rules for a package under development, for its headers, library
    /// and program. Packages from a registry passed them when they were published.
    pub fn check_layout(&self) -> Result<(), PackageError> {
        if !self.manifest.uses_fixed_layout() {
            return Ok(());
        }
        for dir in layout::REQUIRED_DIRS {
            if !self.root.join(dir).is_dir() {
                let name = self.manifest.package.name.to_string();
                return Err(PackageError::MissingDirectory { name, dir });
            }
        }
        let headers =
            self.sources.headers.iter().map(|header| format!("{}/{header}", layout::INCLUDE_DIR));
        let programs = self.sources.programs.iter().flat_map(|program| &program.sources);
        let sources = self.sources.library.iter().chain(&self.sources.main).chain(programs);
        self.check_includes(headers.chain(sources.cloned()))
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

    /// The package as the build planner sees it, without its dependencies.
    pub fn unit(&self) -> Unit {
        let build = &self.manifest.build;
        // Collecting the components drops the `.` of an entry that names the root itself.
        let below_root = |dir: &String| self.source_root.join(dir).components().collect();
        let dirs = |dirs: &[String]| dirs.iter().map(below_root).collect::<Vec<PathBuf>>();
        let fixed = self.manifest.uses_fixed_layout();
        let exports = &self.manifest.exports;
        let default_include = || vec![layout::INCLUDE_DIR.to_owned()];
        let lists = self.cmake_source_dir().join(cmake::LISTS_FILE);
        let cmake_lists = lists.strip_prefix(&self.source_root).unwrap_or(&lists);
        let cmake = self.is_built_by_cmake().then(|| CMakeBuild {
            source_dir: self.cmake_source_dir(),
            options: build.cmake.options.clone().into_iter().collect(),
            libs: exports.libs.clone(),
            include_dirs: exports.include_dirs.clone().unwrap_or_else(default_include),
            inputs: vec![cmake_lists.to_string_lossy().into_owned()],
        });
        let (include_dirs, private_include_dirs) = if cmake.is_some() {
            (Vec::new(), Vec::new())
        } else if fixed {
            (dirs(&[layout::INCLUDE_DIR.to_owned()]), dirs(&[layout::SOURCE_DIR.to_owned()]))
        } else {
            let public = build.include_dirs.clone().unwrap_or_else(default_include);
            (dirs(&public), dirs(&build.private_include_dirs))
        };
        Unit {
            name: Some(self.manifest.package.name.clone()),
            root: self.source_root.clone(),
            library_sources: self.sources.library.clone(),
            main: self.sources.main.clone(),
            programs: self.sources.programs.clone(),
            test_sources: self.sources.tests.clone(),
            test_programs: self.sources.test_programs.clone(),
            include_dirs,
            private_include_dirs,
            quote_own_includes: fixed,
            defines: build.defines.clone(),
            exported_defines: exports.defines.clone(),
            flags: build.flags.clone(),
            exported_flags: exports.flags.clone(),
            link_flags: build.link_flags.clone(),
            exported_link_flags: exports.link_flags.clone(),
            system_libs: exports.system_libs.iter().map(|lib| lib.as_str().to_owned()).collect(),
            cmake,
            out_dir: None,
            dependencies: Vec::new(),
            dev_dependencies: Vec::new(),
        }
    }
}
